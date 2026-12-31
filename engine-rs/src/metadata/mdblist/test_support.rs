//! Kotlin MdbListTestFixtures: a frozen clock, a scripted HTTP engine and a throwaway app.
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::Arc;

use async_trait::async_trait;
use futures::future::BoxFuture;
use parking_lot::Mutex;

use super::auth::*;
use super::http::*;
use super::sync::{MdbListHttpSyncRemote, MdbListSyncRemote};
use super::values::*;
use super::tracker::MdbListTracker;
use crate::app::App;
use crate::core::time::{now_millis, test_clock};
use crate::core::Core;

pub const NOW: i64 = 1_700_000_000_000;
pub const DEVICE_RESPONSE: &str = r#"{"device_code":"device-secret","user_code":"ABCD-EFGH","verification_uri":"https://mdblist.com/oauth/device/","verification_uri_complete":"https://mdblist.com/oauth/device/?user_code=ABCD-EFGH","expires_in":300,"interval":5}"#;
pub const TOKEN_RESPONSE: &str = r#"{"access_token":"access-two","refresh_token":"refresh-two","token_type":"Bearer","expires_in":2592000,"scope":"write"}"#;

pub type Hook = Arc<dyn Fn(MdbListHttpRequest) -> BoxFuture<'static, ()> + Send + Sync>;

#[derive(Default)]
pub struct TestEngine {
    pub requests: Mutex<Vec<MdbListHttpRequest>>,
    pub responses: Mutex<VecDeque<MdbListHttpResponse>>,
    hook: Mutex<Option<Hook>>,
    /// Every request fails in transport.
    pub broken: Mutex<bool>,
}

impl TestEngine {
    pub fn reply(&self, status: u16, body: &str, headers: &[(&str, &str)]) {
        self.responses.lock().push_back(MdbListHttpResponse {
            status,
            body: body.to_string(),
            headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        });
    }
    pub fn intercept(&self, hook: impl Fn(MdbListHttpRequest) -> BoxFuture<'static, ()> + Send + Sync + 'static) {
        *self.hook.lock() = Some(Arc::new(hook));
    }
    /// An intercept that only runs a plain block.
    pub fn on_request(&self, block: impl Fn(&MdbListHttpRequest) + Send + Sync + 'static) {
        self.intercept(move |request| {
            block(&request);
            Box::pin(async {})
        });
    }
    pub fn count(&self) -> usize {
        self.requests.lock().len()
    }
    pub fn request(&self, index: usize) -> MdbListHttpRequest {
        self.requests.lock()[index].clone()
    }
    pub fn last(&self) -> MdbListHttpRequest {
        self.requests.lock().last().expect("a request").clone()
    }
    pub fn paths(&self) -> Vec<String> {
        self.requests.lock().iter().map(|r| r.path.clone()).collect()
    }
}

#[async_trait]
impl MdbListHttpEngine for TestEngine {
    async fn execute(&self, request: &MdbListHttpRequest) -> Result<MdbListHttpResponse, MdbListTransportError> {
        self.requests.lock().push(request.clone());
        let hook = self.hook.lock().clone();
        if let Some(hook) = hook {
            hook(request.clone()).await;
        }
        if *self.broken.lock() {
            return Err(MdbListTransportError);
        }
        self.responses.lock().pop_front().ok_or(MdbListTransportError)
    }
}

thread_local! {
    static REMOTE: RefCell<Option<Arc<dyn MdbListSyncRemote>>> = const { RefCell::new(None) };
}
/// The scripted sync remote when a test set one, else the real one over the fake engine.
pub(crate) fn sync_remote(real: MdbListHttpSyncRemote) -> Box<dyn MdbListSyncRemote> {
    match REMOTE.with(|r| r.borrow().clone()) {
        Some(scripted) => Box::new(Shared(scripted)),
        None => Box::new(real),
    }
}
pub(crate) fn set_sync_remote(remote: Option<Arc<dyn MdbListSyncRemote>>) {
    REMOTE.with(|r| *r.borrow_mut() = remote);
}
struct Shared(Arc<dyn MdbListSyncRemote>);
#[async_trait]
impl MdbListSyncRemote for Shared {
    async fn activities(&self) -> anyhow::Result<MdbListActivities> { self.0.activities().await }
    async fn watched(&self) -> anyhow::Result<Vec<MdbListWatchedRecord>> { self.0.watched().await }
    async fn journal(&self, since: &str) -> anyhow::Result<MdbListPage<MdbListJournalRecord>> { self.0.journal(since).await }
    async fn playback(&self) -> anyhow::Result<Vec<MdbListPlayback>> { self.0.playback().await }
    async fn dropped(&self) -> anyhow::Result<Vec<MdbListDroppedRecord>> { self.0.dropped().await }
    async fn ratings(&self) -> anyhow::Result<Vec<MdbListRatingRecord>> { self.0.ratings().await }
}

