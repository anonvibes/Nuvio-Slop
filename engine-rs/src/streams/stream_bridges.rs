//! Port of desktop-bridge PluginsBridge.kt and StreamSelectionBridge.kt.
use std::sync::Arc;

use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};

use crate::app::App;
use crate::bridge::{Bridge, BridgeError, CallContext, MethodOptions, Params};

use super::plugin_models::{PluginScraper, PluginsUiState};
use super::plugin_runtime::PluginRuntime;
use super::stream_badges::{StreamBackgroundMode, StreamBadgeImportResult, StreamBadgePlacement, StreamBadgeSettingsUiState};
use super::stream_models::{StreamItem, PLUGINS_ENABLED};

const MAX_SETTINGS_LAYOUT_CHARS: usize = 256 * 1024;
const MAX_SCRAPER_SETTINGS_CHARS: usize = 64 * 1024;

fn invalid(message: impl Into<String>) -> BridgeError { BridgeError::new("INVALID_ARGUMENT", message) }

/// `jsonPrimitive.contentOrNull` of a parameter.
fn text(params: &Params, key: &str) -> Result<String, BridgeError> {
    params.0.get(key).and_then(super::stream_helpers::primitive_content).ok_or_else(|| invalid(format!("{key} is required")))
}
/// StreamSelectionBridge's stricter form: a JSON string.
fn string(params: &Params, key: &str) -> Result<String, BridgeError> {
    match params.0.get(key) {
        None => Err(invalid(format!("{key} is required"))),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(invalid(format!("{key} must be a string"))),
    }
}
fn boolean(params: &Params, key: &str) -> Result<bool, BridgeError> {
    match params.0.get(key) {
        Some(Value::Bool(b)) => Ok(*b),
        Some(Value::String(s)) if s.eq_ignore_ascii_case("true") => Ok(true),
        Some(Value::String(s)) if s.eq_ignore_ascii_case("false") => Ok(false),
        _ => Err(invalid(format!("{key} must be a boolean"))),
    }
}
fn choice<T: Copy>(value: &str, options: &[(&str, T)]) -> Result<T, BridgeError> {
    options.iter().find(|(name, _)| name.eq_ignore_ascii_case(value)).map(|(_, v)| *v)
        .ok_or_else(|| invalid("Unsupported value."))
}

/// PluginsBridge.snapshot().
pub fn plugins_snapshot(state: &PluginsUiState) -> Value {
    json!({
        "available": PLUGINS_ENABLED,
        "enabled": state.plugins_enabled,
        "grouped": state.group_streams_by_repository,
        "repositories": state.repositories.iter().map(|r| json!({
            "url": r.manifest_url,
            "name": r.name,
            "description": r.description.clone().unwrap_or_default(),
            "version": r.version.clone().unwrap_or_default(),
            "scraperCount": r.scraper_count,
            "refreshing": r.is_refreshing,
            "error": r.error_message,
        })).collect::<Vec<_>>(),
        "scrapers": state.scrapers.iter().map(|s| json!({
            "id": s.id,
            "repositoryUrl": s.repository_url,
            "name": s.name,
            "description": s.description,
            "version": s.version,
            "enabled": s.enabled,
            "manifestEnabled": s.manifest_enabled,
            "hasSettings": s.has_settings,
            "logo": s.logo.clone().unwrap_or_default(),
            "contentLanguage": s.content_language,
            "formats": s.formats.clone().unwrap_or_default(),
            "types": s.supported_types,
        })).collect::<Vec<_>>(),
    })
}

fn configurable_scraper(app: &App, id: &str) -> Result<PluginScraper, BridgeError> {
    let repository = &app.streams.plugin_repository;
    repository.initialize();
    let scraper = repository.ui_state.with(|s| s.scrapers.iter().find(|s| s.id == id).cloned())
        .ok_or_else(|| BridgeError::new("PLUGIN_NOT_FOUND", "Plugin provider was not found"))?;
    if !scraper.has_settings {
        return Err(BridgeError::new("CAPABILITY_UNAVAILABLE", "This provider has no configurable settings"));
    }
    Ok(scraper)
}

