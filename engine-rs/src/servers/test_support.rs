//! Small helpers shared by the server tests.

use serde_json::Value;

use super::{ServerItemRef, ServerPlaybackEvent, ServerPlaybackEventType};
use crate::testing::Recorded;

pub(super) fn ok(body: Value) -> (u16, Value) {
    (200, body)
}

pub(super) fn param(request: &Recorded, name: &str) -> Option<String> {
    url::form_urlencoded::parse(request.query.as_bytes()).find(|(k, _)| k == name).map(|(_, v)| v.into_owned())
}

pub(super) fn reference(item_id: &str) -> ServerItemRef {
    ServerItemRef { connection_id: "c1".into(), item_id: item_id.into() }
}

pub(super) fn event(kind: ServerPlaybackEventType, position_ms: i64, is_paused: bool) -> ServerPlaybackEvent {
    ServerPlaybackEvent { kind, position_ms, is_paused }
}
