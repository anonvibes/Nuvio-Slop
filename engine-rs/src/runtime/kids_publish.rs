//! Port of `KidsBridge.publishHome` / `publishDetails` (with ProgressiveHomeVisibility.kt): a kids profile
//! sees the titles already verified at once and the rest as they are checked. Nothing unchecked is sent.
//! The checks themselves stay in the account area; this drives them through `KidsBridge`'s public calls.

use std::collections::HashSet;

use serde_json::{json, Map, Value};

use crate::account::{KidsBridge, NuvioProfile};
use crate::app::App;

/// (type, id)
type Ref = (String, String);

/// Titles checked before the first update; the rest follow in bigger batches.
const FIRST_BATCH: usize = 24;
const BATCH: usize = 200;

fn kids_profile(app: &App) -> Option<NuvioProfile> {
    app.account.profile_repository.state.with(|s| s.active_profile.clone()).filter(|p| p.kids_enabled)
}

/// Kotlin `KidsBridge.reference`.
fn reference(value: &Map<String, Value>) -> Option<Ref> {
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
    if let (Some(id), Some(kind)) = (text("parentMetaId"), text("parentMetaType")) {
        return Some((kind, id));
    }
    if !["poster", "background", "genres"].iter().any(|key| value.contains_key(*key)) {
        return None;
    }
    let id = text("id")?;
    Some((text("type")?, id))
}

