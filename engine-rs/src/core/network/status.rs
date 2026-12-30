//! Kotlin `NetworkStatusRepository.kt` (`core.network_status`): is the internet and the Nuvio server reachable.

use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;

use super::supabase_endpoint;
use crate::core::state::StateFlow;
use crate::core::{HttpClient, SupabaseClient};

const REQUEST_TIMEOUT: Duration = Duration::from_millis(4_500);
const FOREGROUND_REFRESH_DELAY: Duration = Duration::from_millis(6_000);
const FOREGROUND_FAILURE_CONFIRM_DELAY: Duration = Duration::from_millis(2_000);
const PUBLIC_PROBE_PRIMARY: &str = "https://www.gstatic.com/generate_204";
const PUBLIC_PROBE_FALLBACK: &str = "https://cloudflare.com/cdn-cgi/trace";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum NetworkCondition {
    #[default]
    Unknown,
    Checking,
    Online,
    NoInternet,
    ServersUnreachable,
}

impl NetworkCondition {
    pub fn is_offline_like(self) -> bool {
        matches!(self, NetworkCondition::NoInternet | NetworkCondition::ServersUnreachable)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct NetworkStatusUiState {
    pub condition: NetworkCondition,
}

impl NetworkStatusUiState {
    pub fn is_offline_like(&self) -> bool {
        self.condition.is_offline_like()
    }
}

#[derive(Default)]
struct Flags {
    started: bool,
    probe_in_flight: bool,
    pending_after_current: bool,
    pending_confirm: bool,
    foreground_refresh: Option<tokio::task::JoinHandle<()>>,
}

struct Inner {
    http: HttpClient,
    supabase: SupabaseClient,
    /// Empty outside real mode: nothing public is contacted and the internet counts as reachable.
    public_probes: Mutex<Vec<String>>,
    flags: Mutex<Flags>,
}

#[derive(Clone)]
pub struct NetworkStatusRepository {
    pub ui_state: StateFlow<NetworkStatusUiState>,
    inner: Arc<Inner>,
}

impl NetworkStatusRepository {
    pub fn new(real: bool, http: HttpClient, supabase: SupabaseClient) -> Self {
        let probes = if real { vec![PUBLIC_PROBE_PRIMARY.to_string(), PUBLIC_PROBE_FALLBACK.to_string()] } else { Vec::new() };
        Self {
            ui_state: StateFlow::new(NetworkStatusUiState::default()),
            inner: Arc::new(Inner { http, supabase, public_probes: Mutex::new(probes), flags: Mutex::default() }),
        }
    }

    /// Tests point the internet check at a local fake server.
    pub fn set_public_probes(&self, urls: Vec<String>) {
        *self.inner.public_probes.lock() = urls;
    }

    pub fn ensure_started(&self) {
        {
            let mut flags = self.inner.flags.lock();
            if flags.started {
                return;
            }
            flags.started = true;
        }
        self.request_refresh(true, false);
    }

    pub fn request_foreground_refresh(&self) {
        self.ensure_started();
        let this = self.clone();
        let mut flags = self.inner.flags.lock();
        if let Some(job) = flags.foreground_refresh.take() {
            job.abort();
        }
        flags.foreground_refresh = Some(tokio::spawn(async move {
            tokio::time::sleep(FOREGROUND_REFRESH_DELAY).await;
            this.request_refresh(true, true);
        }));
    }

    pub fn request_refresh(&self, force: bool, confirm_failures: bool) {
        {
            let mut flags = self.inner.flags.lock();
            flags.started = true;
            if flags.probe_in_flight {
                if force {
                    flags.pending_after_current = true;
                    flags.pending_confirm |= confirm_failures;
                }
                return;
            }
            flags.probe_in_flight = true;
        }
        let this = self.clone();
        tokio::spawn(async move {
            let mut next_confirm = confirm_failures;
            loop {
                let confirm = {
                    let mut flags = this.inner.flags.lock();
                    let confirm = next_confirm || flags.pending_confirm;
                    next_confirm = false;
                    flags.pending_after_current = false;
                    flags.pending_confirm = false;
                    confirm
                };
                this.run_probe(confirm).await;
                let mut flags = this.inner.flags.lock();
                if !flags.pending_after_current {
                    flags.probe_in_flight = false;
                    break;
                }
            }
        });
    }

    async fn run_probe(&self, confirm_failures: bool) {
        if self.ui_state.value().condition == NetworkCondition::Unknown {
            self.ui_state.set(NetworkStatusUiState { condition: NetworkCondition::Checking });
        }
        let previous = self.ui_state.value().condition;
        let mut next = self.probe_condition().await;
        if confirm_failures && previous == NetworkCondition::Online && next.is_offline_like() {
            tokio::time::sleep(FOREGROUND_FAILURE_CONFIRM_DELAY).await;
            next = self.probe_condition().await;
        }
        self.ui_state.set(NetworkStatusUiState { condition: next });
    }

    /// Both checks run at once: the app's first screen waits for the answer.
    async fn probe_condition(&self) -> NetworkCondition {
        let server = async {
            // No configured server (throwaway mode) is not an outage.
            let Ok(endpoint) = self.inner.supabase.endpoint() else { return true };
            let fallback = self.inner.supabase.fallback_url().unwrap_or_default();
            for url in supabase_endpoint::rest_endpoint_urls(&endpoint.url, &fallback) {
                if self.probe_reachable(&url, Some(&endpoint.key)).await {
                    return true;
                }
            }
            false
        };
        let internet = async {
            let probes = self.inner.public_probes.lock().clone();
            for url in &probes {
                if self.probe_reachable(url, None).await {
                    return true;
                }
            }
            probes.is_empty()
        };
        tokio::pin!(server);
        tokio::pin!(internet);
        let mut server_result = None;
        let internet_ok = loop {
            tokio::select! {
                ok = &mut internet => break ok,
                ok = &mut server, if server_result.is_none() => server_result = Some(ok),
            }
        };
        if !internet_ok {
            return NetworkCondition::NoInternet;
        }
        let server_ok = match server_result {
            Some(ok) => ok,
            None => server.await,
        };
        if server_ok {
            NetworkCondition::Online
        } else {
            NetworkCondition::ServersUnreachable
        }
    }

    async fn probe_reachable(&self, url: &str, api_key: Option<&str>) -> bool {
        let mut request = self.inner.http.raw_following().get(url).timeout(REQUEST_TIMEOUT);
        if let Some(key) = api_key {
            request = request.header("apikey", key);
        }
        request.send().await.map(|r| (100..=599).contains(&r.status().as_u16())).unwrap_or(false)
    }
}
