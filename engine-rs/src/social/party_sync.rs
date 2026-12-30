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
        match self.anchor {
            Some((server, mark)) => server + mark.elapsed().as_millis() as i64,
            None => crate::core::time::now_millis(),
        }
    }

    pub fn add_sample(&mut self, server_ms: i64, sent_at: Instant) {
        let round_trip = sent_at.elapsed().as_millis() as i64;
        if self.best_round_trip_ms.is_some_and(|best| round_trip > best) {
            return;
        }
        self.best_round_trip_ms = Some(round_trip);
        self.anchor = Some((server_ms + round_trip / 2, Instant::now()));
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}
