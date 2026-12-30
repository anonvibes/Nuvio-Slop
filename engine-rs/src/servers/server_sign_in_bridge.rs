//! Port of desktop-bridge ServerSignInBridge.kt: hosts the Plex and Silo sign-in state machines for the React shell.
//! The snapshot carries only what the user sees: link codes, names and steps. Account/server tokens, Plex PIN ids,
//! Silo device codes and sign-in page URLs stay in the engine; `openPage` opens the current page itself.

use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::sync::watch;
use url::Url;

use crate::app::App;
use crate::bridge::{BridgeError, Params};

use super::plex::{PlexReach, PLEX_PROVIDER_ID};
use super::plex_sign_in_flow::*;
use super::server_models::ServerFailure;
use super::silo::{SiloSignInProblem, SILO_PROVIDER_ID};
use super::silo_sign_in_flow::*;

const PLEX_LINK_PAGE: &str = "https://plex.tv/link";

#[derive(Default)]
struct Inner {
    plex: Option<Arc<PlexFlow>>,
    silo: Option<Arc<SiloFlow>>,
    profile_id: Option<i32>,
    connected_name: Option<String>,
    /// Which sign-in the flows belong to, so a finished older one can't end a newer one.
    session: u64,
}

pub struct ServerSignInBridge {
    inner: Arc<Mutex<Inner>>,
    /// Bumps whenever the visible sign-in state changes, so the servers snapshot is sent again.
    revision: Arc<watch::Sender<u64>>,
}

impl Default for ServerSignInBridge {
    fn default() -> Self {
        Self { inner: Default::default(), revision: Arc::new(watch::channel(0).0) }
    }
}

pub(crate) fn kids_active(app: &App) -> bool {
    app.account.profile_repository.state.value().active_profile.is_some_and(|p| p.kids_enabled)
}

fn no_sign_in() -> BridgeError {
    BridgeError::failed("No sign-in in progress")
}

impl ServerSignInBridge {
    pub fn handles(method: &str) -> bool {
        method.starts_with("servers.signIn.")
    }

    pub fn revision(&self) -> watch::Receiver<u64> {
        self.revision.subscribe()
    }

    fn bump(&self) {
        self.revision.send_modify(|v| *v += 1);
    }

    fn plex_flow(&self) -> Result<Arc<PlexFlow>, BridgeError> {
        self.inner.lock().plex.clone().ok_or_else(|| BridgeError::failed("No Plex sign-in"))
    }

    fn silo_flow(&self) -> Result<Arc<SiloFlow>, BridgeError> {
        self.inner.lock().silo.clone().ok_or_else(|| BridgeError::failed("No Silo sign-in"))
    }

    pub fn dispatch(&self, app: &Arc<App>, method: &str, params: &Params) -> Result<(), BridgeError> {
        if kids_active(app) {
            return Err(BridgeError::new("KIDS_BLOCKED", "Media servers are not available in kids mode."));
        }
        let text = |key: &str| params.opt_str(key).ok_or_else(|| BridgeError::failed(format!("{key} is required")));
        match method {
            "servers.signIn.start" => self.start(app, &text("provider")?)?,
            "servers.signIn.cancel" => self.cancel(),
            "servers.signIn.acknowledge" => self.acknowledge(),
            "servers.signIn.openPage" => self.open_page()?,
            "servers.signIn.plexMode" => {
                let mode = if text("mode")? == "LINK" { PlexMode::Link } else { PlexMode::Browser };
                self.plex_flow()?.new_code(mode);
            }
            "servers.signIn.plexServer" => {
                let flow = self.plex_flow()?;
                let id = text("id")?;
                if let Some(server) = flow.state().servers.into_iter().find(|s| s.machine_id == id) {
                    flow.pick_server(server);
                }
            }
            "servers.signIn.plexUser" => {
                let flow = self.plex_flow()?;
                let id = text("id")?;
                if let Some(user) = flow.state().users.into_iter().find(|u| u.id == id) {
                    flow.pick_user(user);
                }
            }
            "servers.signIn.back" => self.back(app)?,
            "servers.signIn.pin" => {
                let pin = text("pin")?;
                let (plex, silo) = {
                    let inner = self.inner.lock();
                    (inner.plex.clone(), inner.silo.clone())
                };
                match (plex, silo) {
                    (Some(flow), _) => flow.submit_pin(&pin),
                    (None, Some(flow)) => flow.submit_pin(&pin),
                    (None, None) => return Err(no_sign_in()),
                }
            }
            "servers.signIn.siloAddress" => {
                let flow = self.silo_flow()?;
                flow.find(text("address")?);
            }
            "servers.signIn.siloNewCode" => self.silo_flow()?.new_code(),
            "servers.signIn.siloUseCode" => self.silo_flow()?.use_code(),
            "servers.signIn.siloUsePassword" => self.silo_flow()?.use_password(),
            "servers.signIn.siloPassword" => {
                let flow = self.silo_flow()?;
                flow.sign_in_with_password(text("username")?, text("password")?);
            }
            "servers.signIn.siloProfile" => {
                let flow = self.silo_flow()?;
                let id = text("id")?;
                if let Some(profile) = flow.state().profiles.into_iter().find(|p| p.id == id) {
                    flow.pick_profile(profile);
                }
            }
            _ => return Err(BridgeError::failed("Unknown sign-in method")),
        }
        self.bump();
        Ok(())
    }

