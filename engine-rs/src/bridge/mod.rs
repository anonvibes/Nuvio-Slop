//! The protocol server the Tauri shell talks to, as DesktopBridgeRuntime.kt does it:
//!   POST /rpc     {"id","method","params":{},"epoch"?}  ->  {"id","epoch","result"} | {"id","epoch","error":{"code","message"}}
//!   WS   /events  server pushes {"topic","epoch","revision","data"}; initial snapshots first
//! Both need `Authorization: Bearer <token>` (the token read from stdin). Listens on 127.0.0.1, port chosen by the OS.

pub mod params;

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use futures::{SinkExt, StreamExt};
use parking_lot::{Mutex, RwLock};
use serde_json::{json, Map, Value};
use tokio::sync::mpsc;

pub use params::Params;

/// Largest /rpc request body accepted.
pub const MAX_REQUEST_BYTES: usize = 64 * 1024 * 1024;
/// Largest event frame; the shell accepts the same (supervisor.rs MAX_EVENT_BYTES).
pub const MAX_EVENT_BYTES: usize = 256 * 1024 * 1024;
/// Request ids longer than this are refused.
pub const MAX_ID_LENGTH: usize = 128;
/// Error messages are cut to this many characters (Kotlin `safeMessage`).
pub const MAX_ERROR_MESSAGE_CHARS: usize = 500;

/// Kotlin `BridgeFeatureException(code, message)`. Any other failure is `operation_failed`.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub struct BridgeError {
    pub code: String,
    pub message: String,
}

impl BridgeError {
    /// A failure with a code the screens know (see `safe_error_code` in supervisor.rs), e.g. "ALREADY_CONNECTED".
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self { code: code.to_string(), message: message.into() }
    }
    /// Kotlin `error("...")` / `require(...)`: code "operation_failed".
    pub fn failed(message: impl Into<String>) -> Self {
        Self::new("operation_failed", message)
    }
    /// The request belongs to an older profile/session epoch (HTTP 409, code "stale_epoch").
    pub fn stale() -> Self {
        Self::new("stale_epoch", "Request epoch is stale")
    }
}

pub(crate) fn invalid(message: impl Into<String>) -> BridgeError {
    BridgeError::new("INVALID_ARGUMENT", message)
}

pub(crate) fn required_str(params: &Params, key: &str) -> Result<String, BridgeError> {
    params.opt_str(key).ok_or_else(|| invalid(format!("{key} is required")))
}

pub(crate) fn required_bool(params: &Params, key: &str) -> Result<bool, BridgeError> {
    params.opt_bool(key).ok_or_else(|| invalid(format!("{key} must be a boolean")))
}

impl From<anyhow::Error> for BridgeError {
    fn from(error: anyhow::Error) -> Self {
        match error.downcast::<BridgeError>() {
            Ok(bridge) => bridge,
            Err(other) => Self::failed(other.to_string()),
        }
    }
}
impl From<serde_json::Error> for BridgeError {
    fn from(error: serde_json::Error) -> Self {
        Self::failed(error.to_string())
    }
}
impl From<crate::core::SupabaseError> for BridgeError {
    fn from(error: crate::core::SupabaseError) -> Self {
        Self::failed(error.to_string())
    }
}
impl From<crate::core::HttpError> for BridgeError {
    fn from(error: crate::core::HttpError) -> Self {
        Self::failed(error.to_string())
    }
}
impl From<std::io::Error> for BridgeError {
    fn from(error: std::io::Error) -> Self {
        Self::failed(error.to_string())
    }
}

pub type BridgeResult = Result<Value, BridgeError>;
type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;
type Handler = Arc<dyn Fn(Params, CallContext) -> BoxFuture<BridgeResult> + Send + Sync>;
type Snapshot = Arc<dyn Fn() -> BoxFuture<Option<Value>> + Send + Sync>;

/// What a handler is told about its call.
#[derive(Debug, Clone)]
pub struct CallContext {
    /// The request id (Kotlin `dispatch(method, params, id)`).
    pub id: String,
    pub method: String,
    /// The engine epoch when the call started.
    pub epoch: u64,
}