/// Every title referenced anywhere in `data`, in the order found.
fn references(data: &Value) -> Vec<Ref> {
    fn collect(node: &Value, seen: &mut HashSet<Ref>, out: &mut Vec<Ref>) {
        match node {
            Value::Object(map) => {
                if let Some(found) = reference(map) {
                    if seen.insert(found.clone()) {
                        out.push(found);
                    }
                }
                map.values().for_each(|v| collect(v, seen, out));
            }
            Value::Array(items) => items.iter().for_each(|v| collect(v, seen, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    collect(data, &mut HashSet::new(), &mut out);
    out
}

/// Has the rating service decide these titles (the verdicts are remembered by the account area).
fn check(app: &App, titles: &[Ref]) {
    let items: Vec<Value> = titles.iter().map(|(kind, id)| json!({ "parentMetaId": id, "parentMetaType": kind })).collect();
    let _ = KidsBridge::sanitize_topic(app, "kidsCheck", json!({ "items": items }));
}

/// `data` with only the titles already decided as allowed; asks the service nothing.
fn verified_view(app: &App, data: &Value) -> Value {
    KidsBridge::sanitize_reply(app, "home.snapshot", data.clone())
}

/// Blocking (the rating checks); call it from a task of the multi-threaded runtime.
pub fn publish_home(app: &App, data: &Value, is_current: &dyn Fn() -> bool, publish: &mut dyn FnMut(Value)) {
    let Some(profile) = kids_profile(app) else {
        if is_current() {
            publish(data.clone());
        }
        return;
    };
    let current = || is_current() && kids_profile(app).as_ref() == Some(&profile);
    let originally_loading = data.get("loading").and_then(Value::as_bool) == Some(true);
    let shown: HashSet<Ref> = references(&verified_view(app, data)).into_iter().collect();
    let missing: Vec<Ref> = references(data).into_iter().filter(|r| !shown.contains(r)).collect();
    let mut send = |pending: bool| {
        if !current() {
            return;
        }
        let mut view = verified_view(app, data);
        if let Value::Object(map) = &mut view {
            map.insert("loading".into(), Value::Bool(originally_loading || pending));
        }
        publish(view);
    };
    send(!missing.is_empty());
    let (first, rest) = missing.split_at(missing.len().min(FIRST_BATCH));
    let mut batches: Vec<&[Ref]> = Vec::new();
    if !first.is_empty() {
        batches.push(first);
    }
    batches.extend(rest.chunks(BATCH));
    let count = batches.len();
    for (index, batch) in batches.into_iter().enumerate() {
        if !current() {
            return;
        }
        check(app, batch);
        send(index + 1 < count);
    }
}

/// The title as soon as it is verified, then the related titles once they are. Blocking like `publish_home`.
pub fn publish_details(app: &App, data: &Value, is_current: &dyn Fn() -> bool, publish: &mut dyn FnMut(Value)) {
    let Some(profile) = kids_profile(app) else {
        if is_current() {
            publish(data.clone());
        }
        return;
    };
    let current = || is_current() && kids_profile(app).as_ref() == Some(&profile);
    let main = data.get("media").and_then(Value::as_object).and_then(reference);
    if let Some(main) = &main {
        check(app, std::slice::from_ref(main));
    }
    let render = || {
        let mut view = verified_view(app, data);
        if let Value::Object(map) = &mut view {
            match data.get("loading") {
                Some(loading) => map.insert("loading".into(), loading.clone()),
                None => map.remove("loading"),
            };
            if map.get("media").is_some_and(Value::is_null) {
                for key in ["episodes", "cast", "related"] {
                    map.insert(key.into(), json!([]));
                }
            }
        }
        view
    };
    if !current() {
        return;
    }
    let first = render();
    let shown: HashSet<Ref> = references(&first).into_iter().collect();
    let pending: Vec<Ref> = references(data).into_iter().filter(|r| !shown.contains(r) && Some(r) != main.as_ref()).collect();
    publish(first);
    if pending.is_empty() {
        return;
    }
    check(app, &pending);
    if current() {
        publish(render());
    }
}

#[cfg(test)]
mod tests {
    //! Port of `ProgressiveHomeVisibilityTest.kt`, with a local fake server as the KidsScreen service.
    use std::cell::{Cell, RefCell};
    use std::sync::Arc;

    use super::*;
    use crate::account::ProfileState;
    use crate::core::Core;
    use crate::testing::FakeServer;

    /// Allows every title but tt3.
    async fn kids_service() -> FakeServer {
        FakeServer::start(|request| {
            let body = request.json();
            let rows: Vec<Value> = body["items"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|item| json!({ "type": item["type"], "id": item["id"], "allowed": item["id"] != "tt3" }))
                .collect();
            (200, json!({ "items": rows }))
        })
        .await
    }

    /// An App with no observers, on a kids profile. `config` must be unique: verdicts are kept per process.
    fn kids_app(service: &str, config: &str) -> Arc<App> {
        let app = App::new(Core::for_tests(None));
        let profile = NuvioProfile {
            user_id: "kids-user".into(),
            kids_enabled: true,
            kids_service_url: Some(service.to_string()),
            kids_config_id: Some(config.to_string()),
            ..NuvioProfile::default()
        };
        app.account.profile_repository.state.set(ProfileState { active_profile: Some(profile), ..ProfileState::default() });
        app
    }

    fn home() -> Value {
        let hero: Vec<Value> = (1..=40).map(|n| json!({ "id": format!("tt{n}"), "type": "movie", "poster": null })).collect();
        json!({ "loading": false, "hero": hero })
    }

    fn hero_count(view: &Value) -> usize {
        view["hero"].as_array().map_or(0, Vec::len)
    }

    // The checks block the calling thread, which needs the multi-threaded runtime.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn verified_first_titles_appear_before_the_rest_and_unchecked_titles_stay_hidden() {
        let service = kids_service().await;
        let app = kids_app(&service.url, "progressive-first");
        let published = RefCell::new(Vec::<Value>::new());
        publish_home(&app, &home(), &|| true, &mut |view| published.borrow_mut().push(view));
        let published = published.into_inner();
        assert_eq!(published.len(), 3);
        assert_eq!(hero_count(&published[0]), 0);
        assert_eq!(hero_count(&published[1]), 23);
        assert_eq!(published[1]["loading"], true);
        let early = published[1].to_string();
        assert!(!early.contains("tt25"));
        assert!(!early.contains("\"tt3\""));
        assert_eq!(hero_count(&published[2]), 39);
        assert_eq!(published[2]["loading"], false);
    }

    /// Port of KidsBridgeTest.detailsShowTheVerifiedTitleBeforeRelatedTitlesAreChecked.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn details_show_the_verified_title_before_related_titles_are_checked() {
        let service = kids_service().await;
        let app = kids_app(&service.url, "details-first");
        let details = json!({
            "media": { "type": "movie", "id": "tmdb:31", "name": "Main", "poster": null },
            "related": [{ "type": "movie", "id": "tmdb:32", "name": "Related", "poster": null }],
        });
        let published = RefCell::new(Vec::<Value>::new());
        publish_details(&app, &details, &|| true, &mut |view| published.borrow_mut().push(view));
        let published = published.into_inner();
        assert_eq!(published.len(), 2);
        assert_eq!(published[0]["media"]["name"], "Main");
        assert_eq!(published[0]["related"].as_array().map(Vec::len), Some(0), "an unchecked related title is never shown");
        assert_eq!(published[1]["related"].as_array().map(Vec::len), Some(1));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_superseded_profile_or_snapshot_stops_before_checking_another_batch() {
        let service = kids_service().await;
        let app = kids_app(&service.url, "progressive-superseded");
        let current = Cell::new(true);
        publish_home(&app, &home(), &|| current.get(), &mut |view| {
            if hero_count(&view) > 0 {
                current.set(false);
            }
        });
        assert_eq!(service.requests().len(), 1);
    }
}
