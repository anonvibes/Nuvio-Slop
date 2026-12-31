//! features/shuffle/*.kt (stage 1: types and signatures).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use parking_lot::Mutex;
use rand::seq::SliceRandom;

use serde::{Deserialize, Serialize};

use crate::core::{Core, StateFlow};

use crate::watch::{CurrentDateProvider, WatchProgressEntry, WatchingState};

use super::meta_details_helpers::filter_unavailable_future_seasons;
use super::meta_details_models::MetaVideo;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EpisodeShuffleSettings {
    #[serde(default)] pub enabled: bool,
    #[serde(default)] pub include_watched: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShuffleSurface { Detail, Home, Playback }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EpisodeShuffleProfile {
    #[serde(default)] pub available: bool,
    #[serde(default)] pub shows: BTreeMap<String, EpisodeShuffleSettings>,
}
impl EpisodeShuffleProfile {
    pub fn settings(&self, content_id: &str, content_type: &str) -> EpisodeShuffleSettings {
        let saved = self.shows.get(content_id).cloned().unwrap_or_default();
        let series = ["series", "tv", "show", "tvshow"].contains(&content_type.to_lowercase().as_str());
        EpisodeShuffleSettings { enabled: saved.enabled && self.available && series, include_watched: saved.include_watched }
    }
}

type SessionKey = (i32, String, ShuffleSurface, bool);

#[derive(Default)]
struct Session {
    picker: Option<RandomEpisodePicker>,
    selected: Option<MetaVideo>,
    current: Option<(i32, i32)>,
    visit: i64,
}

/// Session memory of picked episodes (Kotlin `class EpisodeShuffle`), least recently used first.
#[derive(Default)]
pub struct EpisodeShuffle {
    sessions: Mutex<Vec<(SessionKey, Session)>>,
}
impl EpisodeShuffle {
    #[allow(clippy::too_many_arguments)]
    pub fn select(
        &self,
        profile_id: i32,
        content_id: &str,
        videos: &[MetaVideo],
        include_watched: bool,
        watched: &BTreeSet<(i32, i32)>,
        progress: &BTreeMap<(i32, i32), WatchProgressEntry>,
        surface: ShuffleSurface,
        current: Option<(i32, i32)>,
        visit: i64,
    ) -> Option<MetaVideo> {
        let mut sessions = self.sessions.lock();
        let key = (profile_id, content_id.to_string(), surface, include_watched);
        let mut session = match sessions.iter().position(|(k, _)| *k == key) {
            Some(index) => sessions.remove(index).1,
            None => Session::default(),
        };
        let today = CurrentDateProvider::today_iso_date();
        let mut picker = RandomEpisodePicker::new(content_id, videos, watched, progress, &today);
        picker.inherit_history_from(session.picker.as_ref());
        if let Some(current) = current {
            if session.picker.is_none() || session.current != Some(current) {
                picker.record_played(current);
            }
        }
        if session.current != current || session.visit != visit {
            session.selected = None;
        }
        session.current = current;
        session.visit = visit;
        session.selected = match session.selected.take() {
            Some(selected) => picker.find(&selected.id, include_watched, current),
            None => None,
        }
        .or_else(|| picker.pick(include_watched, current, surface != ShuffleSurface::Playback || current.is_none()));
        session.picker = Some(picker);
        let selected = session.selected.clone();
        sessions.push((key, session));
        while sessions.len() > 96 {
            sessions.remove(0);
        }
        selected
    }

    pub fn clear(&self) {
        self.sessions.lock().clear();
    }

    pub fn clear_selection(&self, profile_id: i32, content_id: &str, surface: ShuffleSurface) {
        for (key, session) in self.sessions.lock().iter_mut() {
            if key.0 == profile_id && key.1 == content_id && key.2 == surface {
                session.selected = None;
            }
        }
    }
}

