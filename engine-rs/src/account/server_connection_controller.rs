//! Port of features/auth/ServerConnectionController.kt.

use std::sync::Arc;

use parking_lot::Mutex;
use tokio::task::JoinHandle;

use crate::app::App;
use crate::core::log::line;
use crate::core::network::server_configuration::ServerConfiguration;
use crate::core::network::server_discovery::{discover, ServerDiscoveryFailure};
use crate::core::{Core, StateFlow};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerSwitchFailure { SessionClear, Save, Restart }

/// The active server itself is `core.server_configuration.active`.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ServerConnectionState {
    pub discovering: bool,
    pub switching: bool,
    pub discovered: Option<ServerConfiguration>,
    pub failure: Option<ServerDiscoveryFailure>,
    pub status_code: Option<u16>,
    pub switch_failure: Option<ServerSwitchFailure>,
}

pub struct ServerConnectionController {
    core: Arc<Core>,
    pub state: StateFlow<ServerConnectionState>,
    discovery_job: Mutex<Option<JoinHandle<()>>>,
}

impl ServerConnectionController {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, state: StateFlow::new(ServerConnectionState::default()), discovery_job: Mutex::new(None) }
    }

    pub fn discover(&self, url: String) {
        let current = self.state.value();
        if current.discovering || current.switching {
            return;
        }
        let mut job = self.discovery_job.lock();
        if let Some(previous) = job.take() {
            previous.abort();
        }
        self.state.update(|s| ServerConnectionState { discovering: true, switching: s.switching, ..Default::default() });
        let app: Arc<App> = self.core.app();
        *job = Some(tokio::spawn(async move {
            let result = discover(&app.core.http, &url).await;
            app.account.server_connection_controller.state.update(|s| {
                let mut next = s.clone();
                next.discovering = false;
                match &result {
                    Ok(server) => next.discovered = Some(server.clone()),
                    Err(error) => {
                        next.failure = Some(error.failure);
                        next.status_code = error.status_code;
                    }
                }
                next
            });
        }));
    }

    pub fn connect_discovered(&self) {
        if let Some(server) = self.state.value().discovered {
            self.switch_server(Some(server));
        }
    }

    pub fn use_official(&self) {
        if self.core.server_configuration.active.value().is_custom {
            self.switch_server(None);
        }
    }

    pub fn reset_discovery(&self) {
        if self.state.value().switching {
            return;
        }
        if let Some(job) = self.discovery_job.lock().take() {
            job.abort();
        }
        self.state.set(ServerConnectionState::default());
    }

    /// `None` switches back to the official server.
    fn switch_server(&self, server: Option<ServerConfiguration>) {
        let mut started = false;
        self.state.update(|s| {
            let mut next = s.clone();
            started = !next.switching;
            if started {
                next.switching = true;
                next.failure = None;
                next.switch_failure = None;
            }
            next
        });
        if !started {
            return;
        }
        let app: Arc<App> = self.core.app();
        tokio::spawn(async move {
            let controller = &app.account.server_connection_controller;
            if app.account.auth_repository.prepare_for_server_switch().await.is_err() {
                controller.fail(ServerSwitchFailure::SessionClear);
                return;
            }
            let saved = match server {
                Some(server) => app.core.server_configuration.save_custom(server),
                None => app.core.server_configuration.use_official(),
            };
            if !saved {
                controller.fail(ServerSwitchFailure::Save);
                return;
            }
            if let Err(error) = app.core.apply_server_configuration() {
                line("ServerConnection", &format!("Server switch failed: {error}"));
                controller.fail(ServerSwitchFailure::Restart);
                return;
            }
            app.account.auth_repository.reinitialize();
            app.core.network_status.request_refresh(true, false);
            controller.state.set(ServerConnectionState::default());
        });
    }

    fn fail(&self, failure: ServerSwitchFailure) {
        self.state.update(|s| ServerConnectionState { switching: false, switch_failure: Some(failure), ..s.clone() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::network::server_configuration::official_configuration;
    use crate::core::supabase::FileSessionStore;

    /// Connects to a made-up server and waits for the switch to fail.
    async fn failed_switch(app: &Arc<App>) -> Option<ServerSwitchFailure> {
        let controller = &app.account.server_connection_controller;
        let server = ServerConfiguration {
            backend_url: "https://example.invalid".into(),
            publishable_key: "key".into(),
            is_custom: true,
            ..official_configuration()
        };
        controller.state.set(ServerConnectionState { discovered: Some(server), ..Default::default() });
        let mut states = controller.state.subscribe();
        controller.connect_discovered();
        let ended = states.wait_for(|s| !s.switching);
        let failure = tokio::time::timeout(std::time::Duration::from_secs(10), ended).await.expect("in time").expect("state").switch_failure;
        failure
    }

    #[tokio::test]
    async fn the_server_stays_when_the_sign_in_cannot_be_removed() {
        let app = crate::testing::test_app(None);
        let before = app.core.server_configuration.active.value();
        let stuck = app.core.storage.cache_dir().join("stuck_session");
        std::fs::create_dir_all(stuck.join("in-the-way")).unwrap();
        app.core.supabase.reset(None, Some(Box::new(FileSessionStore(stuck)))).expect("reset");
        assert_eq!(failed_switch(&app).await, Some(ServerSwitchFailure::SessionClear));
        assert_eq!(app.core.server_configuration.active.value(), before);
    }

    #[tokio::test]
    async fn the_server_stays_when_the_new_one_cannot_be_saved() {
        let app = crate::testing::test_app(None);
        let before = app.core.server_configuration.active.value();
        let file = app.core.storage.root_dir().join("server_configuration.properties");
        std::fs::create_dir_all(file.join("in-the-way")).unwrap();
        assert_eq!(failed_switch(&app).await, Some(ServerSwitchFailure::Save));
        assert_eq!(app.core.server_configuration.active.value(), before);
    }
}