    fn back(&self, app: &Arc<App>) -> Result<(), BridgeError> {
        let (plex, silo) = {
            let inner = self.inner.lock();
            (inner.plex.clone(), inner.silo.clone())
        };
        if let Some(flow) = plex {
            if !flow.back() {
                self.cancel();
            }
        }
        let Some(flow) = silo else { return Ok(()) };
        let state = flow.state();
        match state.step {
            _ if state.busy => {}
            SiloStep::Address => self.cancel(),
            SiloStep::Pin if state.profiles.len() > 1 => flow.back_to_profiles(),
            SiloStep::Password if state.server.as_ref().is_some_and(|s| s.code_sign_in) => flow.use_code(),
            // Signed in but no profile saved yet: closing ends that sign-in on the server.
            SiloStep::Profiles | SiloStep::Pin => self.start(app, SILO_PROVIDER_ID)?,
            _ => flow.back_to_address(),
        }
        Ok(())
    }

    fn start(&self, app: &Arc<App>, provider_id: &str) -> Result<(), BridgeError> {
        self.cancel();
        if provider_id != PLEX_PROVIDER_ID && provider_id != SILO_PROVIDER_ID {
            return Err(BridgeError::failed("Provider has no guided sign-in"));
        }
        let session = {
            let mut inner = self.inner.lock();
            inner.session += 1;
            inner.profile_id = Some(app.account.profile_repository.active_profile_id());
            inner.connected_name = None;
            inner.session
        };
        let revision = self.revision.clone();
        let changed: Arc<dyn Fn() + Send + Sync> = Arc::new(move || revision.send_modify(|v| *v += 1));
        let inner = self.inner.clone();
        let revision = self.revision.clone();
        let connected: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |name| {
            {
                let mut inner = inner.lock();
                if inner.session != session {
                    return;
                }
                inner.plex = None;
                inner.silo = None;
                inner.profile_id = None;
                inner.connected_name = Some(name);
            }
            revision.send_modify(|v| *v += 1);
        });
        if provider_id == PLEX_PROVIDER_ID {
            let flow = PlexFlow::new(app.core.clone(), app.servers.plex_provider.clone(), changed, connected);
            self.inner.lock().plex = Some(flow.clone());
            flow.start();
        } else {
            let flow = SiloFlow::new(app.core.clone(), app.servers.silo_provider.clone(), changed, connected);
            self.inner.lock().silo = Some(flow.clone());
            flow.start();
        }
        Ok(())
    }

    /// The user left the sign-in: Plex stops polling, Silo withdraws a waiting code and ends an unsaved sign-in.
    pub fn cancel(&self) {
        let (plex, silo) = {
            let mut inner = self.inner.lock();
            inner.session += 1;
            inner.profile_id = None;
            inner.connected_name = None;
            (inner.plex.take(), inner.silo.take())
        };
        if let Some(flow) = plex {
            flow.close();
        }
        if let Some(flow) = silo {
            flow.close();
        }
        self.bump();
    }

    fn open_page(&self) -> Result<(), BridgeError> {
        let (plex, silo) = {
            let inner = self.inner.lock();
            (inner.plex.clone(), inner.silo.clone())
        };
        let url = match (plex, silo) {
            (Some(flow), _) => {
                let state = flow.state();
                state.auth_page.or_else(|| state.pin.map(|_| PLEX_LINK_PAGE.to_string()))
            }
            (None, Some(flow)) => flow.state().code.map(|c| c.link_with_code),
            (None, None) => None,
        }
        .ok_or_else(|| BridgeError::failed("No sign-in page"))?;
        let parsed = Url::parse(&url).map_err(|_| BridgeError::failed("Expected a web URL"))?;
        if !matches!(parsed.scheme(), "http" | "https")
            || parsed.host_str().map_or(true, str::is_empty)
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return Err(BridgeError::failed("Expected a web URL"));
        }
        // Opening the browser can block; keep it off the request.
        tokio::task::spawn_blocking(move || open_in_browser(parsed.as_str()));
        Ok(())
    }

    /// Sign-in state for the servers snapshot; tokens, device codes and page URLs are never included.
    pub fn snapshot(&self, app: &Arc<App>) -> Value {
        if kids_active(app) {
            return Value::Null;
        }
        let (plex, silo, started, connected) = {
            let inner = self.inner.lock();
            (inner.plex.clone(), inner.silo.clone(), inner.profile_id, inner.connected_name.clone())
        };
        if started.is_some_and(|id| id != app.account.profile_repository.active_profile_id()) {
            // A sign-in finishing after a profile switch would land in the wrong profile's servers.
            self.cancel();
            return Value::Null;
        }
        if let Some(flow) = plex {
            return plex_snapshot(&flow.state());
        }
        if let Some(flow) = silo {
            return silo_snapshot(&flow.state());
        }
        match connected {
            Some(name) => json!({ "step": "CONNECTED", "serverName": name }),
            None => Value::Null,
        }
    }

    /// Clears the "connected" result once React has shown it.
    pub fn acknowledge(&self) {
        self.inner.lock().connected_name = None;
    }
}

