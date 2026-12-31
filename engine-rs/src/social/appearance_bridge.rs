//! Kotlin desktop-bridge features/AppearanceBridge.kt.

use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use crate::account::DesktopNavigationLayout;
use crate::app::App;
use crate::bridge::{Bridge, BridgeError, BridgeResult, MethodOptions, Params};
use crate::content::{enabled_addons, is_waiting_for_first_enabled_manifest};
use crate::home::{CustomPosterScreen, CustomPosterUrlResolver};
use crate::watch::{ContinueWatchingClickAction, ContinueWatchingSectionStyle, ContinueWatchingSortMode};

use super::appearance::{format_hex_color, AnimatedArtworkMode, CustomThemeColors, NuvioCardDepthSurface};

/// Kotlin `AppearanceBridge.resolvePosterPattern` (used by `posters.resolve`).
pub fn resolve_poster_pattern(
    pattern: &str,
    id: &str,
    r#type: &str,
    shape: &str,
    explicit_imdb_id: Option<&str>,
) -> Option<String> {
    if shape != "poster" && !pattern.contains("{shape}") {
        return None;
    }
    let ids = CustomPosterUrlResolver::extract_ids(id, explicit_imdb_id);
    CustomPosterUrlResolver::resolve(pattern, &ids, r#type, shape)
}

fn invalid(message: impl Into<String>) -> BridgeError {
    BridgeError::new("INVALID_ARGUMENT", message.into())
}

fn optional_str(params: &Params, key: &str) -> Option<String> {
    match params.0.get(key)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn optional_bool(params: &Params, key: &str) -> Option<bool> {
    let text = optional_str(params, key)?;
    if text.eq_ignore_ascii_case("true") {
        Some(true)
    } else if text.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

fn optional_int(params: &Params, key: &str) -> Option<i32> {
    optional_str(params, key)?.parse().ok()
}

fn str_param(params: &Params, key: &str) -> Result<String, BridgeError> {
    optional_str(params, key).ok_or_else(|| invalid(format!("{key} is required")))
}

fn bool_param(params: &Params, key: &str) -> Result<bool, BridgeError> {
    optional_bool(params, key).ok_or_else(|| invalid(format!("{key} must be a boolean")))
}

/// Kotlin `enumValues<T>().firstOrNull { it.name.equals(value, true) }`.
fn enum_value<T: DeserializeOwned>(type_name: &str, value: &str) -> Result<T, BridgeError> {
    let upper = value.to_uppercase();
    let pascal: String = value
        .split('_')
        .map(|part| {
            let mut chars = part.chars();
            chars.next().map(|c| c.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase()).unwrap_or_default()
        })
        .collect();
    serde_json::from_value(json!(upper))
        .or_else(|_| serde_json::from_value(json!(pascal)))
        .map_err(|_| invalid(format!("Unknown {type_name}: {value}")))
}

/// The Kotlin `key` of an enum entry ("rose_gold") from its Rust variant name, in either spelling.
fn entry_key(value: &impl std::fmt::Debug) -> String {
    let name = format!("{value:?}");
    if name.chars().any(|c| c.is_lowercase()) {
        let mut out = String::new();
        for (i, c) in name.chars().enumerate() {
            if c.is_uppercase() && i > 0 {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        }
        out
    } else {
        name.to_lowercase()
    }
}

pub fn register(app: &Arc<App>, bridge: &Bridge) {
    const METHODS: [&str; 30] = [
        "appearance.snapshot",
        "appearance.setTheme",
        "appearance.setCustomTheme",
        "appearance.setAmoled",
        "appearance.setNavigationLayout",
        "appearance.setNavBarStyle",
        "appearance.setNavBarGlow",
        "appearance.setAppIcon",
        "posters.setPattern",
        "posters.clearPattern",
        "posters.setScreenEnabled",
        "posters.setCardStyle",
        "posters.setCardDepth",
        "homePreferences.setHeroEnabled",
        "homePreferences.setShowCatalogType",
        "homePreferences.setHideUnreleasedContent",
        "homePreferences.setFollowAddonsOrder",
        "homePreferences.setHeroSourceEnabled",
        "homePreferences.setEnabled",
        "homePreferences.setCustomTitle",
        "homePreferences.reset",
        "homePreferences.move",
        "continueWatching.setVisible",
        "continueWatching.setStyle",
        "continueWatching.setUpNextFromFurthestEpisode",
        "continueWatching.setUseEpisodeThumbnails",
        "continueWatching.setShowUnairedNextUp",
        "continueWatching.setBlurNextUp",
        "continueWatching.setShowResumePromptOnLaunch",
        "continueWatching.setClickAction",
    ];
    for method in METHODS.into_iter().chain(["continueWatching.setSortMode"]) {
        let a = app.clone();
        bridge.register(method, MethodOptions::SERIAL, move |params: Params, _ctx| {
            let app = a.clone();
            async move { dispatch(&app, method, &params).await }
        });
    }
}

async fn dispatch(app: &Arc<App>, method: &str, params: &Params) -> BridgeResult {
    let theme = &app.account.theme_settings_repository;
    let posters = &app.home.custom_poster_url_repository;
    let home = &app.home.home_catalog_settings_repository;
    let watching = &app.watch.continue_watching_preferences_repository;
    let value = match method {
        "appearance.snapshot" => {
            synchronize_home_catalogs(app).await;
            snapshot(app)
        }
        "appearance.setTheme" => {
            theme.set_theme(enum_value("AppTheme", &str_param(params, "theme")?)?);
            snapshot(app)
        }
        "appearance.setCustomTheme" => {
            let colors = params.0.get("colors").and_then(Value::as_array).ok_or_else(|| invalid("colors must be an array"))?;
            let colors = colors.iter().map(parse_color).collect::<Result<Vec<_>, _>>()?;
            if colors.len() != 3 {
                return Err(invalid("colors must contain three hexadecimal colors"));
            }
            theme.set_custom_theme(CustomThemeColors { first: colors[0], second: colors[1], third: colors[2] });
            snapshot(app)
        }
        "appearance.setAmoled" => {
            theme.set_amoled(bool_param(params, "enabled")?);
            snapshot(app)
        }
        "appearance.setNavigationLayout" => {
            // PascalCase names ("TopBar"), so the generic `enum_value` spellings do not fit.
            let value = str_param(params, "layout")?;
            let layout = [DesktopNavigationLayout::Sidebar, DesktopNavigationLayout::TopBar]
                .into_iter()
                .find(|entry| entry.name().eq_ignore_ascii_case(&value))
                .ok_or_else(|| invalid(format!("Unknown DesktopNavigationLayout: {value}")))?;
            theme.set_desktop_navigation_layout(layout);
            snapshot(app)
        }
        "appearance.setNavBarStyle" => {
            let style = enum_value("NavBarStyle", &str_param(params, "style")?)
                .map_err(|_| invalid("Unknown navigation bar style"))?;
            theme.set_nav_bar_style(style);
            snapshot(app)
        }
        "appearance.setNavBarGlow" => {
            theme.set_nav_bar_glow_enabled(bool_param(params, "enabled")?);
            snapshot(app)
        }
        "appearance.setAppIcon" => {
            app.account.app_icon_repository.ensure_loaded();
            let icon = enum_value("AppIconOption", &str_param(params, "icon")?).map_err(|_| invalid("Unknown app icon"))?;
            app.account.app_icon_repository.set_icon(icon);
            snapshot(app)
        }
        "posters.setPattern" => {
            posters.set_pattern(&str_param(params, "pattern")?);
            poster_snapshot(app)
        }
        "posters.clearPattern" => {
            posters.clear_pattern();
            poster_snapshot(app)
        }
        "posters.setScreenEnabled" => {
            let name = str_param(params, "screen")?;
            let screen = CustomPosterScreen::ALL
                .into_iter()
                .find(|s| s.key().eq_ignore_ascii_case(&name))
                .ok_or_else(|| invalid("Unknown poster screen"))?;
            posters.set_screen_enabled(screen, bool_param(params, "enabled")?);
            poster_snapshot(app)
        }
        "posters.setCardStyle" => poster_style(app, params)?,
        "posters.setCardDepth" => card_depth(app, params)?,
        "homePreferences.setHeroEnabled" => {
            home.set_hero_enabled(bool_param(params, "enabled")?);
            home_preferences_snapshot(app)
        }
        "homePreferences.setShowCatalogType" => {
            home.set_show_catalog_type(bool_param(params, "enabled")?);
            home_preferences_snapshot(app)
        }
        "homePreferences.setHideUnreleasedContent" => {
            home.set_hide_unreleased_content(bool_param(params, "enabled")?);
            home_preferences_snapshot(app)
        }
        "homePreferences.setFollowAddonsOrder" => {
            home.set_follow_addons_order(bool_param(params, "enabled")?);
            home_preferences_snapshot(app)
        }
        "homePreferences.setHeroSourceEnabled" => {
            home.set_hero_source_enabled(&str_param(params, "key")?, bool_param(params, "enabled")?);
            home_preferences_snapshot(app)
        }
        "homePreferences.setEnabled" => {
            home.set_enabled(&str_param(params, "key")?, bool_param(params, "enabled")?);
            home_preferences_snapshot(app)
        }
        "homePreferences.setCustomTitle" => {
            home.set_custom_title(&str_param(params, "key")?, &str_param(params, "title")?);
            home_preferences_snapshot(app)
        }
        "homePreferences.reset" => {
            home.reset_to_defaults();
            home_preferences_snapshot(app)
        }
        "homePreferences.move" => {
            let target = optional_str(params, "targetKey").ok_or_else(|| invalid("targetKey is required"))?;
            let key = str_param(params, "key")?;
            let items = home.ui_state.with(|s| s.items.clone());
            let from = items.iter().position(|i| i.key == key);
            let to = items.iter().position(|i| i.key == target);
            let (Some(from), Some(to)) = (from, to) else { return Err(invalid("Unknown Home catalog")) };
            if items[from].is_pinned_to_top || items[to].is_pinned_to_top {
                return Err(invalid("Remove pin to top from collection to move"));
            }
            home.move_by_index(from as i32, to as i32);
            home_preferences_snapshot(app)
        }
        "continueWatching.setVisible" => {
            watching.set_visible(bool_param(params, "enabled")?);
            continue_watching_snapshot(app)
        }
        "continueWatching.setStyle" => {
            let value = str_param(params, "style")?;
            use ContinueWatchingSectionStyle::*;
            let style = [Card, Wide, Poster]
                .into_iter()
                .find(|s| format!("{s:?}").eq_ignore_ascii_case(&value))
                .ok_or_else(|| invalid(format!("Unknown ContinueWatchingSectionStyle: {value}")))?;
            watching.set_style(style);
            continue_watching_snapshot(app)
        }
        "continueWatching.setUpNextFromFurthestEpisode" => {
            watching.set_up_next_from_furthest_episode(bool_param(params, "enabled")?);
            continue_watching_snapshot(app)
        }
        "continueWatching.setUseEpisodeThumbnails" => {
            watching.set_use_episode_thumbnails(bool_param(params, "enabled")?);
            continue_watching_snapshot(app)
        }
        "continueWatching.setShowUnairedNextUp" => {
            watching.set_show_unaired_next_up(bool_param(params, "enabled")?);
            continue_watching_snapshot(app)
        }
        "continueWatching.setBlurNextUp" => {
            watching.set_blur_next_up(bool_param(params, "enabled")?);
            continue_watching_snapshot(app)
        }
        "continueWatching.setShowResumePromptOnLaunch" => {
            watching.set_show_resume_prompt_on_launch(bool_param(params, "enabled")?);
            continue_watching_snapshot(app)
        }
        "continueWatching.setClickAction" => {
            let value = str_param(params, "clickAction")?;
            use ContinueWatchingClickAction::*;
            let action = [STREAM, DETAILS, DETAILS_FOR_UPCOMING]
                .into_iter()
                .find(|s| format!("{s:?}").eq_ignore_ascii_case(&value))
                .ok_or_else(|| invalid(format!("Unknown ContinueWatchingClickAction: {value}")))?;
            watching.set_click_action(action);
            continue_watching_snapshot(app)
        }
        "continueWatching.setSortMode" => {
            let value = str_param(params, "sortMode")?;
            use ContinueWatchingSortMode::*;
            let mode = [DEFAULT, STREAMING_STYLE, SPLIT_UPCOMING]
                .into_iter()
                .find(|s| format!("{s:?}").eq_ignore_ascii_case(&value))
                .ok_or_else(|| invalid(format!("Unknown ContinueWatchingSortMode: {value}")))?;
            watching.set_sort_mode(mode);
            continue_watching_snapshot(app)
        }
        _ => return Err(BridgeError::failed("Unknown method")),
    };
    Ok(value)
}

/// Like entering SettingsScreen: rebuild definitions even when installed add-ons are unchanged.
pub async fn synchronize_home_catalogs(app: &Arc<App>) {
    let addons = app.content.addon_repository.ui_state.with(|s| s.addons.clone());
    let enabled = enabled_addons(&addons);
    if is_waiting_for_first_enabled_manifest(&enabled) {
        return;
    }
    let collections = app.home.collection_repository.collections.value();
    let home = &app.home.home_catalog_settings_repository;
    home.sync_catalogs(&enabled, None).await;
    home.sync_collections(&collections, Some(&enabled)).await;
}

pub fn snapshot(app: &Arc<App>) -> Value {
    let theme = &app.account.theme_settings_repository;
    let colors: Vec<String> = theme.custom_theme_colors.value().colors().iter().map(|c| format_hex_color(*c)).collect();
    let posters = poster_snapshot(app);
    let home = home_preferences_snapshot(app);
    let continue_watching = continue_watching_snapshot(app);
    let card_style = poster_style_snapshot(app);
    let card_depth = card_depth_snapshot(app);
    app.account.app_icon_repository.ensure_loaded();
    // A Mac cannot change its icon from here, so none is offered.
    let options: &[&str] = if cfg!(target_os = "macos") {
        &[]
    } else {
        &["original", "gold", "arctic_blue", "emerald", "rose_gold", "copper", "graphite"]
    };
    json!({
        "theme": entry_key(&theme.selected_theme.value()),
        "customThemeColors": colors,
        "customThemeGradientEnabled": app.account.member_access_repository.access.with(|a| a.tier.is_some()),
        "trailerPlaybackMode": "in_app",
        "amoledEnabled": theme.amoled_enabled.value(),
        "navigationLayout": theme.desktop_navigation_layout.value().name().to_lowercase(),
        "navBarStyle": entry_key(&theme.nav_bar_style.value()),
        "navBarGlowEnabled": theme.nav_bar_glow_enabled.value(),
        "posters": posters,
        "home": home,
        "continueWatching": continue_watching,
        "cardStyle": card_style,
        "cardDepth": card_depth,
        "appIcon": {
            "selected": entry_key(&app.account.app_icon_repository.selected.value()),
            "changeFailed": false,
            "options": options,
        },
    })
}

pub fn poster_snapshot(app: &Arc<App>) -> Value {
    let repository = &app.home.custom_poster_url_repository;
    repository.ensure_loaded();
    let mut screens: Vec<&str> = repository.enabled_screens.with(|s| s.iter().map(|s| s.key()).collect());
    screens.sort_unstable();
    json!({ "pattern": repository.pattern.value(), "activeScreens": screens })
}

pub fn home_preferences_snapshot(app: &Arc<App>) -> Value {
    let repository = &app.home.home_catalog_settings_repository;
    // SettingsScreen initializes saved preferences even before manifests arrive.
    let _ = repository.snapshot();
    let state = repository.ui_state.value();
    let addons = app.content.addon_repository.ui_state.with(|s| s.addons.clone());
    let enabled: Vec<_> = addons.iter().filter(|a| a.enabled).collect();
    let error = enabled
        .iter()
        .find(|a| a.manifest.is_none() && a.error_message.as_deref().is_some_and(|m| !m.trim().is_empty()))
        .and_then(|a| a.error_message.clone());
    let items: Vec<Value> = state
        .items
        .iter()
        .map(|item| {
            json!({
                "key": item.key, "title": item.display_title(), "defaultTitle": item.default_title,
                "addonName": item.addon_name, "isPinnedToTop": item.is_pinned_to_top,
                "customTitle": item.custom_title, "enabled": item.enabled, "heroSourceEnabled": item.hero_source_enabled,
                "order": item.order, "isCollection": item.is_collection, "collectionId": item.collection_id,
                "canReorder": item.can_reorder, "addonKey": item.addon_key,
            })
        })
        .collect();
    json!({
        "heroEnabled": state.hero_enabled,
        "showCatalogType": state.show_catalog_type,
        "hideUnreleasedContent": state.hide_unreleased_content,
        "followAddonsOrder": state.follow_addons_order,
        "isCatalogLoading": enabled.iter().any(|a| a.is_refreshing),
        "catalogErrorMessage": error,
        "heroSourceSelectionLimit": crate::home::home_catalog_settings::HERO_SOURCE_SELECTION_LIMIT,
        "items": items,
    })
}

pub fn continue_watching_snapshot(app: &Arc<App>) -> Value {
    let repository = &app.watch.continue_watching_preferences_repository;
    repository.ensure_loaded();
    let state = repository.ui_state.value();
    json!({
        "visible": state.is_visible,
        "style": format!("{:?}", state.style).to_lowercase(),
        "upNextFromFurthestEpisode": state.up_next_from_furthest_episode,
        "useEpisodeThumbnails": state.use_episode_thumbnails,
        "showUnairedNextUp": state.show_unaired_next_up,
        "blurNextUp": state.blur_next_up,
        "showResumePromptOnLaunch": state.show_resume_prompt_on_launch,
        "sortMode": format!("{:?}", state.sort_mode).to_lowercase(),
        "clickAction": format!("{:?}", state.click_action).to_lowercase(),
    })
}

fn poster_style_snapshot(app: &Arc<App>) -> Value {
    let repository = &app.social.poster_card_style_repository;
    repository.ensure_loaded();
    let state = repository.ui_state.value();
    json!({
        "animatedArtworkMode": format!("{:?}", state.animated_artwork_mode),
        "widthDp": state.width_dp, "heightDp": state.height_dp, "cornerRadiusDp": state.corner_radius_dp,
        "catalogLandscapeModeEnabled": state.catalog_landscape_mode_enabled,
        "hideLabelsEnabled": state.hide_labels_enabled,
        "showLibraryBadge": state.show_library_badge,
        "hoverPreviewEnabled": state.hover_preview_enabled,
        "hoverPreviewOpenDelayMillis": state.hover_preview_open_delay_millis,
        "hoverPreviewTrailerEnabled": state.hover_preview_trailer_enabled,
        "hoverPreviewTrailerSoundEnabled": state.hover_preview_trailer_sound_enabled,
        "hoverPreviewTrailerStartSeconds": state.hover_preview_trailer_start_seconds,
        "alwaysShowLandscapeClearlogo": state.always_show_landscape_clearlogo,
    })
}

fn card_depth_snapshot(app: &Arc<App>) -> Value {
    let repository = &app.social.card_depth_style_repository;
    repository.ensure_loaded();
    let state = repository.ui_state.value();
    json!({
        "enabled": state.enabled, "edgeStrength": state.edge_strength,
        "sheenStrength": state.sheen_strength, "edgeCoverage": state.edge_coverage,
        "postersEnabled": state.posters_enabled, "continueWatchingEnabled": state.continue_watching_enabled,
        "episodeCardsEnabled": state.episode_cards_enabled, "castEnabled": state.cast_enabled,
        "trailersEnabled": state.trailers_enabled,
    })
}

fn poster_style(app: &Arc<App>, params: &Params) -> BridgeResult {
    let repository = &app.social.poster_card_style_repository;
    repository.ensure_loaded();
    if params.0.contains_key("animatedArtworkMode") {
        let value = optional_str(params, "animatedArtworkMode").unwrap_or_default();
        use AnimatedArtworkMode::*;
        let mode = [Always, OnHover, Off]
            .into_iter()
            .find(|m| format!("{m:?}") == value)
            .ok_or_else(|| invalid("Unsupported artwork mode."))?;
        repository.set_animated_artwork_mode(mode);
    }
    if let Some(v) = optional_int(params, "widthDp") {
        repository.set_width_dp(v);
    }
    if let Some(v) = optional_int(params, "cornerRadiusDp") {
        repository.set_corner_radius_dp(v);
    }
    if let Some(v) = optional_bool(params, "catalogLandscapeModeEnabled") {
        repository.set_catalog_landscape_mode_enabled(v);
    }
    if let Some(v) = optional_bool(params, "hideLabelsEnabled") {
        repository.set_hide_labels_enabled(v);
    }
    if let Some(v) = optional_bool(params, "showLibraryBadge") {
        repository.set_show_library_badge(v);
    }
    if let Some(v) = optional_bool(params, "hoverPreviewEnabled") {
        repository.set_hover_preview_enabled(v);
    }
    if let Some(v) = optional_int(params, "hoverPreviewOpenDelayMillis") {
        repository.set_hover_preview_open_delay_millis(v);
    }
    if let Some(v) = optional_bool(params, "hoverPreviewTrailerEnabled") {
        repository.set_hover_preview_trailer_enabled(v);
    }
    if let Some(v) = optional_bool(params, "hoverPreviewTrailerSoundEnabled") {
        repository.set_hover_preview_trailer_sound_enabled(v);
    }
    if let Some(v) = optional_int(params, "hoverPreviewTrailerStartSeconds") {
        repository.set_hover_preview_trailer_start_seconds(v);
    }
    if let Some(v) = optional_bool(params, "alwaysShowLandscapeClearlogo") {
        repository.set_always_show_landscape_clearlogo(v);
    }
    Ok(poster_style_snapshot(app))
}

fn card_depth(app: &Arc<App>, params: &Params) -> BridgeResult {
    let repository = &app.social.card_depth_style_repository;
    repository.ensure_loaded();
    if let Some(v) = optional_bool(params, "enabled") {
        repository.set_enabled(v);
    }
    if let Some(v) = optional_int(params, "edgeStrength") {
        repository.set_edge_strength(v);
    }
    if let Some(v) = optional_int(params, "sheenStrength") {
        repository.set_sheen_strength(v);
    }
    if let Some(v) = optional_int(params, "edgeCoverage") {
        repository.set_edge_coverage(v);
    }
    match (optional_str(params, "surface"), optional_bool(params, "surfaceEnabled")) {
        (Some(surface), Some(enabled)) => {
            use NuvioCardDepthSurface::*;
            let surface = [Posters, ContinueWatching, EpisodeCards, Cast, Trailers]
                .into_iter()
                .find(|s| format!("{s:?}").eq_ignore_ascii_case(&surface))
                .ok_or_else(|| invalid("Unknown card depth surface"))?;
            repository.set_surface_enabled(surface, enabled);
        }
        (None, None) => {}
        _ => return Err(invalid("surface and surfaceEnabled must be supplied together")),
    }
    Ok(card_depth_snapshot(app))
}

fn parse_color(value: &Value) -> Result<i32, BridgeError> {
    let text = match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return Err(invalid("Color must be a hexadecimal string")),
    };
    let hex = text.strip_prefix('#').unwrap_or(&text);
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(invalid("Color must be a six digit hexadecimal string"));
    }
    i32::from_str_radix(hex, 16).map_err(|_| invalid("Color must be a six digit hexadecimal string"))
}

#[cfg(test)]
#[path = "appearance_bridge_tests.rs"]
mod tests;
