//! Port of SiloSignInFlow.kt: the server's address, a code approved in the browser (here or on another device) or the
//! password, then a Silo profile.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::task::JoinHandle;

use crate::core::time::now_millis;
use crate::core::Core;

use super::server_models::*;
use super::server_provider::ServerProvider;
use super::silo::*;

const POLL_MIN_MS: i64 = 250;
const POLL_BACKOFF_MAX_MS: i64 = 30_000;
const CODE_RENEW_FOR_MS: i64 = 30 * 60_000;
const PENDING_KEY: &str = "silo.pending_sign_in";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum SiloStep {
    #[default]
    Address,
    Finding,
    Code,
    Password,
    SigningIn,
    Profiles,
    Pin,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum SiloCodePhaseState {
    #[default]
    Starting,
    Waiting,
    Expired,
    Denied,
    Unavailable,
}

#[derive(Clone, Default)]
pub(crate) struct SiloState {
    pub step: SiloStep,
    pub server: Option<SiloServer>,
    pub code: Option<SiloCode>,
    pub code_phase: SiloCodePhaseState,
    pub busy: bool,
    pub error: Option<ServerFailure>,
    pub problem: Option<SiloSignInProblem>,
    pub profiles: Vec<SiloProfile>,
    pub pin_for: Option<SiloProfile>,
    pub pin_wrong: bool,
}

impl SiloState {
    fn set_error(&mut self, error: &ServerException) {
        self.error = Some(error.failure);
        self.problem = SiloProvider::sign_in_problem(error);
    }

    fn clear_error(&mut self) {
        self.error = None;
        self.problem = None;
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PendingCode {
    address: String,
    device_code: String,
    user_code: String,
    link: String,
    link_with_code: String,
    expires_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    server_expires_at: Option<String>,
    poll_every_ms: i64,
}

pub(crate) struct SiloFlow {
    core: Arc<Core>,
    provider: Arc<SiloProvider>,
    state: Mutex<SiloState>,
    tokens: Mutex<Option<SiloTokens>>,
    job: Mutex<Option<JoinHandle<()>>>,
    code_job: Mutex<Option<JoinHandle<()>>>,
    /// Bumped when the sign-in starts over, so cancelled jobs can no longer change what is shown.
    generation: AtomicU64,
    changed: Arc<dyn Fn() + Send + Sync>,
    connected: Arc<dyn Fn(String) + Send + Sync>,
}

impl SiloFlow {
    pub fn new(
        core: Arc<Core>,
        provider: Arc<SiloProvider>,
        changed: Arc<dyn Fn() + Send + Sync>,
        connected: Arc<dyn Fn(String) + Send + Sync>,
    ) -> Arc<Self> {
        Arc::new(Self {
            core,
            provider,
            state: Default::default(),
            tokens: Default::default(),
            job: Default::default(),
            code_job: Default::default(),
            generation: AtomicU64::new(0),
            changed,
            connected,
        })
    }

    pub fn state(&self) -> SiloState {
        self.state.lock().clone()
    }

    fn update(&self, change: impl FnOnce(&mut SiloState)) {
        change(&mut self.state.lock());
        (self.changed)();
    }

    fn set(&self, state: SiloState) {
        self.update(|s| *s = state);
    }

    fn current(&self, generation: u64) -> bool {
        self.generation.load(Ordering::SeqCst) == generation
    }

    fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    fn cancel_jobs(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        for slot in [&self.job, &self.code_job] {
            if let Some(job) = slot.lock().take() {
                job.abort();
            }
        }
    }

    /// Picks up a code that was still waiting for approval when the app was closed.
    pub fn start(self: &Arc<Self>) {
        let Some((address, code)) = self.load_code().filter(|(_, c)| c.expires_at_ms > now_millis()) else {
            self.clear_code();
            return;
        };
        self.set(SiloState { step: SiloStep::Finding, ..Default::default() });
        let flow = self.clone();
        let generation = self.generation();
        *self.job.lock() = Some(tokio::spawn(async move {
            let found = flow.provider.find_server(&address).await;
            if !flow.current(generation) {
                return;
            }
            let Ok(server) = found else {
                flow.clear_code();
                flow.set(SiloState::default());
                return;
            };
            flow.set(SiloState {
                step: SiloStep::Code,
                server: Some(server.clone()),
                code: Some(code.clone()),
                code_phase: SiloCodePhaseState::Waiting,
                ..Default::default()
            });
            let polling = flow.clone();
            *flow.code_job.lock() =
                Some(tokio::spawn(async move { polling.run_code(generation, server, Some(code)).await }));
        }));
    }

    pub fn find(self: &Arc<Self>, address: String) {
        if address.trim().is_empty() || self.state().step == SiloStep::Finding {
            return;
        }
        self.set(SiloState { step: SiloStep::Finding, ..Default::default() });
        let flow = self.clone();
        let generation = self.generation();
        *self.job.lock() = Some(tokio::spawn(async move {
            let found = flow.provider.find_server(&address).await;
            if !flow.current(generation) {
                return;
            }
            let server = match found {
                Ok(server) => server,
                Err(error) => {
                    let mut state = SiloState::default();
                    state.set_error(&error);
                    flow.set(state);
                    return;
                }
            };
            flow.set(SiloState { step: SiloStep::Code, server: Some(server.clone()), ..Default::default() });
            if server.code_sign_in {
                flow.start_code(server);
            } else if server.password_sign_in {
                flow.use_password();
            } else {
                flow.update(|s| s.code_phase = SiloCodePhaseState::Unavailable);
            }
        }));
    }

    pub fn back_to_address(&self) {
        if self.state().busy {
            return;
        }
        // Or a check still running could sign in to, or bring back, the server just left.
        self.cancel_jobs();
        self.withdraw_code();
        self.set(SiloState::default());
    }

    pub fn new_code(self: &Arc<Self>) {
        let Some(server) = self.state().server else { return };
        self.update(|s| {
            s.step = SiloStep::Code;
            s.clear_error();
        });
        self.start_code(server);
    }

    pub fn use_code(self: &Arc<Self>) {
        let state = self.state();
        if !state.server.as_ref().is_some_and(|s| s.code_sign_in) || state.busy {
            return;
        }
        if state.code.is_none() || state.code_phase != SiloCodePhaseState::Waiting {
            self.new_code();
        } else {
            self.update(|s| {
                s.step = SiloStep::Code;
                s.clear_error();
            });
        }
    }

    pub fn use_password(&self) {
        if !self.state().server.is_some_and(|s| s.password_sign_in) {
            return;
        }
        self.update(|s| {
            s.step = SiloStep::Password;
            s.busy = false;
            s.clear_error();
        });
    }

    fn start_code(self: &Arc<Self>, server: SiloServer) {
        let state = self.state();
        let previous_code = state.code.filter(|_| state.code_phase == SiloCodePhaseState::Waiting);
        let previous = self.code_job.lock().take();
        if let Some(previous) = &previous {
            previous.abort();
        }
        self.update(|s| {
            s.code = None;
            s.code_phase = SiloCodePhaseState::Starting;
        });
        let flow = self.clone();
        let generation = self.generation();
        *self.code_job.lock() = Some(tokio::spawn(async move {
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            if let Some(code) = previous_code {
                flow.provider.cancel_code(&server, &code).await;
            }
            flow.run_code(generation, server, None).await;
        }));
    }

    /// Codes that run out unseen are replaced for a while; one someone opened is not.
    async fn run_code(&self, generation: u64, server: SiloServer, first: Option<SiloCode>) {
        let started_at = now_millis();
        let mut next = first;
        loop {
            let code = match next.take() {
                Some(code) => code,
                None => match self.provider.start_code(&server).await {
                    Ok(code) => code,
                    Err(error) => {
                        let phase = if error.failure == ServerFailure::NotFound {
                            SiloCodePhaseState::Unavailable
                        } else {
                            SiloCodePhaseState::Expired
                        };
                        if self.current(generation) {
                            self.update(|s| {
                                s.code_phase = phase;
                                s.set_error(&error);
                            });
                        }
                        return;
                    }
                },
            };
            if !self.current(generation) {
                return;
            }
            self.save_code(&server.address, &code);
            let shown = code.clone();
            self.update(|s| {
                s.code = Some(shown);
                s.code_phase = SiloCodePhaseState::Waiting;
                s.clear_error();
            });
            let mut opened = false;
            let Some(end) = self.await_code(generation, &server, &code, &mut opened).await else { return };
            self.clear_code();
            let phase = match end {
                SiloCodeEnd::Expired => {
                    if !opened && now_millis() - started_at < CODE_RENEW_FOR_MS {
                        self.provider.cancel_code(&server, &code).await;
                        continue;
                    }
                    SiloCodePhaseState::Expired
                }
                SiloCodeEnd::Denied | SiloCodeEnd::Canceled => SiloCodePhaseState::Denied,
                SiloCodeEnd::Used => SiloCodePhaseState::Expired,
            };
            self.update(|s| s.code_phase = phase);
            return;
        }
    }

    /// None once approved (and handed on), otherwise why the code ended. A failed check is retried, more slowly,
    /// until the code runs out.
    async fn await_code(
        &self,
        generation: u64,
        server: &SiloServer,
        code: &SiloCode,
        opened: &mut bool,
    ) -> Option<SiloCodeEnd> {
        let mut wait_ms = 0_i64;
        let mut backoff_ms = code.poll_every_ms;
        let mut deadline = code.expires_at_ms;
        loop {
            if wait_ms > 0 {
                let pause = wait_ms.min((deadline - now_millis()).max(POLL_MIN_MS));
                tokio::time::sleep(Duration::from_millis(pause as u64)).await;
            }
            if now_millis() >= deadline {
                return Some(SiloCodeEnd::Expired);
            }
            let status = match self.provider.poll_code(server, code).await {
                Ok(status) => status,
                Err(_) => {
                    wait_ms = backoff_ms;
                    backoff_ms = (backoff_ms * 2).min(POLL_BACKOFF_MAX_MS);
                    continue;
                }
            };
            backoff_ms = code.poll_every_ms;
            match status {
                SiloCodeStatus::Waiting { opened: seen, expires_at_ms, poll_after_ms } => {
                    deadline = deadline.max(expires_at_ms);
                    *opened |= seen;
                    wait_ms = poll_after_ms;
                }
                SiloCodeStatus::Approved { tokens } => {
                    self.clear_code();
                    if self.current(generation) {
                        self.signed_in(generation, server.clone(), tokens).await;
                    }
                    return None;
                }
                SiloCodeStatus::Ended { reason } => return Some(reason),
            }
        }
    }

    pub fn sign_in_with_password(self: &Arc<Self>, username: String, password: String) {
        let state = self.state();
        let Some(server) = state.server else { return };
        if state.busy || username.trim().is_empty() || password.is_empty() {
            return;
        }
        self.update(|s| {
            s.busy = true;
            s.clear_error();
        });
        let flow = self.clone();
        let generation = self.generation();
        *self.job.lock() = Some(tokio::spawn(async move {
            let result = flow.provider.password_sign_in(&server, &username, &password).await;
            if !flow.current(generation) {
                return;
            }
            match result {
                Ok(tokens) => {
                    // A code still being polled is no longer wanted.
                    let polling = flow.code_job.lock().take();
                    if let Some(polling) = polling {
                        polling.abort();
                        flow.withdraw_code();
                    }
                    flow.signed_in(generation, server, tokens).await;
                }
                Err(error) => flow.update(|s| {
                    s.busy = false;
                    s.set_error(&error);
                }),
            }
        }));
    }

    async fn signed_in(&self, generation: u64, server: SiloServer, signed_in: SiloTokens) {
        *self.tokens.lock() = Some(signed_in.clone());
        self.update(|s| {
            s.step = SiloStep::SigningIn;
            s.busy = true;
            s.clear_error();
        });
        let profiles = match async {
            self.provider.check_usable(&server, &signed_in).await?;
            self.provider.profiles(&server, &signed_in).await
        }
        .await
        {
            Ok(profiles) => profiles,
            Err(error) => {
                if self.current(generation) {
                    self.abandon();
                    self.fail(&error);
                }
                return;
            }
        };
        if !self.current(generation) {
            return;
        }
        let only = (profiles.len() == 1).then(|| profiles[0].clone());
        if profiles.is_empty() {
            self.abandon();
            self.fail(&ServerException::new(ServerFailure::Failed, None));
            return;
        }
        match only {
            Some(only) if !only.has_pin => self.finish(generation, only, None).await,
            Some(only) => self.update(|s| {
                s.step = SiloStep::Pin;
                s.busy = false;
                s.profiles = profiles;
                s.pin_for = Some(only);
                s.pin_wrong = false;
            }),
            None => self.update(|s| {
                s.step = SiloStep::Profiles;
                s.busy = false;
                s.profiles = profiles;
            }),
        }
    }

    pub fn pick_profile(self: &Arc<Self>, profile: SiloProfile) {
        if self.state().busy {
            return;
        }
        if profile.has_pin {
            self.update(|s| {
                s.step = SiloStep::Pin;
                s.pin_for = Some(profile);
                s.pin_wrong = false;
                s.error = None;
            });
        } else {
            let flow = self.clone();
            let generation = self.generation();
            *self.job.lock() = Some(tokio::spawn(async move { flow.finish(generation, profile, None).await }));
        }
    }

    pub fn back_to_profiles(&self) {
        let state = self.state();
        if state.busy || state.profiles.len() < 2 {
            return;
        }
        self.update(|s| {
            s.step = SiloStep::Profiles;
            s.pin_for = None;
            s.pin_wrong = false;
            s.error = None;
        });
    }

    pub fn submit_pin(self: &Arc<Self>, pin: &str) {
        let state = self.state();
        let (Some(server), Some(profile)) = (state.server, state.pin_for) else { return };
        let Some(signed_in) = self.tokens.lock().clone() else { return };
        if state.busy || pin.trim().is_empty() {
            return;
        }
        self.update(|s| {
            s.busy = true;
            s.pin_wrong = false;
            s.error = None;
        });
        let flow = self.clone();
        let generation = self.generation();
        let pin = pin.trim().to_string();
        *self.job.lock() = Some(tokio::spawn(async move {
            let result = flow.provider.verify_pin(&server, &signed_in, &profile, &pin).await;
            if !flow.current(generation) {
                return;
            }
            match result {
                Err(error) => flow.update(|s| {
                    s.busy = false;
                    s.set_error(&error);
                }),
                Ok(None) => flow.update(|s| {
                    s.busy = false;
                    s.pin_wrong = true;
                }),
                Ok(Some(token)) => flow.finish(generation, profile, Some(token)).await,
            }
        }));
    }

    async fn finish(&self, generation: u64, profile: SiloProfile, profile_token: Option<String>) {
        let state = self.state();
        let Some(server) = state.server else { return };
        let Some(signed_in) = self.tokens.lock().clone() else { return };
        self.update(|s| {
            s.step = SiloStep::SigningIn;
            s.busy = true;
            s.error = None;
        });
        let sign_in = self.provider.sign_in_with(
            &server,
            &signed_in,
            &profile,
            profile_token.as_deref(),
            state.profiles.len(),
        );
        let shared: Arc<dyn ServerProvider> = self.provider.clone();
        let app = self.core.app();
        let result = app.servers.server_repository.connect(shared, move || async move { Ok(sign_in) }).await;
        match result {
            Ok(connection) => {
                *self.tokens.lock() = None;
                (self.connected)(connection.name);
            }
            Err(error) => {
                if self.current(generation) && !error.is_scope_changed() {
                    self.abandon();
                    self.fail(&error);
                }
            }
        }
    }

    /// The user left: an unused code is withdrawn and a sign-in that wasn't saved is ended on the server.
    pub fn close(&self) {
        self.withdraw_code();
        self.cancel_jobs();
        self.abandon();
    }

    fn withdraw_code(&self) {
        let state = self.state();
        let (Some(server), Some(code)) = (state.server, state.code) else { return };
        if state.code_phase != SiloCodePhaseState::Waiting {
            return;
        }
        self.clear_code();
        self.update(|s| s.code = None);
        let provider = self.provider.clone();
        tokio::spawn(async move { provider.cancel_code(&server, &code).await });
    }

    fn abandon(&self) {
        let Some(server) = self.state().server else { return };
        let Some(signed_in) = self.tokens.lock().take() else { return };
        let provider = self.provider.clone();
        tokio::spawn(async move { provider.abandon(&server, &signed_in).await });
    }

    fn fail(&self, error: &ServerException) {
        self.update(|s| {
            s.step = SiloStep::Failed;
            s.busy = false;
            s.set_error(error);
        });
    }

    fn load_code(&self) -> Option<(String, SiloCode)> {
        let text = self.core.app().servers.server_storage.read(PENDING_KEY)?;
        let saved: PendingCode = serde_json::from_str(&text).ok()?;
        let code = SiloCode {
            device_code: saved.device_code,
            user_code: saved.user_code,
            link: saved.link,
            link_with_code: saved.link_with_code,
            expires_at_ms: saved.expires_at_ms,
            server_expires_at: saved.server_expires_at,
            poll_every_ms: saved.poll_every_ms,
        };
        Some((saved.address, code))
    }

    fn save_code(&self, address: &str, code: &SiloCode) {
        let saved = PendingCode {
            address: address.to_string(),
            device_code: code.device_code.clone(),
            user_code: code.user_code.clone(),
            link: code.link.clone(),
            link_with_code: code.link_with_code.clone(),
            expires_at_ms: code.expires_at_ms,
            server_expires_at: code.server_expires_at.clone(),
            poll_every_ms: code.poll_every_ms,
        };
        if let Ok(text) = serde_json::to_string(&saved) {
            self.core.app().servers.server_storage.try_write(PENDING_KEY, Some(&text));
        }
    }

    fn clear_code(&self) {
        self.core.app().servers.server_storage.try_write(PENDING_KEY, None);
    }
}