fn open_in_browser(url: &str) {
    // Tests must never open a real browser.
    if cfg!(test) {
        return;
    }
    #[cfg(windows)]
    let result = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).status();
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg(url).status();
    #[cfg(not(any(windows, target_os = "macos")))]
    let result = std::process::Command::new("xdg-open").arg(url).status();
    let _ = result;
}

fn plex_snapshot(state: &PlexState) -> Value {
    let step = match state.step {
        PlexStep::Code => "CODE",
        PlexStep::Servers => "SERVERS",
        PlexStep::Users => "USERS",
        PlexStep::Pin => "PIN",
        PlexStep::SigningIn => "SIGNING_IN",
        PlexStep::Failed => "FAILED",
    };
    let phase = match state.code_phase {
        PlexCodePhaseState::Starting => "STARTING",
        PlexCodePhaseState::Waiting => "WAITING",
        PlexCodePhaseState::Expired => "EXPIRED",
    };
    let link = state.mode == PlexMode::Link;
    let reach = |r: PlexReach| match r {
        PlexReach::Local => "LOCAL",
        PlexReach::Remote => "REMOTE",
        PlexReach::Relay => "RELAY",
        PlexReach::Offline => "OFFLINE",
    };
    json!({
        "provider": PLEX_PROVIDER_ID,
        "step": step,
        "mode": if link { "LINK" } else { "BROWSER" },
        "codePhase": phase,
        "code": state.pin.as_ref().filter(|_| link).map(|p| p.code.clone()),
        "linkHost": "plex.tv/link",
        "canOpenPage": state.auth_page.is_some() || (state.pin.is_some() && link),
        "accountName": state.account_name,
        "serversLoading": state.servers_loading,
        "servers": state.servers.iter().map(|s| json!({
            "id": s.machine_id,
            "name": s.name,
            "owned": s.owned,
            "reach": reach(s.reach),
            "selectable": s.reach != PlexReach::Offline,
        })).collect::<Vec<_>>(),
        "server": state.server.as_ref().map(|s| s.name.clone()),
        "users": state.users.iter().map(|u| json!({
            "id": u.id,
            "name": u.name,
            "hasPin": u.has_pin,
            "admin": u.admin,
            "restricted": u.restricted,
        })).collect::<Vec<_>>(),
        "pinFor": state.pin_for.as_ref().map(|u| u.name.clone()),
        "pinWrong": state.pin_wrong,
        "busy": state.busy,
        "error": state.error.map(failure_message),
    })
}

