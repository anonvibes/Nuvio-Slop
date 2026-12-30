//! Kotlin features/party/PartyChannel.kt, with the part of supabase-kt's Realtime it uses (Phoenix
//! protocol over a websocket): a private broadcast + presence channel, 15 s heartbeat, 7 s reconnect.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use serde_json::{json, Map, Value};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use crate::core::{log, Core};

pub const PARTY_EVENTS: [&str; 10] =
    ["state", "state_request", "status", "control", "member_joined", "member_left", "ended", "media", "stream", "chat"];

const HEARTBEAT: Duration = Duration::from_secs(15);
const RECONNECT_DELAY: Duration = Duration::from_secs(7);
const JOIN_REF: &str = "1";

#[derive(Debug, PartialEq)]
pub enum ChannelEvent {
    Message(String, Value),
    /// Presence key -> the tracked state.
    Presence { joins: Map<String, Value>, leaves: Map<String, Value> },
    Connected(bool),
}

enum Command {
    Broadcast(String, Value),
    Track(Value),
    Close,
}

pub struct PartyChannel {
    commands: mpsc::UnboundedSender<Command>,
    connected: Arc<AtomicBool>,
}

impl PartyChannel {
    /// Starts connecting; everything the channel hears arrives on the returned receiver.
    pub fn open(core: Arc<Core>, party_id: &str, member_id: &str) -> (Self, mpsc::UnboundedReceiver<ChannelEvent>) {
        let (commands, command_rx) = mpsc::unbounded_channel();
        let (events, event_rx) = mpsc::unbounded_channel();
        let connected = Arc::new(AtomicBool::new(false));
        let topic = format!("realtime:watch-party:{party_id}");
        tokio::spawn(run(core, topic, member_id.to_string(), command_rx, events, connected.clone()));
        (Self { commands, connected }, event_rx)
    }

    /// Dropped while not subscribed, as in Kotlin.
    pub fn send(&self, event: &str, payload: Value) {
        if self.connected.load(Ordering::SeqCst) {
            let _ = self.commands.send(Command::Broadcast(event.to_string(), payload));
        }
    }

    pub fn track(&self, payload: Value) {
        if self.connected.load(Ordering::SeqCst) {
            let _ = self.commands.send(Command::Track(payload));
        }
    }

    pub fn close(&self) {
        self.connected.store(false, Ordering::SeqCst);
        let _ = self.commands.send(Command::Close);
    }
}

fn websocket_url(base: &str, key: &str) -> Option<String> {
    let (scheme, rest) = base.split_once("://")?;
    let scheme = if scheme.eq_ignore_ascii_case("http") { "ws" } else { "wss" };
    let key: String = url::form_urlencoded::byte_serialize(key.as_bytes()).collect();
    Some(format!("{scheme}://{}/realtime/v1/websocket?apikey={key}&vsn=1.0.0", rest.trim_end_matches('/')))
}

fn frame(topic: &str, event: &str, payload: Value, reference: &str) -> Message {
    Message::Text(
        json!({ "topic": topic, "event": event, "payload": payload, "ref": reference, "join_ref": JOIN_REF }).to_string(),
    )
}

fn presence_states(value: Option<&Value>) -> Map<String, Value> {
    let mut states = Map::new();
    for (key, entry) in value.and_then(Value::as_object).into_iter().flatten() {
        let mut state = entry
            .get("metas")
            .and_then(|m| m.get(0))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        state.remove("phx_ref");
        state.remove("phx_ref_prev");
        states.insert(key.clone(), Value::Object(state));
    }
    states
}

/// Turns one server message into channel events. `Err` = the channel dropped and must rejoin.
fn read_message(topic: &str, text: &str, connected: &AtomicBool) -> Result<Option<ChannelEvent>, ()> {
    let Ok(message) = serde_json::from_str::<Value>(text) else { return Ok(None) };
    if message["topic"].as_str() != Some(topic) {
        return Ok(None);
    }
    let payload = &message["payload"];
    Ok(match message["event"].as_str().unwrap_or("") {
        "phx_reply" if message["ref"].as_str() == Some(JOIN_REF) => {
            if payload["status"].as_str() != Some("ok") {
                return Err(());
            }
            connected.store(true, Ordering::SeqCst);
            Some(ChannelEvent::Connected(true))
        }
        "phx_error" | "phx_close" => return Err(()),
        "broadcast" => payload["event"]
            .as_str()
            .filter(|event| PARTY_EVENTS.contains(event) && payload["payload"].is_object())
            .map(|event| ChannelEvent::Message(event.to_string(), payload["payload"].clone())),
        "presence_state" => {
            Some(ChannelEvent::Presence { joins: presence_states(Some(payload)), leaves: Map::new() })
        }
        "presence_diff" => Some(ChannelEvent::Presence {
            joins: presence_states(payload.get("joins")),
            leaves: presence_states(payload.get("leaves")),
        }),
        _ => None,
    })
}

