//! Kotlin features/party/PartyApi.kt: the watch_party_* RPCs.

use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use crate::core::supabase::SupabaseError;
use crate::core::Core;

use super::party_models::*;

const MISSING_FUNCTION: &str = "PGRST202";

#[derive(Clone, Debug, PartialEq)]
pub struct PartyIdentity {
    pub device_id: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub avatar_color: Option<String>,
    pub profile_index: Option<i32>,
}

fn decode<T: DeserializeOwned>(value: Value) -> anyhow::Result<T> {
    Ok(serde_json::from_value(value)?)
}

async fn call(core: &Arc<Core>, function: &str, params: Value) -> anyhow::Result<PartySnapshot> {
    decode(core.supabase.rpc(function, params).await?)
}

async fn call_with_profile(
    core: &Arc<Core>,
    function: &str,
    profile_index: Option<i32>,
    params: Value,
) -> anyhow::Result<PartySnapshot> {
    let Some(index) = profile_index else { return call(core, function, params).await };
    let mut with_profile = params.clone();
    with_profile["p_profile_index"] = json!(index);
    match core.supabase.rpc(function, with_profile).await {
        Ok(value) => decode(value),
        Err(SupabaseError::Http { code, .. }) if code.as_deref() == Some(MISSING_FUNCTION) => {
            call(core, function, params).await
        }
        Err(error) => Err(error.into()),
    }
}

pub async fn create(
    core: &Arc<Core>,
    identity: &PartyIdentity,
    media: &PartyMedia,
    playback: Option<&PartyPlayback>,
) -> anyhow::Result<PartySnapshot> {
    let params = json!({
        "p_device_id": identity.device_id,
        "p_display_name": identity.display_name,
        "p_avatar_url": identity.avatar_url,
        "p_avatar_color": identity.avatar_color,
        "p_media": serde_json::to_value(media)?,
        "p_playback": serde_json::to_value(playback)?,
    });
    call_with_profile(core, "watch_party_create", identity.profile_index, params).await
}

pub async fn join(core: &Arc<Core>, code: &str, identity: &PartyIdentity) -> anyhow::Result<PartySnapshot> {
    let params = json!({
        "p_code": code,
        "p_device_id": identity.device_id,
        "p_display_name": identity.display_name,
        "p_avatar_url": identity.avatar_url,
        "p_avatar_color": identity.avatar_color,
    });
    call_with_profile(core, "watch_party_join", identity.profile_index, params).await
}

fn member_params(party_id: &str, device_id: &str) -> Value {
    json!({ "p_party_id": party_id, "p_device_id": device_id })
}

pub async fn heartbeat(core: &Arc<Core>, party_id: &str, device_id: &str) -> anyhow::Result<PartySnapshot> {
    call(core, "watch_party_heartbeat", member_params(party_id, device_id)).await
}

pub async fn update(
    core: &Arc<Core>,
    party_id: &str,
    device_id: &str,
    media: Option<&PartyMedia>,
    playback: Option<&PartyPlayback>,
) -> anyhow::Result<PartySnapshot> {
    let mut params = member_params(party_id, device_id);
    if let Some(media) = media {
        params["p_media"] = serde_json::to_value(media)?;
    }
    if let Some(playback) = playback {
        params["p_playback"] = serde_json::to_value(playback)?;
    }
    call(core, "watch_party_update", params).await
}

pub async fn leave(core: &Arc<Core>, party_id: &str, device_id: &str) -> anyhow::Result<PartySnapshot> {
    call(core, "watch_party_leave", member_params(party_id, device_id)).await
}

pub async fn end(core: &Arc<Core>, party_id: &str, device_id: &str) -> anyhow::Result<PartySnapshot> {
    call(core, "watch_party_end", member_params(party_id, device_id)).await
}

pub async fn set_host_only(
    core: &Arc<Core>,
    party_id: &str,
    device_id: &str,
    host_only: bool,
) -> anyhow::Result<PartySnapshot> {
    let mut params = member_params(party_id, device_id);
    params["p_host_only"] = json!(host_only);
    call(core, "watch_party_set_host_only", params).await
}

pub async fn remove_member(
    core: &Arc<Core>,
    party_id: &str,
    device_id: &str,
    member_id: &str,
) -> anyhow::Result<PartySnapshot> {
    let mut params = member_params(party_id, device_id);
    params["p_member_id"] = json!(member_id);
    call(core, "watch_party_remove_member", params).await
}

pub async fn send_message(
    core: &Arc<Core>,
    party_id: &str,
    device_id: &str,
    body: &str,
    client_id: &str,
) -> anyhow::Result<PartyChatSendResult> {
    let mut params = member_params(party_id, device_id);
    params["p_body"] = json!(body);
    params["p_client_id"] = json!(client_id);
    decode(core.supabase.rpc("watch_party_send_message", params).await?)
}

pub async fn list_messages(
    core: &Arc<Core>,
    party_id: &str,
    device_id: &str,
    after: Option<i64>,
) -> anyhow::Result<PartyChatHistory> {
    let mut params = member_params(party_id, device_id);
    if let Some(after) = after {
        params["p_after"] = json!(after);
    }
    decode(core.supabase.rpc("watch_party_list_messages", params).await?)
}

pub async fn clock(core: &Arc<Core>) -> anyhow::Result<i64> {
    decode(core.supabase.rpc("watch_party_clock", json!({})).await?)
}

pub async fn enabled(core: &Arc<Core>) -> anyhow::Result<bool> {
    decode(core.supabase.rpc("watch_party_enabled", json!({})).await?)
}