async fn plugins_dispatch(app: Arc<App>, method: &'static str, params: Params) -> Result<Value, BridgeError> {
    if !PLUGINS_ENABLED {
        return Err(BridgeError::new("CAPABILITY_UNAVAILABLE", "Plugins are unavailable in this build"));
    }
    let repository = &app.streams.plugin_repository;
    match method {
        "plugins.addRepository" => {
            if let super::plugin_models::AddPluginRepositoryResult::Error { message } =
                repository.add_repository(&text(&params, "url")?).await
            {
                return Err(invalid(message));
            }
        }
        "plugins.removeRepository" => repository.remove_repository(&text(&params, "url")?),
        "plugins.refresh" => repository.refresh_all(),
        "plugins.refreshRepository" => repository.refresh_repository(&text(&params, "url")?, false),
        "plugins.setEnabled" => repository.set_plugins_enabled(boolean(&params, "enabled")?),
        "plugins.setGrouped" => repository.set_group_streams_by_repository(boolean(&params, "enabled")?),
        "plugins.toggleScraper" => {
            let id = text(&params, "id")?;
            repository.toggle_scraper(&id, boolean(&params, "enabled")?);
        }
        "plugins.scraperSettings" => {
            let id = text(&params, "id")?;
            let scraper = configurable_scraper(&app, &id)?;
            let layout = PluginRuntime::get_plugin_settings_layout(&app, &scraper.code, &scraper.id)
                .await?
                .ok_or_else(|| BridgeError::new("PLUGIN_SETTINGS_UNAVAILABLE", "Could not load this provider's settings"))?;
            if layout.len() > MAX_SETTINGS_LAYOUT_CHARS {
                return Err(BridgeError::new("PAYLOAD_TOO_LARGE", "Provider settings layout is too large"));
            }
            let layout = serde_json::from_str::<Value>(&layout).ok().filter(Value::is_array)
                .ok_or_else(|| BridgeError::new("PLUGIN_SETTINGS_INVALID", "Provider returned an invalid settings layout"))?;
            let settings = repository.load_scraper_settings(&id)
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .filter(Value::is_object)
                .unwrap_or_else(|| json!({}));
            return Ok(json!({"id": scraper.id, "name": scraper.name, "layout": layout, "settings": settings}));
        }
        "plugins.saveScraperSettings" => {
            let id = text(&params, "id")?;
            configurable_scraper(&app, &id)?;
            let settings = params.0.get("settings").filter(|s| s.is_object()).cloned()
                .ok_or_else(|| invalid("settings must be a JSON object"))?;
            let encoded = settings.to_string();
            if encoded.len() > MAX_SCRAPER_SETTINGS_CHARS {
                return Err(BridgeError::new("PAYLOAD_TOO_LARGE", "Provider settings are too large"));
            }
            repository.save_scraper_settings(&id, &encoded);
            return Ok(json!({"id": id, "settings": settings, "saved": true}));
        }
        "plugins.testScraper" => {
            let results = repository.test_scraper(&text(&params, "id")?).await?;
            let shown: Vec<Value> = results.iter().take(8).map(|item| {
                let mut out = json!({
                    "title": item.title,
                    "name": item.name.clone().unwrap_or_default(),
                    "url": item.url,
                    "quality": item.quality.clone().unwrap_or_default(),
                    "size": item.size.clone().unwrap_or_default(),
                    "language": item.language.clone().unwrap_or_default(),
                    "provider": item.provider.clone().unwrap_or_default(),
                    "type": item.type_.clone().unwrap_or_default(),
                });
                if let Some(seeders) = item.seeders { out["seeders"] = json!(seeders); }
                if let Some(peers) = item.peers { out["peers"] = json!(peers); }
                out
            }).collect();
            return Ok(json!({"resultCount": results.len(), "results": shown}));
        }
        _ => {}
    }
    Ok(plugins_snapshot(&repository.ui_state.value()))
}

