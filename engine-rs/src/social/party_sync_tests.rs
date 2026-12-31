//! The PartySyncTest.kt cases that are not in party_sync.rs.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use serde_json::json;

use super::party_sync::*;
use super::*;
use crate::social::party_repository::{format_party_code, is_valid_party_code, normalize_party_code};

fn playback(seq: i64, paused: bool, position_ms: i64, rate: f32, at: i64, waiting: bool) -> PartyPlayback {
    PartyPlayback { seq, member_id: Some("a".into()), paused, position_ms, rate, at, media_key: None, waiting }
}

fn media() -> PartyMedia {
    serde_json::from_value(json!({ "type": "movie", "meta_id": "tt1", "meta_type": "movie" })).unwrap()
}

fn party(presence: &[(&str, PartyMemberStatus, &str, Option<i64>)]) -> ActiveParty {
    ActiveParty {
        id: "p".into(),
        code: "ABC234".into(),
        member_id: "a".into(),
        host_member_id: Some("a".into()),
        members: Vec::new(),
        presence: presence
            .iter()
            .map(|(id, status, key, behind_ms)| {
                let presence = PartyPresence {
                    member_id: id.to_string(),
                    status: *status,
                    media_key: Some(key.to_string()),
                    behind_ms: *behind_ms,
                };
                (id.to_string(), presence)
            })
            .collect::<HashMap<_, _>>(),
        media: media(),
        max_members: 3,
        connected: true,
        host_only: false,
        sharing: false,
    }
}

#[test]
fn action_ignores_waiting_and_first_state() {
    let playing = playback(1, false, 10_000, 1.0, 1_000_000, false);
    let waiting = playback(2, true, 10_000, 1.0, 1_000_500, true);
    assert_eq!(action_of(None, &playing), None);
    assert_eq!(action_of(Some(&playing), &waiting), None);
    assert_eq!(action_of(Some(&waiting), &playback(3, false, 10_000, 1.0, 1_001_000, false)), None);
}

#[test]
fn waiting_ignores_other_titles_and_skipped_members() {
    let key = media().key();
    let party = party(&[
        ("a", PartyMemberStatus::Ready, &key, None),
        ("b", PartyMemberStatus::Buffering, &key, None),
        ("c", PartyMemberStatus::Loading, "movie|tt2||", None),
        ("d", PartyMemberStatus::Loading, &key, None),
    ]);
    assert_eq!(waiting_member_ids(&party, &HashSet::new()), ["b", "d"]);
    assert_eq!(waiting_member_ids(&party, &HashSet::from(["d".to_string()])), ["b"]);
}

#[test]
fn clock_uses_the_fastest_sample() {
    let mut clock = PartyClock::default();
    let mut time = Instant::now();
    let mut sample = |clock: &mut PartyClock, server_ms: i64, round_trip_ms: u64| {
        let sent = time;
        time += Duration::from_millis(round_trip_ms);
        clock.add_sample_at(server_ms, sent, time);
        clock.now_ms_at(time)
    };
    assert_eq!(sample(&mut clock, 5_000_000, 400), 5_000_200);
    assert_eq!(sample(&mut clock, 5_000_500, 40), 5_000_520);
    assert_eq!(sample(&mut clock, 9_999_999, 900), 5_001_420);
}

#[test]
fn clock_falls_back_to_wall_time_until_synced() {
    let before = crate::core::time::now_millis();
    let now = PartyClock::default().now_ms();
    assert!(now >= before && now <= crate::core::time::now_millis());
}

#[test]
fn codes_are_normalized_and_formatted() {
    assert_eq!(normalize_party_code(" abc-234 "), "ABC234");
    assert!(is_valid_party_code("abc 234"));
    assert!(!is_valid_party_code("ABC10"));
    assert_eq!(format_party_code("abc234"), "ABC 234");
}

#[test]
fn media_key_ignores_source_details() {
    let first = PartyMedia {
        r#type: "series".into(),
        meta_id: "tt9".into(),
        meta_type: "series".into(),
        season: Some(1),
        episode: Some(2),
        source: Some(PartySource { info_hash: Some("x".into()), ..Default::default() }),
        ..media()
    };
    let second = PartyMedia {
        source: Some(PartySource { info_hash: Some("y".into()), ..Default::default() }),
        title: "Other".into(),
        ..first.clone()
    };
    assert_eq!(first.key(), second.key());
    assert_ne!(first.key(), PartyMedia { episode: Some(3), ..first.clone() }.key());
}

#[test]
fn rewinding_falls_behind_the_party() {
    assert_eq!(own_seek(50_000, 60_000, false), OwnSeek::Behind { position_ms: 50_000 });
    assert_eq!(own_seek(55_000, 60_000, true), OwnSeek::Behind { position_ms: 55_000 });
}

#[test]
fn reaching_the_party_catches_up() {
    assert_eq!(own_seek(59_000, 60_000, true), OwnSeek::CatchUp);
    assert_eq!(own_seek(90_000, 60_000, true), OwnSeek::CatchUp);
}

#[test]
fn skipping_ahead_while_in_sync_is_blocked() {
    assert_eq!(own_seek(70_000, 60_000, false), OwnSeek::Blocked);
}

#[test]
fn rejoins_only_while_playing_and_close() {
    assert!(should_rejoin(1_500, true));
    assert!(should_rejoin(-4_000, true));
    assert!(!should_rejoin(1_500, false));
    assert!(!should_rejoin(10_000, true));
}

#[test]
fn reported_gap_rounds_to_steps() {
    assert_eq!(reported_gap_ms(1_200), 5_000);
    assert_eq!(reported_gap_ms(8_000), 10_000);
    assert_eq!(reported_gap_ms(81_900), 80_000);
}

#[test]
fn members_behind_never_hold_up_the_party() {
    let key = media().key();
    let party = party(&[
        ("b", PartyMemberStatus::Behind, &key, Some(30_000)),
        ("c", PartyMemberStatus::Buffering, &key, None),
    ]);
    assert_eq!(waiting_member_ids(&party, &HashSet::new()), ["c"]);
}

#[test]
fn behind_presence_survives_the_wire() {
    let presence = PartyPresence {
        member_id: "b".into(),
        status: PartyMemberStatus::Behind,
        media_key: Some("movie|tt1||".into()),
        behind_ms: Some(15_000),
    };
    let encoded = serde_json::to_string(&presence).unwrap();
    assert_eq!(serde_json::from_str::<PartyPresence>(&encoded).unwrap(), presence);
}

#[test]
fn server_error_codes_are_recognised() {
    assert_eq!(party_error_of(Some("party_not_found")), Some(PartyError::NotFound));
}
