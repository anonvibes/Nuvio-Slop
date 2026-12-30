//! Supabase Realtime channels (supabase-kt `Realtime`, used by the watch party): Phoenix messages over a
//! websocket with broadcast and presence. 15 s heartbeat, reconnect after 3 s. One socket per channel.
//! `RealtimeSocketFactory`'s replay of a lost heartbeat has no counterpart: the heartbeat state here is
//! reset with every new socket.
//!
//! ```ignore
//! let (channel, mut events) = core.supabase.channel("watch-party:ID", ChannelOptions { is_private: true, presence_key: Some(member), ..Default::default() })?;
//! while let Some(event) = events.recv().await { .. }
//! channel.send("state", json!({..}));   // ignored unless subscribed, like Kotlin PartyChannel
//! channel.track(json!({..}));
//! channel.close();                       // dropping the channel closes it too
//! ```

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use serde_json::{json, Map, Value};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

use super::config;
use super::network::supabase_endpoint;
use super::supabase::{SupabaseClient, SupabaseResult};

const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(15);
const RECONNECT_DELAY: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, Default)]
pub struct ChannelOptions {
    pub is_private: bool,
    pub receive_own_broadcasts: bool,
    pub acknowledge_broadcasts: bool,
    /// Presence key; None = a server-chosen one.
    pub presence_key: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Presence {
    pub presence_ref: String,
    pub state: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RealtimeEvent {
    Broadcast { event: String, payload: Value },
    Presence { joins: HashMap<String, Presence>, leaves: HashMap<String, Presence> },
    /// True once the channel is subscribed, false when it is lost.
    Status(bool),
}

enum Command {
    Broadcast(String, Value),
    Track(Value),
    Close,
}

pub struct RealtimeChannel {
    commands: mpsc::UnboundedSender<Command>,
    subscribed: Arc<AtomicBool>,
}

impl RealtimeChannel {
    pub fn is_subscribed(&self) -> bool {
        self.subscribed.load(Ordering::SeqCst)
    }

    pub fn send(&self, event: &str, payload: Value) {
        if self.is_subscribed() {
            let _ = self.commands.send(Command::Broadcast(event.to_string(), payload));
        }
    }

    pub fn track(&self, payload: Value) {
        if self.is_subscribed() {
            let _ = self.commands.send(Command::Track(payload));
        }
    }

    pub fn close(&self) {
        self.subscribed.store(false, Ordering::SeqCst);
        let _ = self.commands.send(Command::Close);
    }
}

impl SupabaseClient {
    /// Creates and subscribes a channel. Must run inside a tokio runtime.
    pub fn channel(&self, topic: &str, options: ChannelOptions) -> SupabaseResult<(RealtimeChannel, mpsc::UnboundedReceiver<RealtimeEvent>)> {
        let endpoint = self.endpoint()?;
        let (command_tx, command_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let subscribed = Arc::new(AtomicBool::new(false));
        let worker = Worker {
            client: self.clone(),
            url: websocket_url(&endpoint.url, &endpoint.key),
            topic: format!("realtime:{topic}"),
            options,
            commands: command_rx,
            events: event_tx,
            subscribed: subscribed.clone(),
            next_ref: 0,
        };
        tokio::spawn(worker.run());
        Ok((RealtimeChannel { commands: command_tx, subscribed }, event_rx))
    }
}

fn websocket_url(backend_url: &str, key: &str) -> String {
    let base = supabase_endpoint::realtime_url(backend_url);
    let (path, query) = base.split_once('?').unwrap_or((base.as_str(), ""));
    let key: String = url::form_urlencoded::byte_serialize(key.as_bytes()).collect();
    format!("{path}/websocket?{query}&apikey={key}&vsn=1.0.0")
}

struct Worker {
    client: SupabaseClient,
    url: String,
    topic: String,
    options: ChannelOptions,
    commands: mpsc::UnboundedReceiver<Command>,
    events: mpsc::UnboundedSender<RealtimeEvent>,
    subscribed: Arc<AtomicBool>,
    next_ref: u64,
}

impl Worker {
    fn set_subscribed(&self, value: bool) {
        if self.subscribed.swap(value, Ordering::SeqCst) != value {
            let _ = self.events.send(RealtimeEvent::Status(value));
        }
    }

    fn reference(&mut self) -> String {
        self.next_ref += 1;
        self.next_ref.to_string()
    }

    fn join_payload(&self, token: Option<&str>) -> Value {
        let mut payload = json!({
            "config": {
                "broadcast": { "ack": self.options.acknowledge_broadcasts, "self": self.options.receive_own_broadcasts },
                "presence": { "key": self.options.presence_key.clone().unwrap_or_default() },
                "postgres_changes": [],
                "private": self.options.is_private,
            }
        });
        if let Some(token) = token {
            payload["access_token"] = json!(token);
        }
        payload
    }

    /// Returns when the channel is closed.
    async fn run(mut self) {
        loop {
            let finished = self.connection().await;
            self.set_subscribed(false);
            if finished {
                return;
            }
            // Wait before reconnecting, still honouring a close.
            let delay = tokio::time::sleep(RECONNECT_DELAY);
            tokio::pin!(delay);
            loop {
                tokio::select! {
                    _ = &mut delay => break,
                    command = self.commands.recv() => if matches!(command, None | Some(Command::Close)) { return },
                }
            }
        }
    }

    /// One socket's life. True = closed on purpose, false = reconnect.
    async fn connection(&mut self) -> bool {
        let Ok(mut request) = self.url.as_str().into_client_request() else { return true };
        if let Ok(agent) = config::backend_user_agent().parse() {
            request.headers_mut().insert("User-Agent", agent);
        }
        let connect = tokio::time::timeout(Duration::from_secs(10), tokio_tungstenite::connect_async(request));
        tokio::pin!(connect);
        let socket = loop {
            tokio::select! {
                result = &mut connect => match result {
                    Ok(Ok((socket, _))) => break socket,
                    _ => return false,
                },
                command = self.commands.recv() => if matches!(command, None | Some(Command::Close)) { return true },
            }
        };
        let (mut write, mut read) = socket.split();
        let mut sessions = self.client.session().subscribe();
        sessions.borrow_and_update();
        let token = self.client.access_token().await.ok().flatten();
        let join_ref = self.reference();
        let join = self.message("phx_join", self.join_payload(token.as_deref()), &join_ref, &join_ref);
        if write.send(join).await.is_err() {
            return false;
        }
        let mut heartbeat = tokio::time::interval_at(tokio::time::Instant::now() + HEARTBEAT_INTERVAL, HEARTBEAT_INTERVAL);
        let mut unanswered: Option<String> = None;
        loop {
            let outgoing = tokio::select! {
                _ = heartbeat.tick() => {
                    if unanswered.is_some() {
                        return false;
                    }
                    let reference = self.reference();
                    unanswered = Some(reference.clone());
                    Message::Text(json!({ "topic": "phoenix", "event": "heartbeat", "payload": {}, "ref": reference }).to_string())
                }
                changed = sessions.changed() => {
                    if changed.is_err() {
                        return true;
                    }
                    let token = sessions.borrow_and_update().as_ref().map(|s| s.access_token().to_string());
                    let Some(token) = token else { continue };
                    let reference = self.reference();
                    self.message("access_token", json!({ "access_token": token }), &reference, &join_ref)
                }
                command = self.commands.recv() => match command {
                    None | Some(Command::Close) => {
                        let reference = self.reference();
                        let leave = self.message("phx_leave", json!({}), &reference, &join_ref);
                        let _ = write.send(leave).await;
                        let _ = write.close().await;
                        return true;
                    }
                    Some(Command::Broadcast(event, payload)) => {
                        let reference = self.reference();
                        self.message("broadcast", json!({ "type": "broadcast", "event": event, "payload": payload }), &reference, &join_ref)
                    }
                    Some(Command::Track(payload)) => {
                        let reference = self.reference();
                        self.message("presence", json!({ "type": "presence", "event": "track", "payload": payload }), &reference, &join_ref)
                    }
                },
                incoming = read.next() => {
                    let text = match incoming {
                        Some(Ok(Message::Text(text))) => text,
                        Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return false,
                        Some(Ok(_)) => continue,
                    };
                    let Ok(message) = serde_json::from_str::<Value>(&text) else { continue };
                    let reference = message.get("ref").and_then(Value::as_str);
                    let event = message.get("event").and_then(Value::as_str).unwrap_or("");
                    let payload = message.get("payload").cloned().unwrap_or(Value::Null);
                    if message.get("topic").and_then(Value::as_str) == Some("phoenix") {
                        if reference.is_some() && reference == unanswered.as_deref() {
                            unanswered = None;
                        }
                        continue;
                    }
                    if message.get("topic").and_then(Value::as_str) != Some(self.topic.as_str()) {
                        continue;
                    }
                    match event {
                        "phx_reply" if reference == Some(join_ref.as_str()) => {
                            if payload.get("status").and_then(Value::as_str) == Some("ok") {
                                self.set_subscribed(true);
                            } else {
                                return false;
                            }
                        }
                        "phx_error" => return false,
                        "phx_close" if message.get("join_ref").and_then(Value::as_str).map(|r| r == join_ref).unwrap_or(true) => return false,
                        "broadcast" => {
                            if let Some(name) = payload.get("event").and_then(Value::as_str) {
                                let _ = self.events.send(RealtimeEvent::Broadcast {
                                    event: name.to_string(),
                                    payload: payload.get("payload").cloned().unwrap_or_else(|| json!({})),
                                });
                            }
                        }
                        "presence_state" => {
                            let joins = presences(Some(&payload));
                            let _ = self.events.send(RealtimeEvent::Presence { joins, leaves: HashMap::new() });
                        }
                        "presence_diff" => {
                            let _ = self.events.send(RealtimeEvent::Presence {
                                joins: presences(payload.get("joins")),
                                leaves: presences(payload.get("leaves")),
                            });
                        }
                        _ => {}
                    }
                    continue;
                }
            };
            if write.send(outgoing).await.is_err() {
                return false;
            }
        }
    }

    fn message(&self, event: &str, payload: Value, reference: &str, join_ref: &str) -> Message {
        Message::Text(json!({ "topic": self.topic, "event": event, "payload": payload, "ref": reference, "join_ref": join_ref }).to_string())
    }
}

/// `{ key: { metas: [ { phx_ref, ..state } ] } }` -> the first entry of each key.
fn presences(value: Option<&Value>) -> HashMap<String, Presence> {
    let mut out = HashMap::new();
    for (key, entry) in value.and_then(Value::as_object).into_iter().flatten() {
        let Some(meta) = entry.get("metas").and_then(Value::as_array).and_then(|m| m.first()).and_then(Value::as_object) else { continue };
        let mut state: Map<String, Value> = meta.clone();
        let presence_ref = state.remove("phx_ref").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        state.remove("phx_ref_prev");
        out.insert(key.clone(), Presence { presence_ref, state: Value::Object(state) });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_and_presence_shapes() {
        assert_eq!(websocket_url("http://127.0.0.1:1", "a b"), "ws://127.0.0.1:1/realtime/v1/websocket?nuvio_realtime=1&apikey=a+b&vsn=1.0.0");
        let found = presences(Some(&json!({ "m1": { "metas": [{ "phx_ref": "r", "name": "x" }] } })));
        assert_eq!(found["m1"], Presence { presence_ref: "r".into(), state: json!({ "name": "x" }) });
    }

    #[tokio::test]
    async fn joins_receives_and_sends_against_a_local_server() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            let read = |m: Message| serde_json::from_str::<Value>(m.to_text().unwrap()).unwrap();
            let join = read(socket.next().await.unwrap().unwrap());
            assert_eq!(join["event"], "phx_join");
            assert_eq!(join["topic"], "realtime:watch-party:p");
            assert_eq!(join["payload"]["config"]["private"], true);
            let topic = join["topic"].clone();
            for message in [
                json!({ "topic": topic, "event": "phx_reply", "payload": { "status": "ok" }, "ref": join["ref"] }),
                json!({ "topic": topic, "event": "broadcast", "payload": { "type": "broadcast", "event": "chat", "payload": { "a": 1 } } }),
            ] {
                socket.send(Message::Text(message.to_string())).await.unwrap();
            }
            let sent = read(socket.next().await.unwrap().unwrap());
            let leave = read(socket.next().await.unwrap().unwrap());
            (sent, leave)
        });
        let client = SupabaseClient::new(
            false,
            Some(config::ServerEndpoint::new(&url, "k")),
            Box::<crate::core::supabase::MemorySessionStore>::default(),
        )
        .unwrap();
        let options = ChannelOptions { is_private: true, presence_key: Some("m".into()), ..Default::default() };
        let (channel, mut events) = client.channel("watch-party:p", options).unwrap();
        assert_eq!(events.recv().await, Some(RealtimeEvent::Status(true)));
        assert_eq!(events.recv().await, Some(RealtimeEvent::Broadcast { event: "chat".into(), payload: json!({ "a": 1 }) }));
        channel.send("state", json!({ "b": 2 }));
        channel.close();
        let (sent, leave) = server.await.unwrap();
        assert_eq!(sent["payload"], json!({ "type": "broadcast", "event": "state", "payload": { "b": 2 } }));
        assert_eq!(leave["event"], "phx_leave");
    }
}