/// Per-method rules, taken from the sets in DesktopBridgeRuntime.kt.
#[derive(Debug, Clone, Copy, Default)]
pub struct MethodOptions {
    /// In Kotlin `epochOptionalMethods`: the request may omit "epoch".
    pub epoch_optional: bool,
    /// In Kotlin `epochChangingMethods`: the call itself may bump the epoch (sign-in, profile switch).
    pub epoch_changing: bool,
    /// Kotlin `runsBesideOtherCalls`: slow read-only lookups that must not wait for, or block, other calls.
    pub concurrent: bool,
    /// Answer even if the epoch moved while running (only "session.snapshot").
    pub answer_when_stale: bool,
}

impl MethodOptions {
    /// Ordinary call: needs an epoch, runs one at a time.
    pub const SERIAL: Self = Self { epoch_optional: false, epoch_changing: false, concurrent: false, answer_when_stale: false };
    /// Slow read-only lookup that runs beside other calls.
    pub const CONCURRENT: Self = Self { epoch_optional: false, epoch_changing: false, concurrent: true, answer_when_stale: false };
    pub const fn epoch_optional(mut self) -> Self {
        self.epoch_optional = true;
        self
    }
    pub const fn epoch_changing(mut self) -> Self {
        self.epoch_changing = true;
        self
    }
    pub const fn answer_when_stale(mut self) -> Self {
        self.answer_when_stale = true;
        self
    }
}

/// Rules applied to every call and event (DesktopBridgeRuntime.kt: Plex art links, Kids checks and the
/// work `dispatchFeature` does around a call).
#[async_trait::async_trait]
pub trait BridgeFilters: Send + Sync {
    /// Before a handler runs; an error refuses the call.
    fn request(&self, method: &str, params: Params) -> Result<Params, BridgeError>;
    /// A handler's answer, made safe for the profile.
    fn reply(&self, method: &str, result: Value) -> Value;
    /// Links the screens cannot open themselves, rewritten.
    fn screen_links(&self, value: Value) -> Value;
    /// An event's data; None drops the event.
    fn event(&self, topic: &str, data: Value) -> Option<Value>;
    /// Before a handler runs, inside the call lock. The answer is handed to `after_call`.
    async fn before_call(&self, _method: &str, _params: &Params) -> Option<i32> {
        None
    }
    /// After a handler succeeded and before its reply goes out, still inside the call lock.
    /// `beside` = the call ran beside other calls.
    async fn after_call(&self, _method: &str, _beside: bool, _before: Option<i32>) {}
}

struct Method {
    handler: Handler,
    options: MethodOptions,
}

#[derive(Default)]
struct Events {
    clients: Vec<(u64, mpsc::UnboundedSender<String>)>,
    /// Kotlin `sourceVersions`: how many times each topic was emitted.
    versions: HashMap<String, u64>,
    next_client: u64,
}

struct Inner {
    methods: RwLock<HashMap<String, Method>>,
    snapshots: RwLock<Vec<(String, Snapshot)>>,
    epoch: AtomicU64,
    revisions: AtomicU64,
    events: Mutex<Events>,
    rpc_mutex: tokio::sync::Mutex<()>,
    token: RwLock<Option<String>>,
    server: Mutex<Option<tokio::task::JoinHandle<()>>>,
    shutdown: tokio::sync::Notify,
    port: AtomicU64,
    extra_routes: Mutex<Option<Router>>,
    filters: RwLock<Option<Arc<dyn BridgeFilters>>>,
    /// Which first snapshots a new screen gets, in this order. None = all, as registered.
    snapshot_order: RwLock<Option<Vec<String>>>,
    /// Grows with every playback.start, playback.stop and app.shutdown: a start still waiting for its
    /// turn when it moved is cancelled (Kotlin `requestJobs["playback"]`).
    playback_generation: AtomicU64,
}

/// Cheap to clone. Reach it as `core.bridge`.
#[derive(Clone)]
pub struct Bridge {
    inner: Arc<Inner>,
}

impl Default for Bridge {
    fn default() -> Self {
        Self::new()
    }
}

