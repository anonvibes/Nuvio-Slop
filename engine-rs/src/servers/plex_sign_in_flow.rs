//! Port of PlexSignInFlow.kt: approval on plex.tv (in the browser, or with a code on another device), then one of the
//! account's servers, then a Plex Home user when there are several.

use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::task::JoinHandle;

use crate::core::time::now_millis;
use crate::core::Core;

use super::plex::*;
use super::server_models::*;
use super::server_provider::ServerProvider;

const POLL_MS: u64 = 2_000;
const POLL_BACKOFF_MAX_MS: u64 = 15_000;
const CODE_RENEW_FOR_MS: i64 = 10 * 60_000;
const PENDING_KEY: &str = "plex.pending_sign_in";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum PlexStep {
    #[default]
    Code,
    Servers,
    Users,
    Pin,
    SigningIn,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum PlexMode {
    #[default]
    Browser,
    Link,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum PlexCodePhaseState {
    #[default]
    Starting,
    Waiting,
    Expired,
}

#[derive(Clone, Default)]
pub(crate) struct PlexState {
    pub step: PlexStep,
    pub mode: PlexMode,
    pub code_phase: PlexCodePhaseState,
    pub pin: Option<PlexPin>,
    pub auth_page: Option<String>,
    pub account_name: Option<String>,
    pub servers: Vec<PlexServer>,
    pub servers_loading: bool,
    pub server: Option<PlexServer>,
    pub users: Vec<PlexHomeUser>,
    pub pin_for: Option<PlexHomeUser>,
    pub pin_wrong: bool,
    pub busy: bool,
    pub error: Option<ServerFailure>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedPin {
    id: i64,
    code: String,
    expires_at_ms: i64,
}

pub(crate) struct PlexFlow {
    core: Arc<Core>,
    provider: Arc<PlexProvider>,
    state: Mutex<PlexState>,
    owner: Mutex<Option<PlexAccount>>,
    job: Mutex<Option<JoinHandle<()>>>,
    /// Bumped with every new job, so a job that was cancelled can no longer change what is shown.
    generation: AtomicU64,
    changed: Arc<dyn Fn() + Send + Sync>,
    connected: Arc<dyn Fn(String) + Send + Sync>,
}

impl PlexFlow {
    pub fn new(
        core: Arc<Core>,
        provider: Arc<PlexProvider>,
        changed: Arc<dyn Fn() + Send + Sync>,
        connected: Arc<dyn Fn(String) + Send + Sync>,
    ) -> Arc<Self> {
        Arc::new(Self {
            core,
            provider,
            state: Default::default(),
            owner: Default::default(),
            job: Default::default(),
            generation: AtomicU64::new(0),
            changed,
            connected,
        })
    }

    pub fn state(&self) -> PlexState {
        self.state.lock().clone()
    }

    fn update(&self, change: impl FnOnce(&mut PlexState)) {
        change(&mut self.state.lock());
        (self.changed)();
    }

    fn update_from(&self, generation: u64, change: impl FnOnce(&mut PlexState)) {
        {
            let mut state = self.state.lock();
            if self.generation.load(Ordering::SeqCst) != generation {
                return;
            }
            change(&mut state);
        }
        (self.changed)();
    }

    fn cancel_job(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Some(job) = self.job.lock().take() {
            job.abort();
        }
    }

    fn launch<Fut>(&self, block: impl FnOnce(u64) -> Fut)
    where
        Fut: Future<Output = ()> + Send + 'static,
    {
        let generation = self.generation.load(Ordering::SeqCst);
        *self.job.lock() = Some(tokio::spawn(block(generation)));
    }

    /// Picks up a browser sign-in that was still waiting when the app was closed, or starts a new one.
    pub fn start(self: &Arc<Self>) {
        let Some(saved) = self.load_pin().filter(|p| p.expires_at_ms > now_millis()) else {
            self.new_code(PlexMode::Browser);
            return;
        };
        self.cancel_job();
        *self.owner.lock() = None;
        let page = self.provider.account.auth_page(&saved);
        let pin = saved.clone();
        self.update(|s| {
            *s = PlexState {
                code_phase: PlexCodePhaseState::Waiting,
                pin: Some(pin),
                auth_page: Some(page),
                ..Default::default()
            }
        });
        let flow = self.clone();
        self.launch(|g| async move { flow.run_code(g, PlexMode::Browser, Some(saved)).await });
    }

    pub fn new_code(self: &Arc<Self>, mode: PlexMode) {
        self.cancel_job();
        *self.owner.lock() = None;
        self.clear_pin();
        self.update(|s| *s = PlexState { mode, ..Default::default() });
        let flow = self.clone();
        self.launch(|g| async move { flow.run_code(g, mode, None).await });
    }

    /// Plex codes last a few minutes, so new ones keep coming for a while when nobody approves one.
    async fn run_code(self: Arc<Self>, generation: u64, mode: PlexMode, first: Option<PlexPin>) {
        let started_at = now_millis();
        let mut next = first;
        while now_millis() - started_at < CODE_RENEW_FOR_MS {
            let pin = match next.take() {
                Some(pin) => pin,
                None => match self.provider.account.start_pin(mode == PlexMode::Browser).await {
                    Ok(pin) => pin,
                    Err(error) => return self.fail(generation, error.failure),
                },
            };
            if mode == PlexMode::Browser {
                self.save_pin(&pin);
            }
            let page = (mode == PlexMode::Browser).then(|| self.provider.account.auth_page(&pin));
            let shown = pin.clone();
            self.update_from(generation, |s| {
                s.pin = Some(shown);
                s.auth_page = page;
                s.code_phase = PlexCodePhaseState::Waiting;
                s.error = None;
            });
            if let Some(token) = self.await_link(&pin).await {
                self.clear_pin();
                if let Some(server) = self.linked(generation, token).await {
                    if self.generation.load(Ordering::SeqCst) == generation {
                        self.pick_server(server);
                    }
                }
                return;
            }
        }
        self.clear_pin();
        self.update_from(generation, |s| s.code_phase = PlexCodePhaseState::Expired);
    }

    /// A failed check is retried, more slowly, until the code runs out.
    async fn await_link(&self, pin: &PlexPin) -> Option<String> {
        let mut wait_ms = POLL_MS;
        while now_millis() < pin.expires_at_ms {
            tokio::time::sleep(Duration::from_millis(wait_ms)).await;
            match self.provider.account.check_pin(pin).await {
                Ok(status) => {
                    wait_ms = POLL_MS;
                    match status {
                        PlexPinStatus::Linked { account_token } => return Some(account_token),
                        PlexPinStatus::Expired => return None,
                        PlexPinStatus::Waiting => {}
                    }
                }
                Err(_) => wait_ms = (wait_ms * 2).min(POLL_BACKOFF_MAX_MS),
            }
        }
        None
    }

    /// Loads the account's servers and users; Some when there is one reachable server to pick straight away.
    async fn linked(&self, generation: u64, token: String) -> Option<PlexServer> {
        self.update_from(generation, |s| {
            s.step = PlexStep::Servers;
            s.servers_loading = true;
        });
        let account = &self.provider.account;
        let signed_in = match account.account(&token).await {
            Ok(signed_in) => signed_in,
            Err(error) => return self.fail_none(generation, error.failure),
        };
        *self.owner.lock() = Some(signed_in.clone());
        self.update_from(generation, |s| s.account_name = Some(signed_in.name.clone()));
        let users = account.home_users(&signed_in);
        let servers = async {
            let servers = account.servers(&token).await?;
            self.update_from(generation, |s| s.servers = servers.clone());
            Ok::<_, ServerException>(
                futures::future::join_all(servers.iter().map(|server| self.provider.reach(server))).await,
            )
        };
        let (users, reached) = match tokio::try_join!(users, servers) {
            Ok(loaded) => loaded,
            Err(error) => return self.fail_none(generation, error.failure),
        };
        let mut ordered = reached;
        ordered.sort_by_key(|s| (s.reach as u8, !s.owned, s.name.to_lowercase()));
        let only = (ordered.len() == 1).then(|| ordered[0].clone()).filter(|s| s.reach != PlexReach::Offline);
        self.update_from(generation, |s| {
            s.users = users;
            s.servers = ordered;
            s.servers_loading = false;
        });
        only
    }

    pub fn pick_server(self: &Arc<Self>, server: PlexServer) {
        if let Some((server, user)) = self.choose_server(server) {
            self.finish(server, user, None);
        }
    }

    /// Shows the next step for `server`; Some when nothing is left to ask and the sign-in can finish.
    fn choose_server(&self, server: PlexServer) -> Option<(PlexServer, Option<PlexHomeUser>)> {
        let state = self.state();
        if state.busy || server.reach == PlexReach::Offline {
            return None;
        }
        let chosen = server.clone();
        self.update(|s| {
            s.server = Some(chosen);
            s.error = None;
        });
        let only = (state.users.len() == 1).then(|| state.users[0].clone());
        match only {
            None if state.users.is_empty() => Some((server, None)),
            Some(user) if !user.has_pin => Some((server, Some(user))),
            Some(user) => {
                self.update(|s| {
                    s.step = PlexStep::Pin;
                    s.pin_for = Some(user);
                    s.pin_wrong = false;
                });
                None
            }
            None => {
                self.update(|s| s.step = PlexStep::Users);
                None
            }
        }
    }

    pub fn pick_user(self: &Arc<Self>, user: PlexHomeUser) {
        let state = self.state();
        let Some(server) = state.server else { return };
        if state.busy {
            return;
        }
        if user.has_pin {
            self.update(|s| {
                s.step = PlexStep::Pin;
                s.pin_for = Some(user);
                s.pin_wrong = false;
                s.error = None;
            });
        } else {
            self.finish(server, Some(user), None);
        }
    }

    pub fn submit_pin(self: &Arc<Self>, pin: &str) {
        let state = self.state();
        let (Some(server), Some(user)) = (state.server, state.pin_for) else { return };
        if state.busy || pin.trim().is_empty() {
            return;
        }
        self.finish(server, Some(user), Some(pin.trim().to_string()));
    }

    /// One step back; false when there is nothing to go back to and the sheet should close.
    pub fn back(&self) -> bool {
        let state = self.state();
        if state.busy {
            return true;
        }
        let previous = match state.step {
            PlexStep::Pin if state.users.len() > 1 => PlexStep::Users,
            PlexStep::Pin | PlexStep::Users => PlexStep::Servers,
            _ => return false,
        };
        self.update(|s| {
            s.step = previous;
            s.pin_for = None;
            s.pin_wrong = false;
            s.error = None;
        });
        true
    }

    fn finish(self: &Arc<Self>, server: PlexServer, user: Option<PlexHomeUser>, pin: Option<String>) {
        if self.owner.lock().is_none() {
            return;
        }
        self.update(|s| {
            s.busy = true;
            s.pin_wrong = false;
            s.error = None;
        });
        let flow = self.clone();
        self.launch(|g| async move { flow.sign_in(g, server, user, pin).await });
    }

    async fn sign_in(&self, generation: u64, server: PlexServer, user: Option<PlexHomeUser>, pin: Option<String>) {
        let Some(owner) = self.owner.lock().clone() else { return };
        let step = self.state().step;
        let result = async {
            let switched = match &user {
                None => owner.clone(),
                Some(user) => match self.provider.account.switch_user(&owner, user, pin.as_deref()).await? {
                    Some(account) => account,
                    None => return Ok(None),
                },
            };
            self.update_from(generation, |s| s.step = PlexStep::SigningIn);
            let server_for_user = self.provider.server_for(&switched, &owner, &server).await?;
            let provider = self.provider.clone();
            let shared: Arc<dyn ServerProvider> = self.provider.clone();
            let app = self.core.app();
            app.servers
                .server_repository
                .connect(shared, move || async move { provider.sign_in_checked(&server_for_user, &switched) })
                .await
                .map(Some)
        }
        .await;
        match result {
            Ok(Some(connection)) => {
                *self.owner.lock() = None;
                (self.connected)(connection.name);
            }
            Ok(None) => self.update_from(generation, |s| {
                s.busy = false;
                s.pin_wrong = true;
            }),
            Err(error) => {
                let failure = (!error.is_scope_changed()).then_some(error.failure);
                self.update_from(generation, |s| {
                    s.step = step;
                    s.busy = false;
                    s.error = failure;
                })
            }
        }
    }

    pub fn close(&self) {
        self.cancel_job();
        *self.owner.lock() = None;
    }

    fn fail(&self, generation: u64, failure: ServerFailure) {
        self.update_from(generation, |s| {
            s.step = PlexStep::Failed;
            s.busy = false;
            s.servers_loading = false;
            s.error = Some(failure);
        });
    }

    fn fail_none(&self, generation: u64, failure: ServerFailure) -> Option<PlexServer> {
        self.fail(generation, failure);
        None
    }

    fn load_pin(&self) -> Option<PlexPin> {
        let text = self.core.app().servers.server_storage.read(PENDING_KEY)?;
        let saved: SavedPin = serde_json::from_str(&text).ok()?;
        Some(PlexPin { id: saved.id, code: saved.code, expires_at_ms: saved.expires_at_ms, strong: true })
    }

    fn save_pin(&self, pin: &PlexPin) {
        let saved = SavedPin { id: pin.id, code: pin.code.clone(), expires_at_ms: pin.expires_at_ms };
        if let Ok(text) = serde_json::to_string(&saved) {
            self.core.app().servers.server_storage.try_write(PENDING_KEY, Some(&text));
        }
    }

    fn clear_pin(&self) {
        self.core.app().servers.server_storage.try_write(PENDING_KEY, None);
    }
}