fn silo_snapshot(state: &SiloState) -> Value {
    let step = match state.step {
        SiloStep::Address => "ADDRESS",
        SiloStep::Finding => "FINDING",
        SiloStep::Code => "CODE",
        SiloStep::Password => "PASSWORD",
        SiloStep::SigningIn => "SIGNING_IN",
        SiloStep::Profiles => "PROFILES",
        SiloStep::Pin => "PIN",
        SiloStep::Failed => "FAILED",
    };
    let phase = match state.code_phase {
        SiloCodePhaseState::Starting => "STARTING",
        SiloCodePhaseState::Waiting => "WAITING",
        SiloCodePhaseState::Expired => "EXPIRED",
        SiloCodePhaseState::Denied => "DENIED",
        SiloCodePhaseState::Unavailable => "UNAVAILABLE",
    };
    let server = state.server.as_ref();
    json!({
        "provider": SILO_PROVIDER_ID,
        "step": step,
        "codePhase": phase,
        "code": state.code.as_ref().map(|c| c.user_code.clone()),
        "linkHost": state.code.as_ref().map(|c| display_link(&c.link)),
        "canOpenPage": state.code.is_some(),
        "serverName": server.map(|s| s.name.clone()),
        "passwordSignIn": server.is_some_and(|s| s.password_sign_in),
        "codeSignIn": server.is_some_and(|s| s.code_sign_in),
        "profiles": state.profiles.iter().map(|p| json!({
            "id": p.id,
            "name": p.name,
            "hasPin": p.has_pin,
            "kids": p.is_child,
        })).collect::<Vec<_>>(),
        "pinFor": state.pin_for.as_ref().map(|p| p.name.clone()),
        "pinWrong": state.pin_wrong,
        "busy": state.busy,
        "error": state.problem.map(problem_message).or_else(|| state.error.map(failure_message)),
    })
}

fn display_link(link: &str) -> String {
    let Ok(url) = Url::parse(link) else { return String::new() };
    let path = if url.path() == "/" { "" } else { url.path() };
    format!("{}{path}", url.host_str().unwrap_or(""))
}

fn failure_message(failure: ServerFailure) -> &'static str {
    match failure {
        ServerFailure::AuthRequired | ServerFailure::Forbidden => {
            "Sign-in was refused. Check the account and try again."
        }
        ServerFailure::Unreachable => "The server is unavailable.",
        ServerFailure::Unsupported => "This server isn't supported.",
        ServerFailure::NotFound => "The server could not be found.",
        ServerFailure::Incomplete => "Still checking this server. Try again in a moment.",
        ServerFailure::RemotePlaybackBlocked => {
            "Plex only allows playback from this server away from its home network with Plex Pass or a Remote Watch Pass."
        }
        ServerFailure::Failed => "The sign-in could not be completed. Try again.",
    }
}

fn problem_message(problem: SiloSignInProblem) -> &'static str {
    match problem {
        SiloSignInProblem::NotSilo => "No Silo server answered at this address.",
        SiloSignInProblem::TemporaryPassword => {
            "Change your temporary password in Silo's web app first, then sign in again."
        }
        SiloSignInProblem::PasswordSignInOff => "This server has password sign-in turned off. Use a code instead.",
        SiloSignInProblem::TooManyTries => "Too many attempts. Wait a moment and try again.",
    }
}
