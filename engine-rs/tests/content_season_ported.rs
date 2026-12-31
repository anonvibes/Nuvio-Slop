//! SeriesSeasonSupportTest.kt

use nuvio_engine::content::{
    normalize_season_number, numbered_episodes_in_viewing_order, MetaDetails, MetaVideo, SPECIALS_SEASON_NUMBER,
};
use serde_json::{json, Value};

fn video(id: &str, title: &str, season: Option<i32>, episode: Option<i32>) -> Value {
    json!({ "id": id, "title": title, "season": season, "episode": episode })
}

fn show(videos: Vec<Value>) -> MetaDetails {
    serde_json::from_value(json!({ "id": "show", "type": "series", "name": "Show", "videos": videos })).expect("meta")
}

#[test]
fn normalize_season_number_maps_zero_and_null_to_specials() {
    assert_eq!(normalize_season_number(Some(0)), SPECIALS_SEASON_NUMBER);
    assert_eq!(normalize_season_number(None), SPECIALS_SEASON_NUMBER);
    assert_eq!(normalize_season_number(Some(2)), 2);
}

#[test]
fn sorted_playable_episodes_place_specials_after_numbered_seasons() {
    let meta = show(vec![
        video("special-1", "Special 1", Some(0), Some(1)),
        video("season-2", "Episode 1", Some(2), Some(1)),
        video("season-1", "Episode 1", Some(1), Some(1)),
        video("special-2", "Special 2", Some(0), Some(2)),
    ]);
    let ids: Vec<String> = meta.sorted_playable_episodes().into_iter().map(|v| v.id).collect();
    assert_eq!(ids, vec!["season-1", "season-2", "special-1", "special-2"]);
}

#[test]
fn grouped_episodes_preserve_a_large_absolute_numbered_catalog() {
    let count = 1_500;
    let meta = show(
        (1..=count)
            .rev()
            .map(|n| video(&format!("episode-{n}"), &format!("Episode {n}"), Some(1), Some(n)))
            .collect(),
    );
    let grouped = meta.grouped_episodes_for_display();
    assert_eq!(grouped.keys().copied().collect::<Vec<_>>(), vec![1]);
    let episodes: Vec<Option<i32>> = grouped[&1].iter().map(|v| v.episode).collect();
    assert_eq!(episodes, (1..=count).map(Some).collect::<Vec<_>>());
}

#[test]
fn episodes_sent_out_of_order_are_listed_in_viewing_order_with_their_original_index() {
    // The order one addon sends How I Met Your Mother season 9 in, plus a special.
    let sent = [1, 2, 4, 3, 5, 7, 6, 8, 10, 13, 12, 14, 16, 18, 20, 9, 11, 15, 17, 19, 21, 22, 23, 24];
    let mut raw = vec![video("special", "Special", Some(0), Some(1))];
    raw.extend(sent.iter().map(|e| video(&format!("s9e{e}"), &format!("Episode {e}"), Some(9), Some(*e))));
    raw.push(video("trailer", "Trailer", None, None));
    let videos: Vec<MetaVideo> = raw.into_iter().map(|v| serde_json::from_value(v).expect("video")).collect();

    let ordered = numbered_episodes_in_viewing_order(&videos);

    let mut expected: Vec<String> = (1..=24).map(|e| format!("s9e{e}")).collect();
    expected.push("special".to_string());
    assert_eq!(ordered.iter().map(|(_, v)| v.id.clone()).collect::<Vec<_>>(), expected);
    for (index, video) in ordered {
        assert_eq!(video, videos[index]);
    }
}
