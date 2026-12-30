//! Kotlin desktop-bridge features/PartyBridge.kt: party entry points outside the player. The last
//! party is remembered on disk so a restarted app can offer to rejoin.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};

use crate::app::App;
use crate::bridge::{Bridge, MethodOptions, Params};

use super::party_models::PartyError;
use super::party_repository::{format_party_code, is_valid_party_code, normalize_party_code};

const SAVED_STORE: &str = "nuvio_party_last_session";

pub fn register(app: &Arc<App>, bridge: &Bridge) {
    for method in ["party.snapshot", "party.join", "party.rejoin", "party.leave", "party.end"] {
        let a = app.clone();
        bridge.register(method, MethodOptions::SERIAL, move |params: Params, _ctx| {
            let app = a.clone();
            async move {
                Ok(match method {
                    "party.join" => {
                        let code = params.0.get("code").and_then(Value::as_str).unwrap_or_default();
                        join(&app, &normalize_party_code(code)).await
                    }
                    "party.rejoin" => {
                        let code = saved_code(&app).unwrap_or_default();
                        join(&app, &code).await
                    }
                    "party.leave" => leave_party(&app, false).await,
                    "party.end" => leave_party(&app, true).await,
                    _ => snapshot(&app),
                })
            }
        });
    }

    // Kotlin `PartyRepository.state.collect { PartyBridge.onState(); emit("party", snapshot()) }`.
    let a = app.clone();
    let had_party = Arc::new(AtomicBool::new(false));
    app.social.party_repository.state.collect(move |_| {
        let app = a.clone();
        let had_party = had_party.clone();
        async move {
            on_state(&app, &had_party);
            app.core.bridge.emit("party", snapshot(&app));
        }
    });
}

fn saved_code(app: &App) -> Option<String> {
    app.core.storage.store(SAVED_STORE).get_string("code")
}

fn on_state(app: &App, had_party: &AtomicBool) {
    match app.social.party_repository.state.with(|s| s.party.as_ref().map(|p| (p.code.clone(), p.media.title.clone()))) {
        Some((code, title)) => {
            had_party.store(true, Ordering::SeqCst);
            app.core.storage.store(SAVED_STORE).put_strings(&[("code", Some(&code)), ("title", Some(&title))]);
        }
        // Ended, removed or left while running: nothing to come back to.
        None => {
            if had_party.swap(false, Ordering::SeqCst) {
                forget(app);
            }
        }
    }
}

fn forget(app: &App) {
    app.core.storage.store(SAVED_STORE).remove_all(["code", "title"]);
}

async fn leave_party(app: &Arc<App>, end: bool) -> Value {
    let repository = &app.social.party_repository;
    if repository.state.with(|s| s.party.is_some()) {
        if end {
            repository.end();
        } else {
            repository.leave();
        }
    } else if let Some(code) = saved_code(app) {
        // After a restart there is no live session: rejoin only to give the seat up properly.
        if repository.join(&code).await.is_none() {
            repository.leave();
        }
    }
    forget(app);
    snapshot(app)
}

async fn join(app: &Arc<App>, code: &str) -> Value {
    let error = if is_valid_party_code(code) {
        app.social.party_repository.join(code).await
    } else {
        Some(PartyError::NotFound)
    };
    if matches!(error, Some(PartyError::NotFound | PartyError::Ended | PartyError::Removed))
        && saved_code(app).as_deref() == Some(code)
    {
        forget(app);
    }
    let mut result = snapshot(app);
    result["error"] = error.map(|e| json!(format!("{e:?}"))).unwrap_or(Value::Null);
    result
}

pub fn snapshot(app: &Arc<App>) -> Value {
    let repository = &app.social.party_repository;
    let state = repository.state.value();
    let saved = app.core.storage.store(SAVED_STORE);
    let resumable = match saved.get_string("code") {
        Some(code) if state.party.is_none() => json!({
            "code": code,
            "displayCode": format_party_code(&code),
            "title": saved.get_string("title").unwrap_or_default(),
        }),
        _ => Value::Null,
    };
    let party = state.party.as_ref().map(|party| {
        let members: Vec<Value> = party
            .members
            .iter()
            .map(|member| {
                json!({
                    "id": member.id,
                    "name": member.display_name,
                    "isHost": party.host_member_id.as_ref() == Some(&member.id),
                    "isSelf": member.id == party.member_id,
                })
            })
            .collect();
        let media = &party.media;
        json!({
            "code": party.code,
            "displayCode": format_party_code(&party.code),
            "isHost": party.is_host(),
            "connected": party.connected,
            "memberCount": party.members.len(),
            "maxMembers": party.max_members,
            "members": members,
            "media": {
                "type": media.r#type,
                "metaId": media.meta_id,
                "metaType": media.meta_type,
                "videoId": media.video_id.as_ref().unwrap_or(&media.meta_id),
                "title": media.title,
                "episodeTitle": media.episode_title,
                "season": media.season,
                "episode": media.episode,
                "poster": media.poster,
            },
        })
    });
    json!({
        "available": repository.available.value(),
        "canUse": repository.can_use(),
        "busy": state.busy,
        "error": Value::Null,
        "resumable": resumable,
        "party": party,
    })
}
