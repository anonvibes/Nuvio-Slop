//! MetadataSettingsBridge.kt: desktop metadata/details screen preferences.
use std::sync::Arc;

use serde_json::{json, Value};

use crate::app::App;
use crate::bridge::{Bridge, BridgeError, BridgeResult, MethodOptions, Params};
use crate::content::meta_details_models::EpisodeRatingsVisibility;
use crate::content::meta_screen_settings::{
    desktop_hero_owned_meta_section_keys, MetaEpisodeCardStyle, MetaScreenBackgroundMode, MetaScreenSectionItem,
    MetaScreenSectionKey,
};

fn visible_items(app: &App) -> Vec<MetaScreenSectionItem> {
    let owned = desktop_hero_owned_meta_section_keys();
    app.content.meta_screen_settings_repository.ui_state.with(|s| {
        s.items.iter().filter(|i| !owned.contains(&i.key)).cloned().collect()
    })
}

fn visibility_name(value: EpisodeRatingsVisibility) -> &'static str {
    match value {
        EpisodeRatingsVisibility::ShowAll => "show_all",
        EpisodeRatingsVisibility::HideEpisodes => "hide_episodes",
        EpisodeRatingsVisibility::HideUnwatchedEpisodes => "hide_unwatched_episodes",
    }
}

pub fn snapshot(app: &App) -> Value {
    app.content.meta_screen_settings_repository.ensure_loaded();
    app.content.episode_shuffle_repository.ensure_loaded();
    let state = app.content.meta_screen_settings_repository.ui_state.value();
    let items: Vec<Value> = visible_items(app).into_iter().map(|item| json!({
        "key": item.key.name(),
        "title": item.title,
        "description": item.description,
        "enabled": item.enabled,
        "order": item.order,
        "canBeTabbed": item.key.can_be_tabbed(),
        "tabGroup": item.tab_group,
    })).collect();
    json!({
        "items": items,
        "backgroundMode": MetaScreenBackgroundMode::persist(state.background_mode),
        // The React detail hero plays the trailer behind the artwork. It is backed by the fork-only
        // desktop autoplay flag (default on), not the legacy `heroTrailerPlayback` shared with mobile.
        "heroTrailerPlaybackSupported": true,
        "heroTrailerPlayback": state.desktop_hero_trailer_autoplay,
        "tabLayout": state.tab_layout,
        "episodeCardStyle": MetaEpisodeCardStyle::persist(state.episode_card_style),
        "blurUnwatchedEpisodes": state.blur_unwatched_episodes,
        "showOverallRatings": state.show_overall_ratings,
        "episodeRatingsVisibility": visibility_name(state.episode_ratings_visibility),
        "episodeShuffleAvailable": app.content.episode_shuffle_repository.ui_state.with(|s| s.available),
    })
}

fn argument(message: impl Into<String>) -> BridgeError {
    BridgeError::new("INVALID_ARGUMENT", message.into())
}
fn text(params: &Params, key: &str) -> Result<String, BridgeError> {
    params.opt_str(key).ok_or_else(|| argument(format!("{key} is required")))
}
fn boolean(params: &Params, key: &str) -> Result<bool, BridgeError> {
    params.opt_bool(key).ok_or_else(|| argument(format!("{key} must be a boolean")))
}

fn set(app: &App, params: &Params) -> BridgeResult {
    let repository = &app.content.meta_screen_settings_repository;
    repository.ensure_loaded();
    let key = text(params, "key")?;
    if !params.0.contains_key("value") {
        return Err(argument("value is required"));
    }
    let as_string = || params.opt_str("value").ok_or_else(|| argument(format!("{key} must be a string")));
    let as_bool = || params.opt_bool("value").ok_or_else(|| argument(format!("{key} must be a boolean")));
    let invalid = || argument(format!("Invalid value for {key}"));
    match key.as_str() {
        "backgroundMode" => repository.set_background_mode(match as_string()?.to_lowercase().as_str() {
            "normal" => MetaScreenBackgroundMode::Normal,
            "cinematic" => MetaScreenBackgroundMode::Cinematic,
            "dominant_color" => MetaScreenBackgroundMode::DominantColor,
            _ => return Err(invalid()),
        }),
        "heroTrailerPlayback" => repository.set_desktop_hero_trailer_autoplay(as_bool()?),
        "tabLayout" => repository.set_tab_layout(as_bool()?),
        "episodeCardStyle" => repository.set_episode_card_style(match as_string()?.to_lowercase().as_str() {
            "horizontal" => MetaEpisodeCardStyle::Horizontal,
            "list" => MetaEpisodeCardStyle::List,
            _ => return Err(invalid()),
        }),
        "blurUnwatchedEpisodes" => repository.set_blur_unwatched_episodes(as_bool()?),
        "showOverallRatings" => repository.set_show_overall_ratings(as_bool()?),
        "episodeRatingsVisibility" => {
            let value = as_string()?;
            let visibility = [
                EpisodeRatingsVisibility::ShowAll,
                EpisodeRatingsVisibility::HideEpisodes,
                EpisodeRatingsVisibility::HideUnwatchedEpisodes,
            ]
            .into_iter()
            .find(|v| visibility_name(*v).eq_ignore_ascii_case(&value))
            .ok_or_else(|| argument(format!("Unknown EpisodeRatingsVisibility: {value}")))?;
            repository.set_episode_ratings_visibility(visibility);
        }
        "episodeShuffleAvailable" => {
            if !app.content.episode_shuffle_repository.set_available(as_bool()?) {
                return Err(BridgeError::new("PERSISTENCE_FAILED", "Episode shuffle preference was not saved".to_string()));
            }
        }
        _ => return Err(BridgeError::new("UNKNOWN_SETTING", format!("Unknown metadata setting: {key}"))),
    }
    Ok(snapshot(app))
}