pub struct EpisodeShuffleStorage {
    core: Arc<Core>,
}
impl EpisodeShuffleStorage {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn load(&self, profile_id: i32) -> Option<String> {
        let key = crate::core::storage::profile_key("episode_shuffle", profile_id);
        self.core.storage.store("episode_shuffle").get_string(&key)
    }
    /// False when it did not reach the disk.
    pub fn save(&self, profile_id: i32, payload: &str) -> bool {
        let key = crate::core::storage::profile_key("episode_shuffle", profile_id);
        self.core.storage.store("episode_shuffle").try_put_string(&key, Some(payload))
    }
}

pub struct EpisodeShuffleRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<EpisodeShuffleProfile>,
    pub shuffle: EpisodeShuffle,
    loaded_profile_id: Mutex<Option<i32>>,
}
impl EpisodeShuffleRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(EpisodeShuffleProfile::default()), shuffle: EpisodeShuffle::default(), loaded_profile_id: Mutex::new(None) }
    }
    fn active_profile_id(&self) -> i32 {
        self.core.app().account.profile_repository.active_profile_id()
    }

    pub fn ensure_loaded(&self) {
        if *self.loaded_profile_id.lock() == Some(self.active_profile_id()) {
            return;
        }
        self.on_profile_changed();
    }

    pub fn on_profile_changed(&self) {
        let profile_id = self.active_profile_id();
        *self.loaded_profile_id.lock() = Some(profile_id);
        self.ui_state.set(self.read_profile(profile_id));
    }

    pub fn read_profile(&self, profile_id: i32) -> EpisodeShuffleProfile {
        self.core
            .app()
            .content
            .episode_shuffle_storage
            .load(profile_id)
            .and_then(|payload| serde_json::from_str(&payload).ok())
            .unwrap_or_default()
    }

    pub fn set_available(&self, available: bool) -> bool {
        self.ensure_loaded();
        let profile = EpisodeShuffleProfile { available, ..self.ui_state.value() };
        self.persist(profile, self.active_profile_id())
    }

    pub fn save(&self, content_id: &str, settings: EpisodeShuffleSettings, profile_id: i32) -> bool {
        if content_id.trim().is_empty() {
            return false;
        }
        let loaded = *self.loaded_profile_id.lock() == Some(profile_id);
        let mut profile = if loaded { self.ui_state.value() } else { self.read_profile(profile_id) };
        profile.shows.insert(content_id.to_string(), settings);
        let saved = self.persist(profile, profile_id);
        if saved {
            for surface in [ShuffleSurface::Detail, ShuffleSurface::Home, ShuffleSurface::Playback] {
                self.shuffle.clear_selection(profile_id, content_id, surface);
            }
        }
        saved
    }

    fn persist(&self, profile: EpisodeShuffleProfile, profile_id: i32) -> bool {
        let Ok(payload) = serde_json::to_string(&profile) else { return false };
        if !self.core.app().content.episode_shuffle_storage.save(profile_id, &payload) {
            return false;
        }
        if profile_id == self.active_profile_id() {
            *self.loaded_profile_id.lock() = Some(profile_id);
            self.ui_state.set(profile);
        }
        true
    }

    pub fn clear_local_state(&self) {
        *self.loaded_profile_id.lock() = None;
        self.ui_state.set(EpisodeShuffleProfile::default());
        self.shuffle.clear();
    }
}

pub fn watched_shuffle_episodes(
    content_id: &str,
    content_type: &str,
    videos: &[MetaVideo],
    watched_keys: &BTreeSet<String>,
) -> BTreeSet<(i32, i32)> {
    videos
        .iter()
        .filter_map(|video| {
            let (season, episode) = (video.season?, video.episode?);
            WatchingState::is_episode_watched(watched_keys, content_type, content_id, video).then_some((season, episode))
        })
        .collect()
}