pub const RATINGS: &str = r#"[{"imdb_id":"tt1234567","ratings":[{"source":"imdb","value":8.1}]}]"#;
pub const METADATA: &str = r#"{"ratings":[{"source":"tomatoes","value":92}],"keywords":["certified-fresh"]}"#;
thread_local! {
    /// API-key ratings requests (url, posted body).
    static KEY_REQUESTS: RefCell<Vec<(String, Option<String>)>> = const { RefCell::new(Vec::new()) };
    static KEY_FAILS: RefCell<bool> = const { RefCell::new(false) };
}
pub type Responder = Arc<dyn Fn(Option<String>) -> BoxFuture<'static, anyhow::Result<String>> + Send + Sync>;
thread_local! {
    static RESPONDER: RefCell<Option<Responder>> = const { RefCell::new(None) };
}
pub(crate) async fn key_request(url: String, body: Option<String>) -> anyhow::Result<String> {
    anyhow::ensure!(!KEY_FAILS.with(|f| *f.borrow()), "Rejected key");
    let answer = if body.is_some() { RATINGS } else { METADATA };
    KEY_REQUESTS.with(|r| r.borrow_mut().push((url, body.clone())));
    let responder = RESPONDER.with(|r| r.borrow().clone());
    match responder {
        Some(responder) => responder(body).await,
        None => Ok(answer.to_string()),
    }
}
/// Scripts what API-key requests answer (the argument is the posted body, None for a GET).
pub(crate) fn respond_to_keys(responder: impl Fn(Option<String>) -> BoxFuture<'static, anyhow::Result<String>> + Send + Sync + 'static) {
    RESPONDER.with(|r| *r.borrow_mut() = Some(Arc::new(responder)));
}
pub(crate) fn key_requests() -> Vec<(String, Option<String>)> {
    KEY_REQUESTS.with(|r| r.borrow().clone())
}
pub(crate) fn fail_key_requests() {
    KEY_FAILS.with(|f| *f.borrow_mut() = true);
}

thread_local! {
    static ENGINE: RefCell<Option<Arc<TestEngine>>> = const { RefCell::new(None) };
    static CLIENT_ID: RefCell<Option<&'static str>> = const { RefCell::new(None) };
    static SLEEPS: RefCell<Option<Vec<u64>>> = const { RefCell::new(None) };
}

pub(crate) async fn execute(request: &MdbListHttpRequest) -> Result<MdbListHttpResponse, MdbListTransportError> {
    let engine = ENGINE.with(|e| e.borrow().clone()).ok_or(MdbListTransportError)?;
    engine.execute(request).await
}
pub(crate) fn client_id() -> Option<&'static str> {
    CLIENT_ID.with(|c| *c.borrow())
}
pub(crate) fn set_client_id(id: &'static str) {
    CLIENT_ID.with(|c| *c.borrow_mut() = Some(id));
}
/// True when a harness is active: the wait is recorded and the clock moved instead.
pub(crate) fn record_sleep(millis: u64) -> bool {
    SLEEPS.with(|s| match s.borrow_mut().as_mut() {
        Some(sleeps) => {
            sleeps.push(millis);
            test_clock::advance(millis as i64);
            true
        }
        None => false,
    })
}

/// One per test; tests run on a single-threaded runtime, so the thread-locals are its own.
pub struct Harness {
    pub app: Arc<App>,
    pub engine: Arc<TestEngine>,
}

impl Harness {
    pub fn new() -> Self {
        let engine = Arc::new(TestEngine::default());
        ENGINE.with(|e| *e.borrow_mut() = Some(engine.clone()));
        SLEEPS.with(|s| *s.borrow_mut() = Some(Vec::new()));
        set_client_id("public-client");
        test_clock::set(Some(NOW));
        let app = App::new(Core::for_tests(None));
        app.metadata.mdb_list_tracker.active_profile.set(1);
        Self { app, engine }
    }
    pub fn tracker(&self) -> &MdbListTracker {
        &self.app.metadata.mdb_list_tracker
    }
    pub fn store(&self) -> &MdbListAuthStore {
        &self.tracker().store
    }
    pub fn auth(&self) -> &MdbListAuthRepository {
        &self.tracker().auth
    }
    pub fn scope(&self) -> MdbListAuthScope {
        self.store().scope()
    }
    pub fn now(&self) -> i64 {
        now_millis()
    }
    pub fn advance(&self, millis: i64) {
        test_clock::advance(millis);
    }
    pub fn set_now(&self, now: i64) {
        test_clock::set(Some(now));
    }
    pub fn sleeps(&self) -> Vec<u64> {
        SLEEPS.with(|s| s.borrow().clone().unwrap_or_default())
    }
    pub fn reply(&self, status: u16, body: &str) {
        self.engine.reply(status, body, &[]);
    }
    pub fn ok(&self, body: &str) {
        self.reply(200, body);
    }
    pub fn connected(&self) {
        self.connected_with("access-one", "refresh-one", 120_000);
    }
    pub fn connected_with(&self, access: &str, refresh: &str, expires_in: i64) {
        let tokens = MdbListTokens {
            access_token: access.into(),
            refresh_token: refresh.into(),
            expires_at_epoch_ms: self.now() + expires_in,
        };
        assert!(self.store().authorize(tokens, self.scope()));
    }
    pub async fn pending(&self) -> MdbListDeviceSession {
        self.ok(DEVICE_RESPONSE);
        self.auth().start_device_authorization(self.scope()).await.unwrap()
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        ENGINE.with(|e| *e.borrow_mut() = None);
        SLEEPS.with(|s| *s.borrow_mut() = None);
        CLIENT_ID.with(|c| *c.borrow_mut() = None);
        test_clock::set(None);
        set_sync_remote(None);
        KEY_REQUESTS.with(|r| r.borrow_mut().clear());
        KEY_FAILS.with(|f| *f.borrow_mut() = false);
        RESPONDER.with(|r| *r.borrow_mut() = None);
    }
}

pub fn form_of(request: &MdbListHttpRequest) -> std::collections::BTreeMap<String, String> {
    request.form.clone().unwrap_or_default().into_iter().collect()
}