fn section(app: &App, value: &str) -> Result<MetaScreenSectionKey, BridgeError> {
    app.content.meta_screen_settings_repository.ensure_loaded();
    let key = MetaScreenSectionKey::from_name(&value.to_uppercase())
        .ok_or_else(|| argument(format!("Unknown MetaScreenSectionKey: {value}")))?;
    if !visible_items(app).iter().any(|i| i.key == key) {
        return Err(BridgeError::new("SETTING_NOT_SUPPORTED", "This metadata section is not configurable on desktop".to_string()));
    }
    Ok(key)
}

fn item(app: &App, key: MetaScreenSectionKey) -> Option<MetaScreenSectionItem> {
    app.content.meta_screen_settings_repository.ui_state.with(|s| s.items.iter().find(|i| i.key == key).cloned())
}

fn set_section_enabled(app: &App, params: &Params) -> BridgeResult {
    let key = section(app, &text(params, "section")?)?;
    let enabled = boolean(params, "enabled")?;
    app.content.meta_screen_settings_repository.set_enabled(key, enabled);
    if item(app, key).map(|i| i.enabled) != Some(enabled) {
        return Err(BridgeError::new("SETTING_UPDATE_FAILED", "Metadata section preference was not updated".to_string()));
    }
    Ok(snapshot(app))
}

fn set_tab_group(app: &App, params: &Params) -> BridgeResult {
    let key = section(app, &text(params, "section")?)?;
    let group = match params.get("groupId") {
        None => None,
        Some(_) => Some(params.opt_i64("groupId").ok_or_else(|| argument("groupId must be null or an integer"))?),
    };
    if group.is_some_and(|g| !(1..=3).contains(&g)) {
        return Err(argument("groupId must be between 1 and 3"));
    }
    let group = group.map(|g| g as i32);
    if !key.can_be_tabbed() {
        return Err(BridgeError::new("SETTING_NOT_SUPPORTED", "This metadata section cannot be placed in a tab group".to_string()));
    }
    app.content.meta_screen_settings_repository.set_tab_group(key, group);
    if item(app, key).and_then(|i| i.tab_group) != group {
        return Err(BridgeError::new("TAB_GROUP_LIMIT_REACHED", "A tab group can contain at most three metadata sections".to_string()));
    }
    Ok(snapshot(app))
}

fn move_section(app: &App, params: &Params) -> BridgeResult {
    let from = section(app, &text(params, "fromSection")?)?;
    let to = section(app, &text(params, "toSection")?)?;
    if from == to {
        return Ok(snapshot(app));
    }
    let order = |app: &App| visible_items(app).into_iter().map(|i| i.key).collect::<Vec<_>>();
    let before = order(app);
    app.content.meta_screen_settings_repository.move_by_key(from, to);
    if before == order(app) {
        return Err(BridgeError::new("SETTING_UPDATE_FAILED", "Metadata section order was not updated".to_string()));
    }
    Ok(snapshot(app))
}

pub fn register(app: &Arc<App>, bridge: &Bridge) {
    fn method(
        app: &Arc<App>,
        bridge: &Bridge,
        name: &str,
        run: fn(&App, &Params) -> BridgeResult,
    ) {
        let app = Arc::downgrade(app);
        bridge.register(name, MethodOptions::SERIAL, move |params, _context| {
            let app = app.upgrade();
            async move {
                match app {
                    Some(app) => run(&app, &params),
                    None => Err(BridgeError::failed("The engine is shutting down".to_string())),
                }
            }
        });
    }
    method(app, bridge, "metadataSettings.snapshot", |app, _| Ok(snapshot(app)));
    method(app, bridge, "metadataSettings.set", set);
    method(app, bridge, "metadataSettings.setSectionEnabled", set_section_enabled);
    method(app, bridge, "metadataSettings.setTabGroup", set_tab_group);
    method(app, bridge, "metadataSettings.move", move_section);
    method(app, bridge, "metadataSettings.reset", |app, _| {
        app.content.meta_screen_settings_repository.reset_to_defaults();
        Ok(snapshot(app))
    });

    let weak = Arc::downgrade(app);
    bridge.register_snapshot("metadataSettings", move || {
        let app = weak.upgrade();
        async move { app.map(|app| snapshot(&app)) }
    });

    // Observer: every change of the meta screen settings is sent to the screen.
    let weak = Arc::downgrade(app);
    app.content.meta_screen_settings_repository.ui_state.collect(move |_| {
        let app = weak.upgrade();
        async move {
            if let Some(app) = app {
                app.core.bridge.emit("metadataSettings", snapshot(&app));
            }
        }
    });
}

#[cfg(test)]
#[path = "metadata_settings_bridge_tests.rs"]
mod metadata_settings_bridge_tests;