/// StreamSelectionBridge.snapshot().
pub fn selection_snapshot(app: &App) -> Value {
    let badges_repository = &app.streams.stream_badge_settings_repository;
    badges_repository.ensure_loaded();
    let (selected, mode, overlay) = app.streams.streams_repository.ui_state.with(|s| {
        (s.selected_filter.clone(), s.download_filter_mode, s.show_direct_auto_play_overlay)
    });
    let badges: StreamBadgeSettingsUiState = badges_repository.ui_state.value();
    json!({
        "selectedAddonId": selected,
        "downloadFilterMode": match mode {
            crate::library::DownloadStreamFilterMode::BEST_QUALITY => "best_quality",
            crate::library::DownloadStreamFilterMode::DATA_SAVER => "data_saver",
        },
        "autoPlay": {"overlayVisible": overlay},
        "badges": {
            "showFileSize": badges.show_file_size_badges,
            "showAddonLogo": badges.show_addon_logo,
            "showInPlayer": badges.show_in_player,
            "playerBadgeSource": badges.player_badge_source,
            "placement": badges.badge_placement.name().to_lowercase(),
            "backgroundMode": badges.background_mode.name().to_lowercase(),
            "rules": serde_json::to_value(badges.rules.normalized()).unwrap_or_else(|_| json!({"imports": []})),
        },
    })
}

static URLS: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b(?:https?|magnet|torrent)://\S+").expect("url pattern"));
static SECRETS: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\b(?:token|apikey|api_key|password|authorization)=\S+").expect("secret pattern"));
static BREAKS: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\r\n\t]+").expect("break pattern"));
static COLOR: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^#?(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$").expect("colour pattern"));

fn safe_text(value: &str) -> String {
    let cleaned = URLS.replace_all(value, "");
    let cleaned = SECRETS.replace_all(&cleaned, "");
    let cleaned = BREAKS.replace_all(&cleaned, " ");
    // Kotlin's limit counts UTF-16 units and never splits a surrogate pair.
    let mut units = 0;
    cleaned.trim().chars().take_while(|c| {
        units += c.len_utf16();
        units <= 240
    }).collect()
}

/// Badge sets write eight digits as AARRGGBB; CSS reads RRGGBBAA.
fn safe_color(value: &str) -> String {
    let value = value.trim();
    if !COLOR.is_match(value) { return String::new(); }
    let digits = value.strip_prefix('#').unwrap_or(value);
    if digits.len() == 8 { format!("#{}{}", &digits[2..], &digits[..2]) } else { format!("#{digits}") }
}

