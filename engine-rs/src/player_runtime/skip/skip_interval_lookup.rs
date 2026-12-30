//! Port of `features/player/skip/SkipIntervalLookup.kt`.

#[derive(Clone, Debug, PartialEq)]
pub enum SkipIntervalLookup {
    Imdb { imdb_id: String, season: i32, episode: i32 },
    Mal { mal_id: String, episode: i32 },
    Kitsu { kitsu_id: String, episode: i32 },
}

pub fn resolve_skip_interval_lookup(video_id: Option<&str>, season: Option<i32>, episode: Option<i32>) -> Option<SkipIntervalLookup> {
    let _ = (video_id, season, episode);
    todo!()
}
