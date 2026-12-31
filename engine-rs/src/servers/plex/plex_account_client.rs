//! Port of PlexAccountClient.kt. Base URLs are fields so tests can point them at a FakeServer.

use std::collections::HashSet;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use reqwest::Method;
use serde::de::DeserializeOwned;

use crate::core::time::now_millis;
use crate::core::{log, Core};
use crate::servers::http_util::{encode_parameter, parse, path_segment, web_url};
use crate::servers::server_models::{ServerException, ServerFailure};
use crate::servers::server_provider::ServerResult;

use super::plex_client::{PlexClient, PlexRequest, PRODUCT};
use super::plex_models::*;

pub const PLEX_TV_URL: &str = "https://plex.tv";
pub const PLEX_CLIENTS_URL: &str = "https://clients.plex.tv";
pub const PLEX_APP_URL: &str = "https://app.plex.tv";

const PINS_PATH: &str = "/api/v2/pins";
const USER_PATH: &str = "/api/v2/user";
const RESOURCES_PATH: &str = "/api/v2/resources";
const HOME_USERS_PATH: &str = "/api/v2/home/users";
/// Short in tests, which have no paused clock.
const REACH_TIMEOUT_MS: u64 = if cfg!(test) { 500 } else { 8_000 };
const MAX_PROBES: usize = 5;
const MIN_PIN_SECONDS: i64 = 60;
const NO_HOME: [u16; 2] = [400, 404];
const WRONG_PIN: [u16; 2] = [403, 422];

pub struct PlexAccountClient {
    client: PlexClient,
    pub base_url: String,
    pub clients_url: String,
    pub auth_url: String,
    probes: tokio::sync::Semaphore,
    /// Tests set the time here; None is the real clock.
    #[cfg(test)]
    pub(crate) test_now: parking_lot::Mutex<Option<i64>>,
}

fn failed() -> ServerException {
    ServerException::new(ServerFailure::Failed, None)
}

pub(crate) fn is_web_address(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://"))
        && web_url(value).is_some_and(|u| u.host_str().is_some_and(|h| !h.is_empty()))
}

/// A connection as plex.tv lists it, plus the plain IP address for a home one (many routers refuse to resolve the
/// *.plex.direct names of home addresses).
fn addresses(connection: &ConnectionWire) -> Vec<PlexAddress> {
    let mut result = Vec::new();
    let listed = connection.uri.trim_end_matches('/');
    if is_web_address(listed) {
        result.push(PlexAddress { uri: listed.to_string(), local: connection.local, relay: connection.relay });
    }
    if connection.local && !connection.relay && !connection.address.trim().is_empty() && connection.port > 0 {
        let host = if connection.ipv6 || connection.address.contains(':') {
            format!("[{}]", connection.address)
        } else {
            connection.address.clone()
        };
        let plain = format!("http://{host}:{}", connection.port);
        if is_web_address(&plain) {
            result.push(PlexAddress { uri: plain, local: true, relay: false });
        }
    }
    result
}

