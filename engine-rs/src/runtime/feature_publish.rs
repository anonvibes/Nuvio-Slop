//! What Kotlin `dispatchFeature` does around a feature call: it follows a profile change the call made and
//! sends the topic the call changed before the reply goes out.

use std::sync::Arc;

use serde_json::{json, Value};

use crate::app::App;
use crate::bridge::Params;

/// The methods Kotlin's `dispatch` answers itself; none of them gets the `dispatchFeature` tail.
const RUNTIME_METHODS: [&str; 39] = [
    "session.snapshot",
    "session.signIn",
    "session.signUp",
    "session.guest",
    "session.signOut",
    "profiles.select",
    "home.snapshot",
    "home.refresh",
    "addons.snapshot",
    "addons.install",
    "addons.toggle",
    "addons.remove",
    "addons.refresh",
    "addons.refreshAll",
    "addons.move",
    "library.snapshot",
    "library.add",
    "library.remove",
    "library.setStatus",
    "settings.snapshot",
    "search.start",
    "details.load",
    "streams.load",
    "playback.start",
    "playback.hostFullscreenChanged",
    "playback.stop",
    "playback.restoreFromPip",
    "playback.pause",
    "playback.answerRewatch",
    "random.pick",
    "app.openExternal",
    "posters.resolve",
    "downloads.enqueue",
    "downloads.qualityOptions",
    "downloads.startQuality",
    "cloud.play",
    "downloads.play",
    "app.visibility",
    "app.shutdown",
];

/// Topics whose own area already sends them after each of its calls.
const PUBLISHED_BY_AREA: [&str; 9] = [
    "home",
    "catalog",
    "discover",
    "searchHistory",
    "collections",
    "collectionEditor",
    "folderDetail",
    "streamSelection",
    "plugins",
];

fn is_feature(method: &str) -> bool {
    !RUNTIME_METHODS.contains(&method)
}

/// Before the handler: remembers the active profile and stops playback ahead of deleting it.
pub(super) async fn before_feature(app: &Arc<App>, method: &str, params: &Params) -> Option<i32> {
    if !is_feature(method) {
        return None;
    }
    let previous = app.account.profile_repository.active_profile_id();
    if method == "profiles.delete" && params.opt_i64("id") == Some(i64::from(previous)) {
        let _ = app.runtime.desktop_bridge_runtime.stop_playback(app).await;
    }
    Some(previous)
}

/// After a successful handler. `previous` is what `before_feature` answered.
pub(super) async fn after_feature(app: &Arc<App>, method: &str, beside: bool, previous: Option<i32>) {
    let Some(previous) = previous else { return };
    let runtime = &app.runtime.desktop_bridge_runtime;
    // Slow lookups run beside profile switches, so a changed profile there was not their doing.
    if !beside && previous != app.account.profile_repository.active_profile_id() {
        runtime.update_profile_sync(app);
        runtime.advance_epoch(app);
        app.home.home_repository.clear(false);
        crate::social::appearance_bridge::synchronize_home_catalogs(app).await;
        let addons = app.content.addon_repository.ui_state.with(|s| s.addons.clone());
        app.home.home_repository.refresh(&addons, true);
    }
    let topic = topic_of(method);
    if !PUBLISHED_BY_AREA.contains(&topic) {
        if let Some(data) = topic_snapshot(app, topic).await {
            let sent_as = if topic == "library" { "libraryExtras" } else { topic };
            runtime.emit_now(app, sent_as, data);
        }
    }
    if matches!(topic, "appearance" | "posters" | "homePreferences" | "continueWatching") {
        if topic != "appearance" {
            runtime.emit_now(app, "appearance", crate::social::appearance_bridge::snapshot(app));
        }
        runtime.emit_now(app, "settings", super::desktop_bridge_runtime::settings_json(app));
        runtime.emit_now(app, "home", super::desktop_bridge_runtime::home_json(app));
    }
}

fn topic_of(method: &str) -> &str {
    if method.starts_with("streams.") {
        "streamSelection"
    } else if method.starts_with("collections.editor.") {
        "collectionEditor"
    } else if method.starts_with("collections.folder.") {
        "folderDetail"
    } else if method.starts_with("search.history") {
        "searchHistory"
    } else {
        method.split('.').next().unwrap_or(method)
    }
}

/// The builder of each topic (Kotlin's `when (topic)`); None for a method that changes no topic.
async fn topic_snapshot(app: &Arc<App>, topic: &str) -> Option<Value> {
    use crate::tracking::integrations_bridge as integrations;
    Some(match topic {
        "profiles" => crate::account::profiles_snapshot_json(app),
        "appearance" => crate::social::appearance_bridge::snapshot(app),
        "downloads" => app.library.downloads_bridge.snapshot(),
        "dataSaver" => crate::social::data_saver_bridge::snapshot(app),
        "cloud" => app.library.library_extras_bridge.cloud_snapshot(),
        "servers" => crate::servers::servers_bridge::snapshot(app),
        "library" => app.library.library_extras_bridge.snapshot(),
        "watched" => app.watch.watched_bridge.snapshot(app),
        "calendar" => crate::content::calendar_snapshot(app),
        "playbackSettings" => crate::player_settings::playback_settings_bridge::snapshot(app),
        "metadataSettings" => crate::metadata::metadata_settings_bridge::snapshot(app),
        "authOptions" => crate::account::auth_snapshot_json(app),
        "party" => crate::social::party_bridge::snapshot(app),
        "tmdb" => integrations::tmdb_snapshot(app),
        "mdblist" => integrations::mdb_snapshot(app),
        "debrid" => integrations::debrid_snapshot(app),
        "simkl" => integrations::simkl_snapshot(app),
        "trackingSettings" => integrations::tracking_snapshot(app),
        // Their builders are private to their areas: ask the method that answers with the same object.
        "about" | "advanced" => {
            let method = format!("{topic}.snapshot");
            if !app.core.bridge.has_method(&method) {
                return None;
            }
            app.core.bridge.call(&method, json!({})).await.ok()?
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topics_follow_the_kotlin_mapping() {
        assert_eq!(topic_of("streams.filter.set"), "streamSelection");
        assert_eq!(topic_of("collections.editor.save"), "collectionEditor");
        assert_eq!(topic_of("collections.folder.open"), "folderDetail");
        assert_eq!(topic_of("search.historyUse"), "searchHistory");
        assert_eq!(topic_of("profiles.pin.set"), "profiles");
        assert!(is_feature("profiles.delete"));
        assert!(!is_feature("profiles.select"));
    }
}