impl Bridge {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                methods: RwLock::new(HashMap::new()),
                snapshots: RwLock::new(Vec::new()),
                epoch: AtomicU64::new(1),
                revisions: AtomicU64::new(0),
                events: Mutex::new(Events::default()),
                rpc_mutex: tokio::sync::Mutex::new(()),
                token: RwLock::new(None),
                server: Mutex::new(None),
                shutdown: tokio::sync::Notify::new(),
                port: AtomicU64::new(0),
                extra_routes: Mutex::new(None),
                filters: RwLock::new(None),
                snapshot_order: RwLock::new(None),
                playback_generation: AtomicU64::new(0),
            }),
        }
    }

    // ---- registration ----------------------------------------------------------------------

    /// Registers the handler for one protocol method (e.g. "library.toggle"). Panics on a duplicate
    /// name, so two areas can never both claim a method.
    pub fn register<F, Fut>(&self, method: &str, options: MethodOptions, handler: F)
    where
        F: Fn(Params, CallContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = BridgeResult> + Send + 'static,
    {
        let handler: Handler = Arc::new(move |params, context| Box::pin(handler(params, context)));
        let previous = self.inner.methods.write().insert(method.to_string(), Method { handler, options });
        assert!(previous.is_none(), "bridge method registered twice: {method}");
    }

    /// Registers what a newly connected screen is sent first for `topic` (Kotlin `sendInitialSnapshots`).
    /// Return None to send nothing. Snapshots go out in registration order.
    pub fn register_snapshot<F, Fut>(&self, topic: &str, snapshot: F)
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Option<Value>> + Send + 'static,
    {
        let snapshot: Snapshot = Arc::new(move || Box::pin(snapshot()));
        let mut snapshots = self.inner.snapshots.write();
        assert!(!snapshots.iter().any(|(name, _)| name == topic), "bridge snapshot registered twice: {topic}");
        snapshots.push((topic.to_string(), snapshot));
    }

    pub fn has_snapshot(&self, topic: &str) -> bool {
        self.inner.snapshots.read().iter().any(|(name, _)| name == topic)
    }

    /// Kotlin `sendInitialSnapshots`: a new screen is sent exactly these topics, in this order.
    pub fn set_snapshot_order(&self, topics: &[&str]) {
        *self.inner.snapshot_order.write() = Some(topics.iter().map(|t| t.to_string()).collect());
    }

    fn initial_snapshots(&self) -> Vec<(String, Snapshot)> {
        let registered = self.inner.snapshots.read().clone();
        match self.inner.snapshot_order.read().as_ref() {
            Some(order) => order.iter().filter_map(|topic| registered.iter().find(|(name, _)| name == topic).cloned()).collect(),
            None => registered,
        }
    }

    /// The lock ordinary calls run under (Kotlin `rpcMutex`), for observers that must not run in the
    /// middle of one. Never take it inside a call that does not run beside others: it is not reentrant.
    pub async fn lock_calls(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.inner.rpc_mutex.lock().await
    }

    /// Extra plain HTTP routes on the same port (Kotlin `get("/plex-art")` etc.). Call from `register`, before `start`.
    /// These routes are NOT behind the bearer token, exactly like the Kotlin ones.
    pub fn add_routes(&self, routes: Router) {
        let mut extra = self.inner.extra_routes.lock();
        *extra = Some(match extra.take() {
            Some(existing) => existing.merge(routes),
            None => routes,
        });
    }

    pub fn has_method(&self, method: &str) -> bool {
        self.inner.methods.read().contains_key(method)
    }

    pub fn method_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.inner.methods.read().keys().cloned().collect();
        names.sort();
        names
    }

    pub fn set_filters(&self, filters: Arc<dyn BridgeFilters>) {
        *self.inner.filters.write() = Some(filters);
    }

    fn filters(&self) -> Option<Arc<dyn BridgeFilters>> {
        self.inner.filters.read().clone()
    }

    // ---- epoch and events ------------------------------------------------------------------

    /// Kotlin `epoch`: starts at 1, grows whenever the signed-in user or active profile changes.
    pub fn epoch(&self) -> u64 {
        self.inner.epoch.load(Ordering::SeqCst)
    }

    /// Kotlin `currentEpoch.incrementAndGet()`. Events emitted for the old epoch are dropped from now on.
    pub fn bump_epoch(&self) -> u64 {
        self.inner.epoch.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Kotlin `emit(topic, data)`: sends `{"topic","epoch","revision","data"}` to every connected screen.
    /// `data` must be a JSON object. Safe to call from anywhere, with or without listeners.
    pub fn emit(&self, topic: &str, data: Value) {
        self.emit_for_epoch(topic, data, self.epoch());
    }

    /// Like `emit`, but dropped when the engine has left `epoch` (data computed for an older profile).
    pub fn emit_for_epoch(&self, topic: &str, data: Value, epoch: u64) {
        // Filtered before the lock: the filters read other state.
        let data = match self.filters() {
            Some(filters) if epoch == self.epoch() => filters.event(topic, data),
            _ => Some(data),
        };
        let mut events = self.inner.events.lock();
        *events.versions.entry(topic.to_string()).or_insert(0) += 1;
        if epoch != self.epoch() {
            return;
        }
        let Some(data) = data else { return };
        if events.clients.is_empty() {
            return;
        }
        let message = self.event_json(topic, data);
        events.clients.retain(|(_, client)| client.send(message.clone()).is_ok());
    }

    fn event_json(&self, topic: &str, data: Value) -> String {
        json!({ "topic": topic, "epoch": self.epoch(), "revision": self.inner.revisions.fetch_add(1, Ordering::SeqCst) + 1, "data": data }).to_string()
    }

    fn topic_version(&self, topic: &str) -> u64 {
        self.inner.events.lock().versions.get(topic).copied().unwrap_or(0)
    }

    // ---- calls -----------------------------------------------------------------------------

    /// Runs a method the way /rpc would, without HTTP (no epoch check). For tests and cross-area reuse.
    pub async fn call(&self, method: &str, params: Value) -> BridgeResult {
        let (handler, _) = self.lookup(method).ok_or_else(|| BridgeError::failed(format!("Unknown method: {method}")))?;
        let params = match params {
            Value::Object(map) => Params(map),
            Value::Null => Params(Map::new()),
            _ => return Err(BridgeError::new("invalid_request", "params must be a JSON object")),
        };
        let context = CallContext { id: "internal".into(), method: method.to_string(), epoch: self.epoch() };
        let (result, save_failed) = crate::core::storage::watch_writes(handler(params, context)).await;
        saved_or_failed(result, save_failed)
    }

    fn lookup(&self, method: &str) -> Option<(Handler, MethodOptions)> {
        self.inner.methods.read().get(method).map(|m| (m.handler.clone(), m.options))
    }

    fn authorized(&self, headers: &HeaderMap) -> bool {
        let Some(header) = headers.get("authorization").and_then(|v| v.to_str().ok()) else { return false };
        let supplied = header.strip_prefix("Bearer ").unwrap_or(header).as_bytes();
        let token = self.inner.token.read();
        let Some(expected) = token.as_deref().map(str::as_bytes) else { return false };
        // Constant-time comparison, like MessageDigest.isEqual.
        supplied.len() == expected.len() && supplied.iter().zip(expected).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
    }

    // ---- server ----------------------------------------------------------------------------

    /// Starts listening on 127.0.0.1 and returns the port. `token` is the bearer secret from stdin.
    pub async fn start(&self, token: &str) -> std::io::Result<u16> {
        *self.inner.token.write() = Some(token.to_string());
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        let router = Router::new()
            .route("/rpc", post(rpc))
            .route("/events", get(events))
            .layer(DefaultBodyLimit::max(MAX_REQUEST_BYTES))
            .with_state(self.clone());
        let router = match self.inner.extra_routes.lock().clone() {
            Some(extra) => router.merge(extra),
            None => router,
        };
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        if let Some(previous) = self.inner.server.lock().replace(task) {
            previous.abort();
        }
        self.inner.port.store(port as u64, Ordering::SeqCst);
        Ok(port)
    }

    /// The port `start` returned (0 before).
    pub fn port(&self) -> u16 {
        self.inner.port.load(Ordering::SeqCst) as u16
    }

    pub async fn stop(&self) {
        if let Some(task) = self.inner.server.lock().take() {
            task.abort();
        }
        self.inner.events.lock().clients.clear();
    }

    /// The "app.shutdown" handler calls this; the binary then stops and exits.
    pub fn request_shutdown(&self) {
        self.inner.shutdown.notify_one();
    }

    pub async fn wait_for_shutdown(&self) {
        self.inner.shutdown.notified().await;
    }
}