async fn run(
    core: Arc<Core>,
    topic: String,
    member_id: String,
    mut commands: mpsc::UnboundedReceiver<Command>,
    events: mpsc::UnboundedSender<ChannelEvent>,
    connected: Arc<AtomicBool>,
) {
    loop {
        if session(&core, &topic, &member_id, &mut commands, &events, &connected).await {
            return;
        }
        if connected.swap(false, Ordering::SeqCst) {
            let _ = events.send(ChannelEvent::Connected(false));
        }
        let wait = tokio::time::sleep(RECONNECT_DELAY);
        tokio::pin!(wait);
        loop {
            tokio::select! {
                _ = &mut wait => break,
                command = commands.recv() => {
                    if matches!(command, None | Some(Command::Close)) {
                        return;
                    }
                }
            }
        }
    }
}

/// One websocket connection. True = closed on purpose.
async fn session(
    core: &Arc<Core>,
    topic: &str,
    member_id: &str,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    events: &mpsc::UnboundedSender<ChannelEvent>,
    connected: &AtomicBool,
) -> bool {
    let Ok(endpoint) = core.supabase.endpoint() else { return false };
    let Some(url) = websocket_url(&endpoint.url, &endpoint.key) else { return false };
    let Ok((socket, _)) = tokio_tungstenite::connect_async(url).await else {
        log::line("Party", "Watch party channel failed");
        return false;
    };
    let (mut write, mut read) = socket.split();
    let mut token = core.supabase.access_token().await.ok().flatten();
    let join = json!({
        "config": {
            "broadcast": { "ack": false, "self": false },
            "presence": { "key": member_id, "enabled": true },
            "postgres_changes": [],
            "private": true,
        },
        "access_token": token.clone().unwrap_or_else(|| endpoint.key.clone()),
    });
    if write.send(frame(topic, "phx_join", join, JOIN_REF)).await.is_err() {
        return false;
    }
    let mut next_ref: u64 = 1;
    let mut heartbeat = tokio::time::interval_at(tokio::time::Instant::now() + HEARTBEAT, HEARTBEAT);
    loop {
        let outgoing = tokio::select! {
            incoming = read.next() => match incoming {
                Some(Ok(Message::Text(text))) => match read_message(topic, &text, connected) {
                    Ok(Some(event)) => {
                        let _ = events.send(event);
                        continue;
                    }
                    Ok(None) => continue,
                    Err(()) => return false,
                },
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return false,
                Some(Ok(_)) => continue,
            },
            command = commands.recv() => match command {
                Some(Command::Broadcast(event, payload)) => {
                    next_ref += 1;
                    frame(topic, "broadcast", json!({ "type": "broadcast", "event": event, "payload": payload }), &next_ref.to_string())
                }
                Some(Command::Track(payload)) => {
                    next_ref += 1;
                    frame(topic, "presence", json!({ "type": "presence", "event": "track", "payload": payload }), &next_ref.to_string())
                }
                Some(Command::Close) | None => {
                    next_ref += 1;
                    let _ = write.send(frame(topic, "phx_leave", json!({}), &next_ref.to_string())).await;
                    let _ = write.close().await;
                    return true;
                }
            },
            _ = heartbeat.tick() => {
                next_ref += 1;
                let fresh = core.supabase.access_token().await.ok().flatten();
                if fresh.is_some() && fresh != token {
                    token = fresh;
                    let message = frame(topic, "access_token", json!({ "access_token": token }), &next_ref.to_string());
                    if write.send(message).await.is_err() {
                        return false;
                    }
                    next_ref += 1;
                }
                frame("phoenix", "heartbeat", json!({}), &next_ref.to_string())
            }
        };
        if write.send(outgoing).await.is_err() {
            return false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_server_messages() {
        let connected = AtomicBool::new(false);
        let topic = "realtime:watch-party:p";
        let reply = json!({ "topic": topic, "event": "phx_reply", "ref": "1", "payload": { "status": "ok" } });
        assert_eq!(read_message(topic, &reply.to_string(), &connected), Ok(Some(ChannelEvent::Connected(true))));
        assert!(connected.load(Ordering::SeqCst));
        let diff = json!({ "topic": topic, "event": "presence_diff", "payload": {
            "joins": { "m": { "metas": [{ "phx_ref": "x", "status": "ready" }] } }, "leaves": {} } });
        let Ok(Some(ChannelEvent::Presence { joins, .. })) = read_message(topic, &diff.to_string(), &connected) else {
            panic!("presence expected");
        };
        assert_eq!(joins["m"], json!({ "status": "ready" }));
        assert_eq!(
            websocket_url("http://127.0.0.1:1", "a b").as_deref(),
            Some("ws://127.0.0.1:1/realtime/v1/websocket?apikey=a+b&vsn=1.0.0")
        );
    }
}
