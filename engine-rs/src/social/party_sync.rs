//! Kotlin features/party/PartySync.kt and PartyClock.kt.

use std::collections::HashSet;
use std::time::Instant;

use super::party_models::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PartyCorrection {
    InSync,
    Seek { position_ms: i64 },
    Nudge { rate: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnSeek {
    Behind { position_ms: i64 },
    CatchUp,
    Blocked,
}

pub mod party_sync {
    use super::*;

    pub const NUDGE_START_MS: i64 = 250;
    pub const NUDGE_STOP_MS: i64 = 80;
    pub const SEEK_THRESHOLD_MS: i64 = 1_500;
    pub const PAUSED_TOLERANCE_MS: i64 = 500;
    pub const NUDGE_FACTOR: f32 = 0.05;
    pub const SEEK_NOTICE_MS: i64 = 2_000;
    pub const REJOIN_GAP_MS: i64 = 2_000;
    pub const BEHIND_STEP_MS: i64 = 5_000;

    /// Kotlin default `durationMs = 0`.
    pub fn expected_position_ms(playback: &PartyPlayback, now_ms: i64, duration_ms: i64) -> i64 {
        let position = if playback.paused {
            playback.position_ms
        } else {
            let elapsed = (now_ms - playback.at).max(0);
            playback.position_ms + (elapsed as f32 * playback.rate) as i64
        };
        let clamped = position.max(0);
        if duration_ms > 0 {
            clamped.min(duration_ms)
        } else {
            clamped
        }
    }

    pub fn is_newer(candidate: &PartyPlayback, current: Option<&PartyPlayback>) -> bool {
        let Some(current) = current else { return true };
        if candidate.seq != current.seq {
            return candidate.seq > current.seq;
        }
        candidate.member_id.as_deref().unwrap_or("") > current.member_id.as_deref().unwrap_or("")
    }

    pub fn correction(
        local_position_ms: i64,
        expected_position_ms: i64,
        playback: &PartyPlayback,
        nudging: bool,
    ) -> PartyCorrection {
        let drift = local_position_ms - expected_position_ms;
        let distance = drift.abs();
        if playback.paused {
            return if distance > PAUSED_TOLERANCE_MS {
                PartyCorrection::Seek { position_ms: expected_position_ms }
            } else {
                PartyCorrection::InSync
            };
        }
        let threshold = if nudging { NUDGE_STOP_MS } else { NUDGE_START_MS };
        if distance > SEEK_THRESHOLD_MS {
            PartyCorrection::Seek { position_ms: expected_position_ms }
        } else if distance > threshold {
            let factor = if drift > 0 { 1.0 - NUDGE_FACTOR } else { 1.0 + NUDGE_FACTOR };
            PartyCorrection::Nudge { rate: playback.rate * factor }
        } else {
            PartyCorrection::InSync
        }
    }

    pub fn coordinator_id(party: &ActiveParty) -> Option<String> {
        let online = |id: &str| id == party.member_id || party.presence.contains_key(id);
        let host = party.host_member_id.as_deref();
        if let Some(host) = host.filter(|h| online(h)) {
            return Some(host.to_string());
        }
        if party.host_only {
            return host.map(str::to_string);
        }
        Some(party.members.iter().find(|m| online(&m.id)).map(|m| m.id.clone()).unwrap_or_else(|| party.member_id.clone()))
    }

    pub fn action_of(previous: Option<&PartyPlayback>, next: &PartyPlayback) -> Option<PartyAction> {
        let previous = previous?;
        if previous.waiting || next.waiting || previous.media_key != next.media_key {
            return None;
        }
        if previous.paused != next.paused {
            Some(if next.paused { PartyAction::Paused } else { PartyAction::Resumed })
        } else if (previous.rate - next.rate).abs() > 0.01 {
            Some(PartyAction::Speed)
        } else if (next.position_ms - expected_position_ms(previous, next.at, 0)).abs() > SEEK_NOTICE_MS {
            Some(PartyAction::Seeked)
        } else {
            None
        }
    }

    pub fn own_seek(target_ms: i64, party_position_ms: i64, behind: bool) -> OwnSeek {
        if target_ms < party_position_ms - REJOIN_GAP_MS {
            OwnSeek::Behind { position_ms: target_ms }
        } else if behind {
            OwnSeek::CatchUp
        } else {
            OwnSeek::Blocked
        }
    }

    pub fn should_rejoin(gap_ms: i64, playing: bool) -> bool {
        playing && gap_ms <= REJOIN_GAP_MS
    }

    pub fn reported_gap_ms(gap_ms: i64) -> i64 {
        ((gap_ms.max(0) + BEHIND_STEP_MS / 2) / BEHIND_STEP_MS * BEHIND_STEP_MS).max(BEHIND_STEP_MS)
    }

    pub fn waiting_member_ids(party: &ActiveParty, ignored: &HashSet<String>) -> Vec<String> {
        let key = party.media.key();
        let mut ids: Vec<String> = party
            .presence
            .values()
            .filter(|p| p.media_key.as_deref() == Some(key.as_str()))
            .filter(|p| matches!(p.status, PartyMemberStatus::Loading | PartyMemberStatus::Buffering))
            .map(|p| p.member_id.clone())
            .filter(|id| !ignored.contains(id))
            .collect();
        ids.sort();
        ids
    }
}

/// Kotlin `PartyClock`: the server's time, anchored on the sample with the shortest round trip.
#[derive(Default)]
pub struct PartyClock {
    anchor: Option<(i64, Instant)>,
    best_round_trip_ms: Option<i64>,
}

impl PartyClock {
    pub fn now_ms(&self) -> i64 {
        self.now_ms_at(Instant::now())
    }

    fn now_ms_at(&self, now: Instant) -> i64 {
        match self.anchor {
            Some((server, mark)) => server + now.duration_since(mark).as_millis() as i64,
            None => crate::core::time::now_millis(),
        }
    }

    pub fn add_sample(&mut self, server_ms: i64, sent_at: Instant) {
        self.add_sample_at(server_ms, sent_at, Instant::now());
    }

    /// `add_sample` with the time of the reply given (tests).
    fn add_sample_at(&mut self, server_ms: i64, sent_at: Instant, now: Instant) {
        let round_trip = now.duration_since(sent_at).as_millis() as i64;
        if self.best_round_trip_ms.is_some_and(|best| round_trip > best) {
            return;
        }
        self.best_round_trip_ms = Some(round_trip);
        self.anchor = Some((server_ms + round_trip / 2, now));
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Port of PartySyncTest.
#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::party_sync::*;
    use super::*;

    fn playback(seq: i64, member: &str, paused: bool, position_ms: i64, rate: f32, at: i64) -> PartyPlayback {
        PartyPlayback { seq, member_id: Some(member.into()), paused, position_ms, rate, at, media_key: None, waiting: false }
    }

    fn playing() -> PartyPlayback {
        playback(1, "a", false, 10_000, 1.0, 1_000_000)
    }

    fn party(member: &str, host: &str, online: &[&str]) -> ActiveParty {
        ActiveParty {
            id: "party".into(),
            code: "CODE".into(),
            member_id: member.into(),
            host_member_id: Some(host.into()),
            members: ["a", "b", "c"]
                .iter()
                .map(|id| PartyMember { id: id.to_string(), display_name: id.to_string(), avatar_url: None, avatar_color: None })
                .collect(),
            presence: online
                .iter()
                .map(|id| {
                    let presence = PartyPresence {
                        member_id: id.to_string(),
                        status: PartyMemberStatus::Ready,
                        media_key: None,
                        behind_ms: None,
                    };
                    (id.to_string(), presence)
                })
                .collect::<HashMap<_, _>>(),
            media: serde_json::from_value(serde_json::json!({"type": "movie", "meta_id": "tt1", "meta_type": "movie"})).unwrap(),
            max_members: 3,
            connected: true,
            host_only: false,
            sharing: false,
        }
    }

    #[test]
    fn the_timeline_advances_with_rate_unless_paused() {
        let fast = playback(1, "a", false, 10_000, 1.5, 1_000_000);
        assert_eq!(expected_position_ms(&fast, 1_002_000, 0), 13_000);
        let paused = playback(1, "a", true, 10_000, 1.0, 1_000_000);
        assert_eq!(expected_position_ms(&paused, 1_500_000, 0), 10_000);
        let near_end = playback(1, "a", false, 99_000, 1.0, 1_000_000);
        assert_eq!(expected_position_ms(&near_end, 1_010_000, 100_000), 100_000);
        // Clock skew before the anchor does not rewind.
        assert_eq!(expected_position_ms(&playing(), 999_000, 0), 10_000);
    }

    #[test]
    fn the_higher_sequence_wins_and_ties_break_on_member() {
        let at = |seq, member: &str| playback(seq, member, false, 10_000, 1.0, 1_000_000);
        assert!(is_newer(&at(3, "a"), Some(&at(2, "a"))));
        assert!(!is_newer(&at(2, "a"), Some(&at(3, "a"))));
        assert!(is_newer(&at(1, "a"), None));
        assert!(is_newer(&at(4, "bbb"), Some(&at(4, "aaa"))));
        assert!(!is_newer(&at(4, "aaa"), Some(&at(4, "bbb"))));
        assert!(!is_newer(&at(4, "aaa"), Some(&at(4, "aaa"))));
    }

    #[test]
    fn drift_is_left_alone_nudged_or_sought() {
        let state = playing();
        assert_eq!(correction(10_200, 10_000, &state, false), PartyCorrection::InSync);
        assert!(matches!(correction(10_600, 10_000, &state, false), PartyCorrection::Nudge { rate } if rate < 1.0));
        assert!(matches!(correction(9_400, 10_000, &state, false), PartyCorrection::Nudge { rate } if rate > 1.0));
        assert!(matches!(correction(10_150, 10_000, &state, true), PartyCorrection::Nudge { .. }));
        assert_eq!(correction(10_050, 10_000, &state, true), PartyCorrection::InSync);
        assert_eq!(correction(4_000, 10_000, &state, false), PartyCorrection::Seek { position_ms: 10_000 });
        let paused = playback(1, "a", true, 10_000, 1.0, 1_000_000);
        assert_eq!(correction(10_300, 10_000, &paused, false), PartyCorrection::InSync);
        assert_eq!(correction(12_000, 10_000, &paused, false), PartyCorrection::Seek { position_ms: 10_000 });
    }

    #[test]
    fn coordination_follows_the_host_then_the_oldest_online_member() {
        assert_eq!(coordinator_id(&party("b", "a", &["a", "b"])).as_deref(), Some("a"));
        assert_eq!(coordinator_id(&party("c", "a", &["b", "c"])).as_deref(), Some("b"));
        let mut host_only = party("c", "a", &["b", "c"]);
        host_only.host_only = true;
        assert_eq!(coordinator_id(&host_only).as_deref(), Some("a"));
    }

    #[test]
    fn only_the_host_controls_a_host_only_party() {
        let mut guest = party("b", "a", &["a", "b"]);
        assert!(guest.can_control());
        guest.host_only = true;
        assert!(!guest.can_control());
        guest.member_id = "a".into();
        assert!(guest.can_control());
    }

    #[test]
    fn actions_are_pause_resume_seek_and_speed_but_not_drift() {
        let first = playing();
        let paused = playback(2, "a", true, 12_000, 1.0, 1_002_000);
        assert_eq!(action_of(Some(&first), &paused), Some(PartyAction::Paused));
        let mut resumed = paused.clone();
        resumed.paused = false;
        assert_eq!(action_of(Some(&paused), &resumed), Some(PartyAction::Resumed));
        assert_eq!(action_of(Some(&first), &playback(2, "a", false, 12_400, 1.0, 1_002_000)), None);
        assert_eq!(action_of(Some(&first), &playback(2, "a", false, 22_000, 1.0, 1_002_000)), Some(PartyAction::Seeked));
        assert_eq!(action_of(Some(&first), &playback(2, "a", false, 10_000, 1.5, 1_000_500)), Some(PartyAction::Speed));
    }
}

#[cfg(test)]
#[path = "party_sync_tests.rs"]
mod ported_tests;