fn error_body(id: Option<&str>, epoch: u64, code: &str, message: &str) -> Value {
    json!({ "id": id.unwrap_or(""), "epoch": epoch, "error": { "code": code, "message": message } })
}

fn reply(status: StatusCode, body: Value) -> Response {
    (status, [(axum::http::header::CONTENT_TYPE, "application/json")], body.to_string()).into_response()
}

pub(crate) fn safe_message(message: &str) -> String {
    let cut: String = message.chars().take(MAX_ERROR_MESSAGE_CHARS).collect();
    if cut.trim().is_empty() { "Operation failed".into() } else { cut }
}

async fn rpc(State(bridge): State<Bridge>, headers: HeaderMap, body: Bytes) -> Response {
    let epoch = || bridge.epoch();
    if !bridge.authorized(&headers) {
        return reply(StatusCode::UNAUTHORIZED, error_body(None, epoch(), "unauthorized", "Invalid bridge token"));
    }
    let Ok(Value::Object(request)) = serde_json::from_slice::<Value>(&body) else {
        return reply(StatusCode::BAD_REQUEST, error_body(None, epoch(), "invalid_request", "Request body must be a JSON object"));
    };
    let text = |key: &str| match request.get(key) {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::Bool(b)) => Some(b.to_string()),
        _ => None,
    };
    let id = text("id");
    let method = text("method");
    let Some(Value::Object(params)) = request.get("params").cloned() else {
        return reply(StatusCode::BAD_REQUEST, error_body(id.as_deref(), epoch(), "invalid_request", "params must be a JSON object"));
    };
    let (id, method) = match (id, method) {
        (Some(id), Some(method)) if !id.trim().is_empty() && id.chars().count() <= MAX_ID_LENGTH && !method.trim().is_empty() => (id, method),
        (id, _) => return reply(StatusCode::BAD_REQUEST, error_body(id.as_deref(), epoch(), "invalid_request", "id and method are required")),
    };
    let request_epoch = match request.get("epoch") {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) => s.parse::<u64>().ok(),
        _ => None,
    };
    let found = bridge.lookup(&method);
    let options = found.as_ref().map(|(_, options)| *options).unwrap_or_default();
    if !options.epoch_optional && request_epoch.is_none() {
        return reply(StatusCode::BAD_REQUEST, error_body(Some(&id), epoch(), "invalid_request", "epoch is required for this method"));
    }
    if request_epoch.is_some_and(|e| e != epoch()) {
        return reply(StatusCode::CONFLICT, error_body(Some(&id), epoch(), "stale_epoch", "Request epoch is stale"));
    }
    let epoch_at_start = epoch();
    // Kotlin keeps the start's job so a stop, a shutdown or a newer start cancels it while it still waits.
    let playback_start = match method.as_str() {
        "playback.start" => Some(bridge.inner.playback_generation.fetch_add(1, Ordering::SeqCst) + 1),
        "playback.stop" | "app.shutdown" => {
            bridge.inner.playback_generation.fetch_add(1, Ordering::SeqCst);
            None
        }
        _ => None,
    };
    let context = CallContext { id: id.clone(), method: method.clone(), epoch: epoch_at_start };
    let runner = bridge.clone();
    let method_name = method.clone();
    // A task of its own, so a panic in a handler becomes an error reply instead of a dropped connection.
    // Writes that fail while this call runs turn its answer into an error.
    let work = async move {
        let Some((handler, _)) = found else {
            return Err(BridgeError::failed(format!("Unknown method: {method_name}")));
        };
        let filters = runner.filters();
        let filtered = |params: Map<String, Value>| match &filters {
            Some(filters) => filters.request(&context.method, Params(params)),
            None => Ok(Params(params)),
        };
        let beside = options.concurrent;
        let _guard = if beside {
            None
        } else {
            let guard = runner.inner.rpc_mutex.lock().await;
            if request_epoch.is_some_and(|e| e != runner.epoch()) {
                return Err(BridgeError::stale());
            }
            Some(guard)
        };
        if playback_start.is_some_and(|mine| mine != runner.inner.playback_generation.load(Ordering::SeqCst)) {
            return Err(BridgeError::failed("Playback was cancelled"));
        }
        let params = filtered(params)?;
        let before = match &filters {
            Some(filters) => filters.before_call(&method_name, &Params(params.0.clone())).await,
            None => None,
        };
        let result = handler(params, context).await?;
        if let Some(filters) = &filters {
            filters.after_call(&method_name, beside, before).await;
        }
        Ok::<Value, BridgeError>(result)
    };
    let outcome = tokio::spawn(async move {
        let (result, save_failed) = crate::core::storage::watch_writes(work).await;
        saved_or_failed(result, save_failed)
    })
    .await
    .unwrap_or_else(|_| Err(BridgeError::failed("Operation failed")));
    match outcome {
        Ok(result) => {
            if epoch_at_start != epoch() && !options.epoch_changing && !options.answer_when_stale {
                reply(StatusCode::CONFLICT, error_body(Some(&id), epoch(), "stale_epoch", "Request became stale while running"))
            } else {
                let committed = epoch();
                let result = match bridge.filters() {
                    Some(filters) => {
                        let safe = filters.reply(&method, result);
                        if committed != epoch() {
                            return reply(StatusCode::CONFLICT, error_body(Some(&id), epoch(), "stale_epoch", "Profile changed while checking content"));
                        }
                        filters.screen_links(safe)
                    }
                    None => result,
                };
                reply(StatusCode::OK, json!({ "id": id, "epoch": epoch(), "result": result }))
            }
        }
        Err(error) => {
            // Messages are left out of the log: they can contain add-on URLs.
            crate::core::log::line("BridgeRpc", &format!("{method} failed code={}", error.code));
            if error.code == "stale_epoch" {
                reply(StatusCode::CONFLICT, error_body(Some(&id), epoch(), "stale_epoch", "Request epoch is stale"))
            } else {
                reply(StatusCode::OK, error_body(Some(&id), epoch(), &error.code, &safe_message(&error.message)))
            }
        }
    }
}