fn https(value: &str) -> bool { value.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://")) }

/// Kotlin `StreamSelectionBridge.present`: UI-safe metadata, never URLs, headers or credentials.
pub fn present_stream(app: &App, stream_id: &str, stream: &StreamItem) -> Value {
    let resolving = app.debrid.direct_debrid_playback_resolver.should_resolve_to_playable_stream(stream);
    let parsed = stream.client_resolve.as_ref()
        .and_then(|r| r.stream.as_ref())
        .and_then(|s| s.raw.as_ref())
        .and_then(|r| r.parsed.as_ref());
    let list = |values: &[String]| values.iter().map(|v| safe_text(v)).collect::<Vec<_>>();
    let metadata = parsed.map(|p| json!({
        "resolution": p.resolution.as_deref().map(safe_text),
        "quality": p.quality.as_deref().map(safe_text),
        "codec": p.codec.as_deref().map(safe_text),
        "hdr": list(&p.hdr),
        "audio": list(&p.audio),
        "channels": list(&p.channels),
        "year": p.year,
    }));
    json!({
        "id": stream_id,
        "name": safe_text(&stream.stream_label()),
        "description": stream.stream_subtitle().as_deref().map(safe_text),
        "providerLogo": stream.addon_logo.as_deref().filter(|l| https(l)),
        "resolvingDebrid": resolving,
        "fileSizeBytes": stream.behavior_hints.video_size,
        "badges": stream.badges.iter().map(|b| json!({
            "name": safe_text(&b.name),
            "imageUrl": if https(&b.image_url) { b.image_url.clone() } else { String::new() },
            "tagColor": safe_color(&b.tag_color),
            "tagStyle": safe_text(&b.tag_style),
            "textColor": safe_color(&b.text_color),
            "borderColor": safe_color(&b.border_color),
        })).collect::<Vec<_>>(),
        "metadata": metadata,
    })
}

async fn selection_dispatch(app: Arc<App>, method: &'static str, params: Params) -> Result<Value, BridgeError> {
    let badges = &app.streams.stream_badge_settings_repository;
    let streams = &app.streams.streams_repository;
    match method {
        "streams.badges.setFileSizeEnabled" => badges.set_show_file_size_badges(boolean(&params, "enabled")?),
        "streams.badges.setInPlayer" => badges.set_show_in_player(boolean(&params, "enabled")?),
        "streams.badges.setPlayerSource" => {
            let source = string(&params, "url")?;
            if !source.is_empty() && !badges.ui_state.with(|s| s.rules.imports.iter().any(|i| i.source_url == source)) {
                return Err(invalid("Select an imported badge set."));
            }
            badges.set_player_badge_source(&source);
        }
        "streams.badges.setAddonLogoEnabled" => badges.set_show_addon_logo(boolean(&params, "enabled")?),
        "streams.badges.setPlacement" => badges.set_badge_placement(choice(
            &string(&params, "placement")?,
            &[("TOP", StreamBadgePlacement::TOP), ("BOTTOM", StreamBadgePlacement::BOTTOM)],
        )?),
        "streams.badges.setBackgroundMode" => badges.set_background_mode(choice(
            &string(&params, "mode")?,
            &[("Normal", StreamBackgroundMode::Normal), ("Cinematic", StreamBackgroundMode::Cinematic)],
        )?),
        "streams.badges.rules.importFromUrl" => {
            if let StreamBadgeImportResult::Error { message } =
                badges.import_stream_badge_rules_from_url(&string(&params, "url")?).await
            {
                return Err(invalid(message));
            }
        }
        "streams.badges.rules.setActive" => badges.set_active_stream_badge_rules_source(&string(&params, "url")?),
        "streams.badges.rules.remove" => badges.delete_stream_badge_rules_source(&string(&params, "url")?),
        "streams.filter.set" => {
            let addon_id = match params.0.get("addonId") {
                None | Some(Value::Null) => None,
                Some(_) => Some(string(&params, "addonId")?),
            };
            // "party-shared" is the host's link, which the runtime adds to the list itself.
            if let Some(id) = addon_id.as_deref().filter(|id| *id != "party-shared") {
                if !streams.ui_state.with(|s| s.groups.iter().any(|g| g.addon_id == id)) {
                    return Err(BridgeError::new("NOT_FOUND", "The selected stream provider is no longer available."));
                }
            }
            streams.select_filter(addon_id.as_deref());
        }
        "streams.downloadFilter.set" => streams.set_download_filter_mode(choice(
            &string(&params, "mode")?,
            &[
                ("BEST_QUALITY", crate::library::DownloadStreamFilterMode::BEST_QUALITY),
                ("DATA_SAVER", crate::library::DownloadStreamFilterMode::DATA_SAVER),
            ],
        )?),
        "streams.autoplay.consume" => streams.consume_auto_play(),
        "streams.autoplay.skip" => {
            let id = string(&params, "streamId")?;
            let record = app.runtime.desktop_bridge_runtime.stream(&id)
                .ok_or_else(|| BridgeError::new("NOT_FOUND", "The selected stream is no longer available."))?;
            streams.skip_auto_play_stream(&record.stream);
        }
        _ => {}
    }
    Ok(selection_snapshot(&app))
}

const PLUGIN_METHODS: [&str; 11] = [
    "plugins.snapshot", "plugins.addRepository", "plugins.removeRepository", "plugins.refresh",
    "plugins.refreshRepository", "plugins.setEnabled", "plugins.setGrouped", "plugins.toggleScraper",
    "plugins.scraperSettings", "plugins.saveScraperSettings", "plugins.testScraper",
];

const SELECTION_METHODS: [&str; 14] = [
    "streams.snapshot", "streams.badges.setFileSizeEnabled", "streams.badges.setInPlayer",
    "streams.badges.setPlayerSource", "streams.badges.setAddonLogoEnabled", "streams.badges.setPlacement",
    "streams.badges.setBackgroundMode", "streams.badges.rules.importFromUrl", "streams.badges.rules.setActive",
    "streams.badges.rules.remove", "streams.filter.set", "streams.downloadFilter.set", "streams.autoplay.consume",
    "streams.autoplay.skip",
];

/// Registers the methods, snapshots and the plugins observer. The "streamSelection" events that
/// follow a stream search are sent by the runtime together with its "streams" topic. As in Kotlin,
/// that topic has no first snapshot: it would lack the chosen auto-play stream.
pub fn register_bridges(app: &Arc<App>, bridge: &Bridge) {
    for method in PLUGIN_METHODS {
        let a = app.clone();
        bridge.register(method, MethodOptions::SERIAL, move |params: Params, _ctx: CallContext| {
            let app = a.clone();
            async move {
                let reply = plugins_dispatch(app.clone(), method, params).await?;
                app.core.bridge.emit("plugins", plugins_snapshot(&app.streams.plugin_repository.ui_state.value()));
                Ok(reply)
            }
        });
    }
    for method in SELECTION_METHODS {
        let a = app.clone();
        bridge.register(method, MethodOptions::SERIAL, move |params: Params, _ctx: CallContext| {
            let app = a.clone();
            async move {
                let reply = selection_dispatch(app.clone(), method, params).await?;
                // Sent before the reply, with the chosen auto-play stream the reply does not carry.
                let selection = crate::runtime::desktop_bridge_runtime::stream_selection_json(&app);
                app.runtime.desktop_bridge_runtime.emit(&app, "streamSelection", selection);
                Ok(reply)
            }
        });
    }

    let a = app.clone();
    bridge.register_snapshot("plugins", move || {
        let app = a.clone();
        async move { Some(plugins_snapshot(&app.streams.plugin_repository.ui_state.value())) }
    });
    if PLUGINS_ENABLED {
        let a = app.clone();
        app.streams.plugin_repository.ui_state.collect(move |state| {
            let app = a.clone();
            async move { app.core.bridge.emit("plugins", plugins_snapshot(&state)) }
        });
    }
}

/// StreamSelectionBridgeTest.kt and StreamUnicodeProjectionTest.kt
#[cfg(test)]
mod selection_bridge_tests {
    use super::*;
    use crate::library::DownloadStreamFilterMode;
    use crate::testing::test_app;

    #[tokio::test]
    async fn switching_quality_reads_the_mode_field_and_returns_the_updated_snapshot() {
        let app = test_app(None);
        for (mode, expected) in [
            ("data_saver", DownloadStreamFilterMode::DATA_SAVER),
            ("best_quality", DownloadStreamFilterMode::BEST_QUALITY),
            ("DATA_SAVER", DownloadStreamFilterMode::DATA_SAVER),
        ] {
            let result = app.core.bridge.call("streams.downloadFilter.set", json!({"mode": mode})).await.expect("set");
            assert_eq!(result["downloadFilterMode"], json!(mode.to_lowercase()));
            assert!(app.streams.streams_repository.ui_state.with(|s| s.download_filter_mode) == expected);
        }
    }

    #[tokio::test]
    async fn malformed_modes_are_rejected_without_changing_selection() {
        let app = test_app(None);
        let original = app.streams.streams_repository.ui_state.with(|s| s.download_filter_mode);
        for payload in [json!({}), json!({"mode": null}), json!({"mode": 3}), json!({"mode": {}}), json!({"mode": "invalid"})] {
            let error = app.core.bridge.call("streams.downloadFilter.set", payload).await.expect_err("rejected");
            assert_eq!(error.code, "INVALID_ARGUMENT");
            assert!(app.streams.streams_repository.ui_state.with(|s| s.download_filter_mode) == original);
        }
    }

    #[tokio::test]
    async fn null_addon_filter_still_selects_all_providers() {
        let app = test_app(None);
        let result = app.core.bridge.call("streams.filter.set", json!({"addonId": null})).await.expect("set");
        assert_eq!(result.get("selectedAddonId"), Some(&Value::Null));
    }

    fn described(description: String) -> StreamItem {
        serde_json::from_value(json!({
            "addonName": "Test", "addonId": "addon:test",
            "description": description, "url": "https://example.test/video",
        }))
        .expect("stream")
    }

    /// Rust strings cannot hold half a surrogate pair, so the Kotlin encoding checks have nothing to add.
    #[tokio::test]
    async fn description_truncation_cannot_cut_an_emoji_in_half() {
        let app = test_app(None);
        let stream = described(format!("{}\u{1F3A4} more", "x".repeat(239)));
        assert_eq!(present_stream(&app, "test", &stream)["description"], json!("x".repeat(239)));
    }

    #[tokio::test]
    async fn complete_emoji_at_the_length_boundary_is_preserved() {
        let app = test_app(None);
        let description = format!("{}\u{1F3A4}", "x".repeat(238));
        let stream = described(format!("{description} more"));
        assert_eq!(present_stream(&app, "test", &stream)["description"], json!(description));
    }
}