impl PlexAccountClient {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            client: PlexClient::new(core),
            base_url: PLEX_TV_URL.to_string(),
            clients_url: PLEX_CLIENTS_URL.to_string(),
            auth_url: PLEX_APP_URL.to_string(),
            probes: tokio::sync::Semaphore::new(MAX_PROBES),
            #[cfg(test)]
            test_now: Default::default(),
        }
    }

    fn now(&self) -> i64 {
        #[cfg(test)]
        if let Some(now) = *self.test_now.lock() {
            return now;
        }
        now_millis()
    }

    pub async fn start_pin(&self, strong: bool) -> ServerResult<PlexPin> {
        let started_at = self.now();
        let query = [("strong", Some(strong.to_string()))];
        let reply: PinWire = self.send(Method::POST, &self.base_url, PINS_PATH, None, &query).await?;
        if reply.id <= 0 || reply.code.trim().is_empty() {
            return Err(failed());
        }
        let expires_at_ms = started_at + reply.expires_in.max(MIN_PIN_SECONDS) * 1_000;
        Ok(PlexPin { id: reply.id, code: reply.code, expires_at_ms, strong })
    }

    /// Plex's own sign-in page with `pin` filled in; approving there links the pin to the account.
    pub fn auth_page(&self, pin: &PlexPin) -> String {
        let query = [
            ("clientID", self.client.client_id()),
            ("code", pin.code.clone()),
            ("context[device][product]", PRODUCT.to_string()),
        ]
        .iter()
        .map(|(name, value)| format!("{}={}", encode_parameter(name), encode_parameter(value)))
        .collect::<Vec<_>>()
        .join("&");
        format!("{}/auth#?{query}", self.auth_url)
    }

    /// plex.tv can answer a fresh code with 404 for a moment; that counts as waiting until the code runs out.
    pub async fn check_pin(&self, pin: &PlexPin) -> ServerResult<PlexPinStatus> {
        let expired_or_waiting = || {
            if self.now() >= pin.expires_at_ms {
                PlexPinStatus::Expired
            } else {
                PlexPinStatus::Waiting
            }
        };
        let path = format!("{PINS_PATH}/{}", pin.id);
        let reply: PinWire = match self.send(Method::GET, &self.base_url, &path, None, &[]).await {
            Ok(reply) => reply,
            Err(error) if error.failure == ServerFailure::NotFound => return Ok(expired_or_waiting()),
            Err(error) => return Err(error),
        };
        Ok(match reply.auth_token.filter(|t| !t.trim().is_empty()) {
            Some(account_token) => {
                log::add_secret(&account_token);
                PlexPinStatus::Linked { account_token }
            }
            None => expired_or_waiting(),
        })
    }

    pub async fn account(&self, token: &str) -> ServerResult<PlexAccount> {
        let reply: AccountWire = self.send(Method::GET, &self.base_url, USER_PATH, Some(token), &[]).await?;
        if reply.id <= 0 {
            return Err(failed());
        }
        let name = if reply.title.trim().is_empty() { reply.username } else { reply.title };
        Ok(PlexAccount { token: token.to_string(), id: reply.id.to_string(), uuid: reply.uuid, name })
    }

    /// The Plex Media Servers `token` can use, each with the token it takes.
    pub async fn servers(&self, token: &str) -> ServerResult<Vec<PlexServer>> {
        let query = [
            ("includeHttps", Some("1".to_string())),
            ("includeRelay", Some("1".to_string())),
            ("includeIPv6", Some("1".to_string())),
        ];
        let resources: Vec<ResourceWire> =
            self.send(Method::GET, &self.clients_url, RESOURCES_PATH, Some(token), &query).await?;
        Ok(resources
            .into_iter()
            .filter(|r| r.provides.split(',').any(|p| p.trim() == "server") && !r.client_identifier.trim().is_empty())
            .filter_map(|resource| {
                let server_token = resource
                    .access_token
                    .clone()
                    .filter(|t| !t.trim().is_empty())
                    .or_else(|| resource.owned.then(|| token.to_string()))?;
                log::add_secret(&server_token);
                let mut seen = HashSet::new();
                Some(PlexServer {
                    name: if resource.name.trim().is_empty() {
                        resource.client_identifier.chars().take(8).collect()
                    } else {
                        resource.name.clone()
                    },
                    machine_id: resource.client_identifier.clone(),
                    owned: resource.owned,
                    access_token: server_token,
                    addresses: resource
                        .connections
                        .iter()
                        .flat_map(addresses)
                        .filter(|a| seen.insert(a.uri.clone()))
                        .collect(),
                    reach: PlexReach::Offline,
                    address: None,
                })
            })
            .collect())
    }

    /// The account's Plex Home users; just the account itself when it has no Plex Home.
    pub async fn home_users(&self, account: &PlexAccount) -> ServerResult<Vec<PlexHomeUser>> {
        let reply: Option<HomeUsersWire> = self
            .send_or_none(Method::GET, &self.clients_url, HOME_USERS_PATH, Some(&account.token), &[], &NO_HOME)
            .await?;
        let home: Vec<PlexHomeUser> = reply
            .map(|r| r.users)
            .unwrap_or_default()
            .into_iter()
            .filter(|u| !u.uuid.trim().is_empty())
            .map(|user| PlexHomeUser {
                id: user.id.to_string(),
                uuid: user.uuid,
                name: if user.title.trim().is_empty() { user.username.unwrap_or_default() } else { user.title },
                has_pin: user.protected,
                admin: user.admin,
                restricted: user.restricted,
            })
            .collect();
        Ok(if home.is_empty() {
            vec![PlexHomeUser {
                id: account.id.clone(),
                uuid: account.uuid.clone(),
                name: account.name.clone(),
                has_pin: false,
                admin: true,
                restricted: false,
            }]
        } else {
            home
        })
    }

    /// `user`'s own account, or None when the PIN is wrong.
    pub async fn switch_user(
        &self,
        account: &PlexAccount,
        user: &PlexHomeUser,
        pin: Option<&str>,
    ) -> ServerResult<Option<PlexAccount>> {
        if user.uuid == account.uuid && !user.has_pin {
            return Ok(Some(account.clone()));
        }
        let path = format!("{HOME_USERS_PATH}/{}/switch", path_segment(&user.uuid));
        let query = [("pin", pin.map(str::trim).filter(|p| !p.is_empty()).map(str::to_string))];
        let reply: Option<AccountWire> = self
            .send_or_none(Method::POST, &self.clients_url, &path, Some(&account.token), &query, &WRONG_PIN)
            .await?;
        let Some(reply) = reply else { return Ok(None) };
        let token = reply.auth_token.filter(|t| !t.trim().is_empty()).ok_or_else(failed)?;
        log::add_secret(&token);
        Ok(Some(PlexAccount { token, id: user.id.clone(), uuid: user.uuid.clone(), name: user.name.clone() }))
    }

    /// Tries every address of `server` at once and keeps the best one that answers as that server: the internet
    /// address first, then the home network, then Plex Relay. Unencrypted addresses are only used at home.
    pub async fn reach<F, Fut>(&self, server: &PlexServer, machine_id: F) -> PlexServer
    where
        F: Fn(String) -> Fut + Send + Sync,
        Fut: Future<Output = Option<String>> + Send,
    {
        let secure = |a: &PlexAddress| a.uri.to_ascii_lowercase().starts_with("https://");
        let machine_id = &machine_id;
        let probes = server.addresses.iter().filter(|a| secure(a) || a.local).map(|address| async move {
            let _permit = self.probes.acquire().await.ok()?;
            let answer = tokio::time::timeout(Duration::from_millis(REACH_TIMEOUT_MS), machine_id(address.uri.clone()))
                .await
                .ok()
                .flatten();
            (answer.as_deref() == Some(server.machine_id.as_str())).then(|| address.clone())
        });
        let rank = |a: &PlexAddress| if a.relay { 2 } else if a.local { 1 } else { 0 };
        let best = futures::future::join_all(probes)
            .await
            .into_iter()
            .flatten()
            .min_by_key(|a| (rank(a), !secure(a)));
        let Some(best) = best else { return server.reached(PlexReach::Offline, None) };
        let reach = if best.relay {
            PlexReach::Relay
        } else if best.local {
            PlexReach::Local
        } else {
            PlexReach::Remote
        };
        server.reached(reach, Some(best.uri))
    }

    async fn send<T: DeserializeOwned>(
        &self,
        method: Method,
        base: &str,
        path: &str,
        token: Option<&str>,
        query: &[(&str, Option<String>)],
    ) -> ServerResult<T> {
        self.send_or_none(method, base, path, token, query, &[]).await?.ok_or_else(failed)
    }

    /// None when plex.tv answered with one of the `accepted` error statuses.
    async fn send_or_none<T: DeserializeOwned>(
        &self,
        method: Method,
        base: &str,
        path: &str,
        token: Option<&str>,
        query: &[(&str, Option<String>)],
        accepted: &[u16],
    ) -> ServerResult<Option<T>> {
        let request = PlexRequest { token, query, accepted, ..Default::default() };
        let response = self.client.execute(method, base, path, request).await?;
        if accepted.contains(&response.status) {
            return Ok(None);
        }
        Ok(Some(parse(&response.body)?))
    }
}

#[cfg(test)]
#[path = "plex_account_client_tests.rs"]
mod tests;