/// Kotlin's storage throws on a failed write, so a call that "worked" but could not save is an error.
fn saved_or_failed(result: BridgeResult, save_failed: bool) -> BridgeResult {
    match result {
        Ok(_) if save_failed => Err(BridgeError::failed(crate::core::storage::SAVE_FAILED_MESSAGE)),
        other => other,
    }
}

async fn events(State(bridge): State<Bridge>, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Response {
    if !bridge.authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    upgrade
        .max_message_size(MAX_EVENT_BYTES)
        .max_frame_size(MAX_EVENT_BYTES)
        .on_upgrade(move |socket| event_session(bridge, socket))
}

async fn event_session(bridge: Bridge, socket: WebSocket) {
    let (mut sink, mut stream) = socket.split();
    let (sender, mut queue) = mpsc::unbounded_channel::<String>();
    let client_id = {
        let mut events = bridge.inner.events.lock();
        events.next_client += 1;
        let id = events.next_client;
        events.clients.push((id, sender.clone()));
        id
    };
    let writer = tokio::spawn(async move {
        while let Some(message) = queue.recv().await {
            if sink.send(Message::Text(message)).await.is_err() {
                break;
            }
        }
    });
    // Initial snapshots, each dropped if the profile changed or the topic was emitted meanwhile.
    let snapshot_bridge = bridge.clone();
    let snapshots = tokio::spawn(async move {
        let bridge = snapshot_bridge;
        let snapshot_epoch = bridge.epoch();
        let list = bridge.initial_snapshots();
        let initial: Vec<u64> = list.iter().map(|(topic, _)| bridge.topic_version(topic)).collect();
        for ((topic, snapshot), version) in list.into_iter().zip(initial) {
            let Some(mut data) = snapshot().await else { continue };
            if let Some(filters) = bridge.filters() {
                let Some(safe) = filters.event(&topic, data) else { continue };
                data = safe;
            }
            if snapshot_epoch != bridge.epoch() {
                return;
            }
            let events = bridge.inner.events.lock();
            if events.versions.get(&topic).copied().unwrap_or(0) == version {
                let _ = sender.send(bridge.event_json(&topic, data));
            }
        }
    });
    // Server-pushed only: read until the screen goes away.
    while let Some(Ok(frame)) = stream.next().await {
        if matches!(frame, Message::Close(_)) {
            break;
        }
    }
    snapshots.abort();
    bridge.inner.events.lock().clients.retain(|(id, _)| *id != client_id);
    writer.abort();
}