pub fn shuffle_episode_progress(
    content_id: &str,
    entries: &[WatchProgressEntry],
) -> BTreeMap<(i32, i32), WatchProgressEntry> {
    let mut out: BTreeMap<(i32, i32), WatchProgressEntry> = BTreeMap::new();
    for entry in entries.iter().filter(|e| e.parent_meta_id == content_id) {
        let (Some(season), Some(episode)) = (entry.season_number, entry.episode_number) else { continue };
        // The first of equally recent entries wins (Kotlin maxBy).
        let newer = out
            .get(&(season, episode))
            .map_or(true, |existing| entry.last_updated_epoch_ms > existing.last_updated_epoch_ms);
        if newer {
            out.insert((season, episode), entry.clone());
        }
    }
    out
}

pub struct RandomEpisodePicker {
    content_id: String,
    episodes: Vec<MetaVideo>,
    watched_keys: BTreeSet<(i32, i32)>,
    shown_ids: HashSet<String>,
    last_picked_id: Option<String>,
}

fn season_episode(video: &MetaVideo) -> Option<(i32, i32)> {
    Some((video.season?, video.episode?))
}

impl RandomEpisodePicker {
    /// Kotlin defaults: random = Random.Default, todayIsoDate = today.
    pub fn new(
        content_id: &str,
        videos: &[MetaVideo],
        watched_episodes: &BTreeSet<(i32, i32)>,
        episode_progress: &BTreeMap<(i32, i32), WatchProgressEntry>,
        today_iso_date: &str,
    ) -> Self {
        let numbered: Vec<MetaVideo> = videos
            .iter()
            .filter(|v| v.season.unwrap_or(0) > 0 && v.episode.is_some())
            .cloned()
            .collect();
        let mut seen_numbers = HashSet::new();
        let mut seen_ids = HashSet::new();
        let episodes = filter_unavailable_future_seasons(&numbered, today_iso_date)
            .into_iter()
            .filter(|v| v.is_released_by(today_iso_date))
            .filter(|v| !v.id.trim().is_empty() && v.episode.unwrap_or(0) > 0)
            .filter(|v| seen_numbers.insert((v.season, v.episode)))
            .collect::<Vec<_>>()
            .into_iter()
            .filter(|v| seen_ids.insert(v.id.clone()))
            .collect();
        let mut watched_keys = watched_episodes.clone();
        watched_keys.extend(
            episode_progress.iter().filter(|(_, e)| e.is_effectively_completed()).map(|(key, _)| *key),
        );
        Self {
            content_id: content_id.to_string(),
            episodes,
            watched_keys,
            shown_ids: HashSet::new(),
            last_picked_id: None,
        }
    }

    fn candidates(&self, include_watched: bool) -> Vec<&MetaVideo> {
        self.episodes.iter().filter(|e| include_watched || !self.is_watched(e)).collect()
    }

    pub fn count(&self, include_watched: bool) -> usize {
        self.candidates(include_watched).len()
    }

    pub fn is_watched(&self, episode: &MetaVideo) -> bool {
        season_episode(episode).is_some_and(|key| self.watched_keys.contains(&key))
    }

    pub fn find(&self, video_id: &str, include_watched: bool, current: Option<(i32, i32)>) -> Option<MetaVideo> {
        self.candidates(include_watched)
            .into_iter()
            .find(|e| e.id == video_id && (current.is_none() || season_episode(e) != current))
            .cloned()
    }

    pub fn inherit_history_from(&mut self, previous: Option<&RandomEpisodePicker>) {
        let Some(previous) = previous.filter(|p| p.content_id == self.content_id) else { return };
        self.shown_ids.extend(previous.shown_ids.iter().cloned());
        self.last_picked_id = previous.last_picked_id.clone();
    }

    pub fn record_played(&mut self, current: (i32, i32)) {
        if let Some(episode) = self.episodes.iter().find(|e| season_episode(e) == Some(current)) {
            self.shown_ids.insert(episode.id.clone());
        }
    }

