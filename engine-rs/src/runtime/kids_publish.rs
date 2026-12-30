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