    pub fn pick(
        &mut self,
        include_watched: bool,
        current: Option<(i32, i32)>,
        consume_selection: bool,
    ) -> Option<MetaVideo> {
        let candidates: Vec<MetaVideo> = self
            .candidates(include_watched)
            .into_iter()
            .filter(|e| current.is_none() || season_episode(e) != current)
            .cloned()
            .collect();
        if candidates.is_empty() {
            return None;
        }
        let mut pool: Vec<&MetaVideo> = candidates.iter().filter(|e| !self.shown_ids.contains(&e.id)).collect();
        if pool.is_empty() {
            if consume_selection {
                for episode in &candidates {
                    self.shown_ids.remove(&episode.id);
                }
            } else {
                self.shown_ids.clear();
            }
            pool = candidates.iter().filter(|e| Some(&e.id) != self.last_picked_id.as_ref()).collect();
            if pool.is_empty() {
                pool = candidates.iter().collect();
            }
        }
        let picked = (*pool.choose(&mut rand::thread_rng())?).clone();
        if consume_selection {
            self.shown_ids.insert(picked.id.clone());
        }
        self.last_picked_id = Some(picked.id.clone());
        Some(picked)
    }
}

/// EpisodeShuffleStorageTest.kt
#[cfg(test)]
mod storage_tests {
    use super::*;
    use crate::app::App;
    use std::sync::Arc;

    fn settings(enabled: bool, include_watched: bool) -> EpisodeShuffleSettings {
        EpisodeShuffleSettings { enabled, include_watched }
    }
    fn repository(app: &Arc<App>) -> &EpisodeShuffleRepository {
        &app.content.episode_shuffle_repository
    }
    fn profile(app: &Arc<App>) -> i32 {
        app.account.profile_repository.active_profile_id()
    }
    fn shown(app: &Arc<App>) -> EpisodeShuffleSettings {
        repository(app).ui_state.value().settings("show", "series")
    }

    #[tokio::test]
    async fn settings_survive_reload_and_global_pause() {
        let app = crate::testing::test_app(None);
        let shuffle = repository(&app);
        assert!(shuffle.set_available(true));
        assert!(shuffle.save("show", settings(true, true), profile(&app)));
        shuffle.clear_local_state();
        shuffle.ensure_loaded();
        assert!(shown(&app).enabled);
        assert!(shuffle.set_available(false));
        assert!(!shown(&app).enabled);
        shuffle.set_available(true);
        assert_eq!(shown(&app), settings(true, true));
    }

    #[tokio::test]
    async fn saving_another_profile_does_not_change_the_active_settings() {
        let app = crate::testing::test_app(None);
        let shuffle = repository(&app);
        shuffle.set_available(true);
        shuffle.save("show", settings(true, false), profile(&app));
        shuffle.save("show", settings(true, true), profile(&app) + 1);
        assert!(!shuffle.ui_state.value().shows["show"].include_watched);
        assert!(shuffle.read_profile(profile(&app) + 1).shows["show"].include_watched);
        shuffle.save("show", settings(false, true), profile(&app) + 1);
        assert!(shown(&app).enabled);
    }

    #[tokio::test]
    async fn a_save_that_fails_says_so_and_changes_nothing() {
        let app = crate::testing::test_app(None);
        let shuffle = repository(&app);
        shuffle.set_available(true);
        assert!(shuffle.save("show", settings(true, false), profile(&app)));
        let file = app.core.storage.root_dir().join("episode_shuffle.properties");
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir_all(file.join("in-the-way")).unwrap();
        assert!(!shuffle.save("show", settings(true, true), profile(&app)));
        assert_eq!(shown(&app), settings(true, false));
        assert_eq!(shuffle.read_profile(profile(&app)).settings("show", "series"), settings(true, false));
    }

    #[tokio::test]
    async fn an_account_wipe_removes_stored_shuffle_settings() {
        let app = crate::testing::test_app(None);
        let shuffle = repository(&app);
        shuffle.set_available(true);
        shuffle.save("show", settings(true, true), profile(&app));
        app.core.storage.wipe();
        shuffle.clear_local_state();
        shuffle.ensure_loaded();
        assert_eq!(shuffle.ui_state.value(), EpisodeShuffleProfile::default());
    }
}
