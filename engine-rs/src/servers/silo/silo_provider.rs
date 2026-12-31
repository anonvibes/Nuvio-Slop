//! Port of SiloProvider.kt. Silo through its own API (`/api/v2`). Sign-in is a code approved in a browser or the
//! account's password, followed by a Silo profile; the saved token holds the token pair and the profile.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use parking_lot::Mutex;
use rand::Rng;
use reqwest::Method;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use url::Url;

use crate::core::time::{iso_to_millis, now_millis};
use crate::core::{log, Core};
use crate::servers::http_util::{parse, path_segment};
use crate::servers::mediabrowser::normalize_server_address;
use crate::servers::server_models::*;
use crate::servers::server_provider::*;
use crate::streams::StreamSubtitle;

use super::silo_artwork::{SiloArtworkKind, SiloArtworkLinks, SiloArtworkRefresher};
use super::silo_client::{silo_problem, silo_status, SiloClient};
use super::silo_mapper::*;
use super::silo_models::*;
use super::silo_playback::*;

pub const SILO_PROVIDER_ID: &str = "silo";

const API_MAJOR: i32 = 2;
const SYSTEM_INFO_PATH: &str = "/api/v2/system/info";
const IDENTITY_PATH: &str = "/api/v2/system/identity";
const PROVIDERS_PATH: &str = "/api/v2/auth/providers";
const BRANDING_PATH: &str = "/api/v2/theme/branding";
const DEVICE_CAPABILITY_PATH: &str = "/api/v2/auth/device/capability";
const DEVICE_START_PATH: &str = "/api/v2/auth/device/start";
const DEVICE_POLL_PATH: &str = "/api/v2/auth/device/poll";
const DEVICE_CANCEL_PATH: &str = "/api/v2/auth/device/cancel";
const LOGIN_PATH: &str = "/api/v2/auth/login";
const REFRESH_PATH: &str = "/api/v2/auth/refresh";
const LOGOUT_PATH: &str = "/api/v2/auth/logout";
const PROFILES_PATH: &str = "/api/v2/profiles";
const USER_LIBRARIES_PATH: &str = "/api/v2/user/libraries";
const CATALOG_PATH: &str = "/api/v2/catalog";
const CATALOG_ITEMS_PATH: &str = "/api/v2/catalog/items";
const SERIES_PATH: &str = "/api/v2/catalog/series";
const WATCHED_PATH: &str = "/api/v2/watched";
const HOME_LAYOUT_PATH: &str = "/api/v2/home/layout";
const HOME_SECTIONS_PATH: &str = "/api/v2/home/sections";
const WATCH_PATH: &str = "/api/v2/watch";
const PLAYBACK_PATH: &str = "/api/v2/playback";
const PLAYBACK_START_PATH: &str = "/api/v2/playback/start";
const PLAYBACK_CAPABILITIES_PATH: &str = "/api/v2/playback/capabilities";
const PLAYBACK_PROTOCOL: i32 = 3;
const STOP_TRIES: u64 = 3;
const STOP_RETRY_MS: u64 = 250;
const MAX_REPLANS: usize = 3;
const CATALOG_MAX: i32 = 200;
const SEARCH_MAX: i32 = 100;
const TITLE_LOOKUP_LIMIT: i32 = 10;
const SEASONS_AT_ONCE: usize = 4;
const MAX_TRAVERSALS: usize = 32;
const TRAVERSAL_TTL_MS: i64 = 2 * 60 * 60_000;
const RENEW_BEFORE_MS: i64 = 60_000;
const ACCOUNT_REFRESH_MS: i64 = 7 * 24 * 60 * 60_000;
const DEVICE_NAME_MAX: usize = 120;
const SESSION_ENDED_STATUS: u16 = 410;
const AUTHORIZATION: &str = "Authorization";
const PROFILE_ID: &str = "X-Profile-Id";
const PROFILE_TOKEN: &str = "X-Profile-Token";
const PROFILE_VERIFICATION: &str = "profile_verification_required";
const INSTALLATION_CHANGED: &str = "installation_changed";
const VALIDATION_FAILED: &str = "validation_failed";
const PASSWORD_CHANGE_REQUIRED: &str = "password_change_required";
const NOT_SILO: &str = "not_silo";
const SIGNED_OUT: [u16; 3] = [400, 401, 403];

type Headers = Vec<(&'static str, String)>;
type Query = Vec<(&'static str, Option<String>)>;

/// Why a Silo sign-in was refused, when the server said so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiloSignInProblem {
    NotSilo,
    TemporaryPassword,
    PasswordSignInOff,
    TooManyTries,
}

/// The cursors kept for one list.
#[derive(Clone)]
struct Traversal {
    created_at_ms: i64,
    cursors: HashMap<i32, String>,
    window: Option<String>,
}

#[derive(Default)]
struct State {
    plays: HashMap<String, Arc<SiloPlayState>>,
    installations: HashMap<String, String>,
    legacy_quality: HashSet<String>,
    /// Oldest use first.
    traversals: Vec<(String, Traversal)>,
}

pub struct SiloProvider {
    client: SiloClient,
    state: Mutex<State>,
    pub(crate) artwork: SiloArtworkRefresher,
    /// Tests set the time here; None is the real clock.
    #[cfg(test)]
    pub(crate) test_now: Mutex<Option<i64>>,
}

fn failed() -> ServerException {
    ServerException::new(ServerFailure::Failed, None)
}

fn not_silo() -> ServerException {
    silo_problem(0, Some(NOT_SILO))
}

fn code_is(error: &ServerException, code: &str) -> bool {
    error.silo_code.as_deref() == Some(code)
}

fn random_id() -> String {
    let mut rng = rand::thread_rng();
    (0..32).map(|_| std::char::from_digit(rng.gen_range(0..16), 16).unwrap_or('0')).collect()
}

fn bearer(access: &str) -> Headers {
    vec![(AUTHORIZATION, format!("Bearer {access}"))]
}

fn credential_or_none(token: &str) -> Option<SiloCredential> {
    serde_json::from_str(token).ok()
}

fn encode_credential(credential: &SiloCredential) -> String {
    serde_json::to_string(credential).unwrap_or_default()
}

fn profile_id(session: &ServerSession) -> String {
    credential_or_none(&session.token).map(|c| c.profile_id).unwrap_or_default()
}

fn cache_key(session: &ServerSession) -> String {
    format!("{}|{}", session.connection.address, profile_id(session))
}

fn auth_headers(session: &ServerSession) -> Headers {
    let Some(credential) = credential_or_none(&session.token) else { return Vec::new() };
    let mut headers = bearer(&credential.access);
    headers.push((PROFILE_ID, credential.profile_id));
    if let Some(token) = credential.profile_token {
        headers.push((PROFILE_TOKEN, token));
    }
    headers
}

fn mapper(session: &ServerSession) -> SiloMapper {
    SiloMapper::new(&session.connection.address, &session.connection.id)
}

/// A link from a playback plan: root-relative to the address Silo is used at, path prefix included.
fn playback_url(session: &ServerSession, url: Option<&str>) -> Option<String> {
    absolute_url(session.connection.address.trim_end_matches('/'), url)
}

/// A PIN profile Silo wants checked again: the sign-in has to be renewed.
fn profile_locked(mut error: ServerException) -> ServerException {
    if code_is(&error, PROFILE_VERIFICATION) {
        error.failure = ServerFailure::AuthRequired;
    }
    error
}

fn library_query(library: &ServerLibrary, kind: ServerMediaKind, sort: Option<&str>, image_size: &str) -> Query {
    let typed = matches!(kind, ServerMediaKind::Movie | ServerMediaKind::Series).then(|| kind.content_type().to_string());
    vec![
        ("source", Some("query".to_string())),
        ("library_id", Some(library.id.clone())),
        ("type", typed),
        ("sort", sort.map(str::to_string)),
        ("image_size", Some(image_size.to_string())),
    ]
}

fn image_query(size: &str) -> Query {
    vec![("image_size", Some(size.to_string()))]
}

fn needs_seekable_route(plan: &PlanWire) -> bool {
    !plan.timeline.can_seek_anywhere
        && plan.delivery.starts_with("server_remux")
        && plan.source.duration_seconds.unwrap_or(0.0) > 0.0
        && !plan.plan_id.trim().is_empty()
        && !plan.plan_attempt_key.trim().is_empty()
}

impl SiloProvider {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            client: SiloClient::new(core),
            state: Default::default(),
            artwork: Default::default(),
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

    // Sign-in

    pub async fn find_server(&self, typed: &str) -> ServerResult<SiloServer> {
        let address = self.silo_address(typed).await?;
        let (server_id, providers, branding, codes) = tokio::join!(
            self.server_id(&address),
            self.get::<ProvidersWire>(&address, PROVIDERS_PATH, Vec::new(), Vec::new()),
            self.get::<BrandingWire>(&address, BRANDING_PATH, Vec::new(), Vec::new()),
            self.get::<DeviceCapabilityWire>(&address, DEVICE_CAPABILITY_PATH, Vec::new(), Vec::new()),
        );
        let methods = providers?;
        let capability = codes.ok();
        Ok(SiloServer {
            server_id: server_id?,
            name: branding
                .ok()
                .and_then(|b| b.server_name)
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| "Silo".to_string()),
            password_sign_in: methods.password_login || methods.items.iter().any(|p| p.mode == "credentials"),
            code_sign_in: capability.as_ref().map_or(true, |c| c.state == "available"),
            cancels_codes: capability.as_ref().map_or(true, |c| c.cancel),
            address,
        })
    }

    pub async fn start_code(&self, server: &SiloServer) -> ServerResult<SiloCode> {
        let started_at = self.now();
        let name: String = self.client.device_name().chars().take(DEVICE_NAME_MAX).collect();
        let body = json!({ "device_name": name, "device_platform": self.client.platform() });
        let reply: DeviceStartWire =
            self.send_for(Method::POST, &server.address, DEVICE_START_PATH, Some(&body), Vec::new()).await?;
        if reply.device_code.trim().is_empty() || reply.user_code.trim().is_empty() {
            return Err(failed());
        }
        let link_with_code = if reply.verification_uri_complete.trim().is_empty() {
            reply.verification_uri.clone()
        } else {
            reply.verification_uri_complete
        };
        Ok(SiloCode {
            device_code: reply.device_code,
            user_code: reply.user_code,
            link: reply.verification_uri,
            link_with_code,
            expires_at_ms: started_at + reply.expires_in.unwrap_or(900).max(1) * 1_000,
            server_expires_at: reply.expires_at,
            poll_every_ms: reply.interval.unwrap_or(3).max(1) * 1_000,
        })
    }

    pub async fn poll_code(&self, server: &SiloServer, code: &SiloCode) -> ServerResult<SiloCodeStatus> {
        let body = json!({ "device_code": code.device_code });
        let ended = |reason| Ok(SiloCodeStatus::Ended { reason });
        let reply: DevicePollWire =
            match self.send_for(Method::POST, &server.address, DEVICE_POLL_PATH, Some(&body), Vec::new()).await {
                Ok(reply) => reply,
                Err(error) if error.failure == ServerFailure::NotFound => return ended(SiloCodeEnd::Expired),
                Err(error) => return Err(error),
            };
        let poll_after_ms = (reply.poll_after.unwrap_or(0) * 1_000).max(code.poll_every_ms);
        match reply.status.as_str() {
            "pending" => Ok(SiloCodeStatus::Waiting {
                opened: reply.opened,
                expires_at_ms: moved_expiry(code, reply.expires_at.as_deref()),
                poll_after_ms,
            }),
            "approved" => match reply.tokens {
                Some(tokens) => Ok(SiloCodeStatus::Approved { tokens: to_tokens(tokens, self.now())? }),
                None => ended(SiloCodeEnd::Used),
            },
            "denied" => ended(SiloCodeEnd::Denied),
            "canceled" => ended(SiloCodeEnd::Canceled),
            "consumed" => ended(SiloCodeEnd::Used),
            "expired" => ended(SiloCodeEnd::Expired),
            _ => Ok(SiloCodeStatus::Waiting { opened: reply.opened, expires_at_ms: code.expires_at_ms, poll_after_ms }),
        }
    }

    /// An abandoned code can't be approved later.
    pub async fn cancel_code(&self, server: &SiloServer, code: &SiloCode) {
        if !server.cancels_codes {
            return;
        }
        let body = json!({ "device_code": code.device_code });
        let _ = self.send_raw(Method::POST, &server.address, DEVICE_CANCEL_PATH, Some(&body), Vec::new(), Vec::new()).await;
    }

    pub async fn password_sign_in(&self, server: &SiloServer, username: &str, password: &str) -> ServerResult<SiloTokens> {
        let body = json!({ "username": username.trim(), "password": password });
        let reply: TokenPairWire =
            self.send_for(Method::POST, &server.address, LOGIN_PATH, Some(&body), Vec::new()).await?;
        let tokens = to_tokens(reply, self.now())?;
        self.check_usable(server, &tokens).await?;
        Ok(tokens)
    }

    /// A temporary password has to be changed in Silo's web app before anything else works.
    pub async fn check_usable(&self, server: &SiloServer, tokens: &SiloTokens) -> ServerResult<()> {
        if !tokens.password_change_needed {
            return Ok(());
        }
        self.abandon(server, tokens).await;
        Err(silo_problem(403, Some(PASSWORD_CHANGE_REQUIRED)))
    }

    pub async fn profiles(&self, server: &SiloServer, tokens: &SiloTokens) -> ServerResult<Vec<SiloProfile>> {
        let reply: ProfilesWire =
            self.get(&server.address, PROFILES_PATH, bearer(&tokens.access), Vec::new()).await?;
        Ok(reply
            .items
            .into_iter()
            .filter(|p| !p.id.trim().is_empty())
            .map(|p| SiloProfile {
                name: if p.name.trim().is_empty() { p.id.clone() } else { p.name },
                id: p.id,
                has_pin: p.has_pin,
                is_child: p.is_child,
                is_primary: p.is_primary,
            })
            .collect())
    }

    /// The profile's token, or None when the PIN is wrong.
    pub async fn verify_pin(
        &self,
        server: &SiloServer,
        tokens: &SiloTokens,
        profile: &SiloProfile,
        pin: &str,
    ) -> ServerResult<Option<String>> {
        if pin.trim().is_empty() {
            return Ok(None);
        }
        let path = format!("{PROFILES_PATH}/{}/verify-pin", path_segment(&profile.id));
        let body = json!({ "pin": pin });
        let reply: SiloPinWire =
            self.send_for(Method::POST, &server.address, &path, Some(&body), bearer(&tokens.access)).await?;
        let valid = reply.valid;
        Ok(reply.profile_token.filter(|t| valid && !t.trim().is_empty()))
    }

    /// Kotlin `signIn(server, tokens, profile, profileToken, profileCount)`.
    pub fn sign_in_with(
        &self,
        server: &SiloServer,
        tokens: &SiloTokens,
        profile: &SiloProfile,
        profile_token: Option<&str>,
        profile_count: usize,
    ) -> ServerSignIn {
        let token = encode_credential(&SiloCredential {
            access: tokens.access.clone(),
            refresh: tokens.refresh.clone(),
            issued_at_ms: tokens.issued_at_ms,
            access_expires_at_ms: tokens.access_expires_at_ms,
            profile_id: profile.id.clone(),
            profile_token: profile_token.filter(|_| profile.has_pin).map(str::to_string),
            sign_in_id: random_id(),
            synced_at_ms: tokens.issued_at_ms,
        });
        log::add_secret(&tokens.refresh);
        log::add_secret(&tokens.access);
        ServerSignIn {
            address: server.address.clone(),
            server_name: server.name.clone(),
            server_id: server.server_id.clone(),
            user_id: format!("{}/{}", tokens.user_id, profile.id),
            user_name: if profile_count > 1 {
                format!("{} \u{b7} {}", tokens.user_name, profile.name)
            } else {
                tokens.user_name.clone()
            },
            token,
        }
    }

    /// Ends a sign-in that was never saved, so it doesn't stay in the server's list of devices.
    pub async fn abandon(&self, server: &SiloServer, tokens: &SiloTokens) {
        self.logout(&server.address, &tokens.access).await
    }

    pub fn library_kind(kind: &str) -> Option<ServerMediaKind> {
        match kind.trim().to_lowercase().as_str() {
            "movies" | "movie" => Some(ServerMediaKind::Movie),
            "series" | "shows" | "tv" | "tvshows" => Some(ServerMediaKind::Series),
            "mixed" | "video" => Some(ServerMediaKind::Mixed),
            _ => None,
        }
    }

    /// Why a sign-in was refused, for the message shown; None when Silo gave no reason the app knows.
    pub fn sign_in_problem(error: &ServerException) -> Option<SiloSignInProblem> {
        match error.silo_code.as_deref()? {
            NOT_SILO => Some(SiloSignInProblem::NotSilo),
            PASSWORD_CHANGE_REQUIRED => Some(SiloSignInProblem::TemporaryPassword),
            "local_login_disabled" => Some(SiloSignInProblem::PasswordSignInOff),
            "rate_limited" => Some(SiloSignInProblem::TooManyTries),
            _ => None,
        }
    }

    /// Silo's own id for the server; a Silo too old for the identity document is known by its address.
    async fn server_id(&self, address: &str) -> ServerResult<String> {
        match self.get::<IdentityWire>(address, IDENTITY_PATH, Vec::new(), Vec::new()).await {
            Ok(reply) => Some(reply.server_id).filter(|v| !v.trim().is_empty()).ok_or_else(not_silo),
            Err(error) if error.failure == ServerFailure::NotFound => Ok(address.to_string()),
            Err(error) => Err(error),
        }
    }

    /// The address once it answers as Silo's own API, following a move from http to https on the same host.
    async fn silo_address(&self, typed: &str) -> ServerResult<String> {
        let mut site = normalize_server_address(typed, "")
            .ok_or_else(|| ServerException::new(ServerFailure::NotFound, None))?;
        for _ in 0..2 {
            let reply = match self
                .client
                .execute(Method::GET, &site, SYSTEM_INFO_PATH, &[], &[], None, true)
                .await
            {
                Ok(reply) => reply,
                Err(error) if error.failure == ServerFailure::Unreachable || silo_status(&error).is_none() => {
                    return Err(error)
                }
                Err(_) => return Err(not_silo()),
            };
            if !(300..400).contains(&reply.status) {
                let info = parse::<SystemInfoWire>(&reply.body).ok();
                return if info.and_then(|i| i.api_major) == Some(API_MAJOR) { Ok(site) } else { Err(not_silo()) };
            }
            let current = Url::parse(&site).ok();
            let moved = reply
                .location
                .as_deref()
                .map(|l| l.split(SYSTEM_INFO_PATH).next().unwrap_or(l))
                .and_then(|l| normalize_server_address(l, ""))
                .filter(|moved| {
                    let next = Url::parse(moved).ok();
                    let downgrade = current.as_ref().is_some_and(|c| c.scheme() == "https")
                        && next.as_ref().is_some_and(|n| n.scheme() == "http");
                    *moved != site
                        && next.as_ref().and_then(|n| n.host_str()) == current.as_ref().and_then(|c| c.host_str())
                        && !downgrade
                })
                .ok_or_else(not_silo)?;
            site = moved;
        }
        Err(not_silo())
    }

    // Browsing

    /// Fresh artwork links for `content_id`; Silo's signed links run out after a few hours.
    pub(crate) async fn fresh_artwork(
        &self,
        session: &ServerSession,
        content_id: &str,
    ) -> ServerResult<SiloArtworkLinks> {
        let item = self.item(session, content_id, "medium").await?;
        let mapper = mapper(session);
        Ok([
            (SiloArtworkKind::Poster, item.poster_url.as_deref()),
            (SiloArtworkKind::Backdrop, item.backdrop_url.as_deref()),
            (SiloArtworkKind::Logo, item.logo_url.as_deref()),
        ]
        .into_iter()
        .filter_map(|(kind, url)| mapper.artwork(url).map(|u| (kind, u)))
        .collect())
    }

    async fn item(&self, session: &ServerSession, content_id: &str, image_size: &str) -> ServerResult<CatalogItemWire> {
        let path = format!("{CATALOG_ITEMS_PATH}/{}", path_segment(content_id));
        self.get(&session.connection.address, &path, auth_headers(session), image_query(image_size)).await
    }

    /// Every episode of a series, a few seasons at a time to stay inside Silo's request limit.
    async fn episodes(&self, session: &ServerSession, series_id: &str) -> ServerResult<Vec<EpisodeWire>> {
        let path = format!("{SERIES_PATH}/{}/seasons", path_segment(series_id));
        let query = vec![("include_artwork", Some("false".to_string()))];
        let reply: SeasonsWire = self.get(&session.connection.address, &path, auth_headers(session), query).await?;
        let mut seasons: Vec<i32> = reply.items.iter().map(|s| s.season_number).collect();
        seasons.sort_unstable();
        seasons.dedup();
        let mut episodes = Vec::new();
        for chunk in seasons.chunks(SEASONS_AT_ONCE) {
            let loaded = futures::future::try_join_all(
                chunk.iter().map(|season| self.season_episodes(session, series_id, *season)),
            )
            .await?;
            episodes.extend(loaded.into_iter().flatten());
        }
        Ok(episodes)
    }

    async fn season_episodes(
        &self,
        session: &ServerSession,
        series_id: &str,
        season: i32,
    ) -> ServerResult<Vec<EpisodeWire>> {
        let path = format!("{SERIES_PATH}/{}/seasons/{season}/episodes", path_segment(series_id));
        let reply: EpisodesWire =
            self.get(&session.connection.address, &path, auth_headers(session), image_query("small")).await?;
        Ok(reply.items.into_iter().filter(|e| !e.content_id.trim().is_empty()).collect())
    }

    /// One page of a catalog list at an offset. Silo pages with cursors, so the cursor for the next page is kept, and
    /// a page reached any other way is found with Silo's seek from the list's window cursor.
    async fn catalog_page(
        &self,
        session: &ServerSession,
        purpose: &str,
        query: &Query,
        start: i32,
        limit: i32,
    ) -> ServerResult<CatalogPageWire> {
        let key = format!("{}|{}|{purpose}|{query:?}|{limit}", session.connection.id, profile_id(session));
        for attempt in 0..2 {
            let traversal = self.traversal(&key);
            let mut position: Query = Vec::new();
            if start != 0 {
                if let Some(cursor) = traversal.cursors.get(&start) {
                    position.push(("cursor", Some(cursor.clone())));
                } else {
                    let window = match traversal.window {
                        Some(window) => Some(window),
                        None => {
                            Box::pin(self.catalog_page(session, purpose, query, 0, limit)).await?;
                            self.traversal(&key).window
                        }
                    };
                    position.push(("cursor", window));
                    position.push(("seek", Some(start.to_string())));
                }
            }
            let mut full = query.clone();
            full.push(("limit", Some(limit.to_string())));
            full.extend(position);
            let reply: CatalogPageWire =
                match self.get(&session.connection.address, CATALOG_PATH, auth_headers(session), full).await {
                    Ok(reply) => reply,
                    Err(error) => {
                        if !code_is(&error, "invalid_cursor") || attempt > 0 {
                            return Err(error);
                        }
                        self.state.lock().traversals.retain(|(k, _)| *k != key);
                        continue;
                    }
                };
            let next = reply
                .page
                .as_ref()
                .filter(|p| p.has_more)
                .and_then(|p| p.next_cursor.clone())
                .filter(|c| !c.trim().is_empty());
            let mut state = self.state.lock();
            if let Some((_, kept)) = state.traversals.iter_mut().find(|(k, _)| *k == key) {
                if let Some(window) = reply.window_cursor.clone().filter(|w| !w.trim().is_empty()) {
                    kept.window = Some(window);
                }
                if let Some(next) = next {
                    kept.cursors.insert(start + limit, next);
                }
            }
            drop(state);
            return Ok(reply);
        }
        Err(failed())
    }

    /// The cursors kept for one list, newest lists kept when there are too many.
    fn traversal(&self, key: &str) -> Traversal {
        let mut state = self.state.lock();
        let kept = state
            .traversals
            .iter()
            .position(|(k, _)| k == key)
            .map(|i| state.traversals.remove(i).1)
            .filter(|t| now_millis() - t.created_at_ms < TRAVERSAL_TTL_MS)
            .unwrap_or_else(|| Traversal { created_at_ms: now_millis(), cursors: HashMap::new(), window: None });
        state.traversals.push((key.to_string(), kept.clone()));
        while state.traversals.len() > MAX_TRAVERSALS {
            state.traversals.remove(0);
        }
        kept
    }

    // Playback

    async fn watch_state(&self, session: &ServerSession, item_id: &str) -> ServerResult<WatchStateWire> {
        let path = format!("{WATCH_PATH}/{}", path_segment(item_id));
        let mut headers = auth_headers(session);
        headers.extend(self.client.device_headers());
        self.get(&session.connection.address, &path, headers, Vec::new()).await
    }

    /// The server's playback installation, which every playback call carries; Silo playback switched off or too old
    /// says so.
    async fn installation_id(&self, session: &ServerSession) -> ServerResult<String> {
        let key = cache_key(session);
        if let Some(id) = self.state.lock().installations.get(&key) {
            return Ok(id.clone());
        }
        let document: PlaybackCapabilitiesWire = self
            .get(&session.connection.address, PLAYBACK_CAPABILITIES_PATH, auth_headers(session), Vec::new())
            .await?;
        let usable = document.state == "available"
            && document.allowed
            && document.protocol_versions.contains(&PLAYBACK_PROTOCOL)
            && document.features.iter().any(|f| f == "sequenced_progress_v1");
        let id = document
            .installation_id
            .filter(|id| usable && !id.trim().is_empty())
            .ok_or_else(|| ServerException::new(ServerFailure::Unsupported, None))?;
        self.state.lock().installations.insert(key, id.clone());
        Ok(id)
    }

    async fn send_playback(
        &self,
        session: &ServerSession,
        method: Method,
        path: &str,
        body: &Value,
    ) -> ServerResult<String> {
        let mut headers = auth_headers(session);
        headers.extend(self.client.device_headers());
        let result = self.send_raw(method, &session.connection.address, path, Some(body), headers, Vec::new()).await;
        if result.as_ref().is_err_and(|e| code_is(e, INSTALLATION_CHANGED)) {
            self.state.lock().installations.remove(&cache_key(session));
        }
        result
    }

    /// Swaps a copy remux for another route when Silo has one, normally a conversion the player can seek in. Without
    /// one the copy is kept: it starts at 0, so its positions still match the file.
    async fn seekable_plan(
        &self,
        session: &ServerSession,
        start: &Value,
        session_id: String,
        started: PlanWire,
    ) -> (String, PlanWire) {
        let mut current = (session_id, started);
        let mut attempted = Vec::new();
        while needs_seekable_route(&current.1) && attempted.len() < MAX_REPLANS {
            attempted.push(current.1.plan_attempt_key.clone());
            let body = silo_replan_body(start, &current.1, &attempted, &random_id());
            let path = format!("{PLAYBACK_PATH}/{}/replan", path_segment(&current.0));
            let next = self
                .send_playback(session, Method::POST, &path, &body)
                .await
                .and_then(|text| parse::<DecisionWire>(&text));
            let Ok(next) = next else { break };
            let playable = next.outcome == "playable";
            let Some(plan) = next.plan.filter(|p| playable && !p.stream.url.trim().is_empty()) else { break };
            let id = next.session_id.filter(|s| !s.trim().is_empty()).unwrap_or(current.0);
            current = (id, plan);
        }
        current
    }

    /// Silo keeps the first stop; the same stop is sent again after a lost connection or a busy server.
    async fn stop_with_retries(&self, session: &ServerSession, path: &str, body: &Value) -> ServerResult<()> {
        for attempt in 0..STOP_TRIES {
            match self.send_playback(session, Method::DELETE, path, body).await {
                Ok(_) => return Ok(()),
                Err(error) => {
                    if error.failure != ServerFailure::Unreachable || attempt == STOP_TRIES - 1 {
                        return Err(error);
                    }
                    tokio::time::sleep(Duration::from_millis(STOP_RETRY_MS * (attempt + 1))).await;
                }
            }
        }
        Ok(())
    }

    // Requests

    async fn logout(&self, address: &str, access: &str) {
        let _ = self.send_raw(Method::POST, address, LOGOUT_PATH, None, bearer(access), Vec::new()).await;
    }

    async fn send_raw(
        &self,
        method: Method,
        address: &str,
        path: &str,
        body: Option<&Value>,
        headers: Headers,
        query: Query,
    ) -> ServerResult<String> {
        self.client
            .execute(method, address, path, &headers, &query, body.map(Value::to_string), false)
            .await
            .map(|r| r.body)
            .map_err(profile_locked)
    }

    async fn send_for<T: DeserializeOwned>(
        &self,
        method: Method,
        address: &str,
        path: &str,
        body: Option<&Value>,
        headers: Headers,
    ) -> ServerResult<T> {
        parse(&self.send_raw(method, address, path, body, headers, Vec::new()).await?)
    }

    async fn get<T: DeserializeOwned>(
        &self,
        address: &str,
        path: &str,
        headers: Headers,
        query: Query,
    ) -> ServerResult<T> {
        parse(&self.send_raw(Method::GET, address, path, None, headers, query).await?)
    }
}

/// Silo pushes the end of a code back while someone has it open; the local deadline moves by the same amount.
fn moved_expiry(code: &SiloCode, server_expires_at: Option<&str>) -> i64 {
    let moved = server_expires_at.and_then(iso_to_millis);
    let original = code.server_expires_at.as_deref().and_then(iso_to_millis);
    match (moved, original) {
        (Some(moved), Some(original)) => code.expires_at_ms.max(code.expires_at_ms + (moved - original)),
        _ => code.expires_at_ms,
    }
}

fn to_tokens(reply: TokenPairWire, issued_at: i64) -> ServerResult<SiloTokens> {
    if reply.access_token.trim().is_empty() || reply.refresh_token.trim().is_empty() {
        return Err(failed());
    }
    let account = reply.user.ok_or_else(failed)?;
    log::add_secret(&reply.access_token);
    log::add_secret(&reply.refresh_token);
    Ok(SiloTokens {
        access: reply.access_token,
        refresh: reply.refresh_token,
        issued_at_ms: issued_at,
        access_expires_at_ms: issued_at + reply.expires_in * 1_000,
        user_id: account.id,
        user_name: account.username,
        password_change_needed: account.password_change_required,
    })
}

const CAPABILITIES: [ServerCapability; 5] = [
    ServerCapability::Search,
    ServerCapability::ExternalIdLookup,
    ServerCapability::UserStateRead,
    ServerCapability::UserStateWrite,
    ServerCapability::Transcoding,
];

#[async_trait]
impl ServerProvider for SiloProvider {
    fn id(&self) -> &str {
        SILO_PROVIDER_ID
    }
    fn display_name(&self) -> &str {
        "Silo"
    }
    fn capabilities(&self) -> &[ServerCapability] {
        &CAPABILITIES
    }
    fn minimum_version(&self) -> &str {
        ""
    }

    async fn libraries(&self, session: &ServerSession) -> ServerResult<Vec<ServerLibrary>> {
        let mut reply: UserLibrariesWire = self
            .get(&session.connection.address, USER_LIBRARIES_PATH, auth_headers(session), Vec::new())
            .await?;
        reply.items.sort_by_key(|l| l.sort_order);
        Ok(reply
            .items
            .into_iter()
            .filter_map(|library| {
                let kind = Self::library_kind(&library.kind)?;
                let name = if library.name.trim().is_empty() { library.id.clone() } else { library.name };
                Some(ServerLibrary { id: library.id, name, kind, selected: true })
            })
            .collect())
    }

    async fn library_page(
        &self,
        session: &ServerSession,
        library: &ServerLibrary,
        start: i32,
        limit: i32,
    ) -> ServerResult<ServerPage<ServerTitle>> {
        let query = library_query(library, library.kind, Some("-added_at"), "medium");
        let page = self.catalog_page(session, "library", &query, start, limit).await?;
        let mapper = mapper(session);
        Ok(ServerPage {
            items: page.items.iter().filter_map(|i| mapper.title(i)).collect(),
            total_count: page.total.filter(|_| page.total_exact),
        })
    }

    async fn search(
        &self,
        session: &ServerSession,
        kind: ServerMediaKind,
        libraries: &[ServerLibrary],
        query: &str,
        limit: i32,
    ) -> ServerResult<Vec<ServerTitle>> {
        let replies = futures::future::try_join_all(libraries.iter().filter(|l| l.holds(kind)).map(|library| {
            let mut params = library_query(library, kind, None, "medium");
            params.push(("q", Some(query.trim().to_string())));
            params.push(("limit", Some(limit.clamp(1, SEARCH_MAX).to_string())));
            async move {
                self.get::<CatalogPageWire>(&session.connection.address, CATALOG_PATH, auth_headers(session), params)
                    .await
            }
        }))
        .await?;
        let mapper = mapper(session);
        let mut seen = HashSet::new();
        Ok(replies
            .iter()
            .flat_map(|r| r.items.iter())
            .filter_map(|i| mapper.title(i))
            .filter(|t| seen.insert(t.preview.id.clone()))
            .take(limit.max(0) as usize)
            .collect())
    }

    async fn details(&self, session: &ServerSession, item_id: &str) -> ServerResult<ServerItemDetails> {
        let item = self.item(session, item_id, "large").await?;
        let episodes = if silo_kind(&item.kind) == Some(ServerMediaKind::Series) {
            self.episodes(session, item_id).await?
        } else {
            Vec::new()
        };
        let mapper = mapper(session);
        let user_states = if episodes.is_empty() {
            mapper.user_state(&item).into_iter().collect()
        } else {
            episodes.iter().filter_map(|e| mapper.episode_state(e)).collect()
        };
        Ok(ServerItemDetails {
            meta: mapper.details(&item, &episodes)?,
            external_ids: item_external_ids(&item),
            user_states,
        })
    }

    async fn set_played(&self, session: &ServerSession, item_id: &str, played: bool) -> ServerResult<()> {
        let method = if played { Method::POST } else { Method::DELETE };
        let path = format!("{WATCHED_PATH}/{}", path_segment(item_id));
        self.send_raw(method, &session.connection.address, &path, None, auth_headers(session), Vec::new()).await?;
        Ok(())
    }

    /// The profile's Continue Watching row from Silo's Home, without the next-up episodes the app works out itself.
    async fn resume_items(&self, session: &ServerSession, limit: i32) -> ServerResult<Vec<ServerTitle>> {
        let address = &session.connection.address;
        let layout: HomeLayoutWire = self.get(address, HOME_LAYOUT_PATH, auth_headers(session), Vec::new()).await?;
        let Some(section) = layout.sections.iter().find(|s| s.section_type == "continue_watching") else {
            return Ok(Vec::new());
        };
        let path = format!("{HOME_SECTIONS_PATH}/{}/items", path_segment(&section.id));
        let reply: HomeSectionWire =
            self.get(address, &path, auth_headers(session), image_query("medium")).await?;
        let libraries = session.connection.selected_libraries_all();
        let mapper = mapper(session);
        let mut seen = HashSet::new();
        Ok(reply
            .items
            .iter()
            .filter(|i| i.item_source.as_deref() != Some("next_up") && i.position_seconds.unwrap_or(0.0) > 0.0)
            .filter_map(|i| mapper.resume_title(i))
            .filter(|title| {
                ServerMediaKind::from_content_type(Some(&title.preview.r#type))
                    .is_some_and(|kind| libraries.iter().any(|l| l.holds(kind)))
            })
            .filter(|t| seen.insert(t.preview.id.clone()))
            .take(limit.max(0) as usize)
            .collect())
    }

    async fn external_id_index(
        &self,
        session: &ServerSession,
        library: &ServerLibrary,
        start: i32,
        limit: i32,
    ) -> ServerResult<ServerPage<ServerIndexEntry>> {
        let mapper = mapper(session);
        let mut entries: Vec<ServerIndexEntry> = Vec::new();
        let mut total = None;
        while (entries.len() as i32) < limit {
            let size = CATALOG_MAX.min(limit - entries.len() as i32);
            let query = library_query(library, library.kind, Some("title"), "small");
            let page = self.catalog_page(session, "index", &query, start + entries.len() as i32, size).await?;
            entries.extend(page.items.iter().map(|i| mapper.index_entry(i)));
            total = page.total.filter(|_| page.total_exact);
            if (page.items.len() as i32) < size || !page.page.as_ref().is_some_and(|p| p.has_more) {
                break;
            }
        }
        Ok(ServerPage { items: entries, total_count: total })
    }

    /// Silo names most titles after an external id, so a title is usually one read away; otherwise a title search.
    async fn lookup_title(
        &self,
        session: &ServerSession,
        library: &ServerLibrary,
        query: &ServerTitleQuery,
    ) -> ServerResult<Option<Vec<ServerIndexEntry>>> {
        let kinds = if library.kind == ServerMediaKind::Mixed {
            vec![ServerMediaKind::Movie, ServerMediaKind::Series]
        } else {
            vec![library.kind]
        };
        for content_id in kinds.into_iter().flat_map(|k| content_id_candidates(k, &query.ids)) {
            let item = match self.item(session, &content_id, "small").await {
                Ok(item) => item,
                Err(error) if error.failure == ServerFailure::NotFound => continue,
                Err(error) => return Err(error),
            };
            let Some(kind) = silo_kind(&item.kind) else { continue };
            if library.holds(kind) {
                let ids = item_external_ids(&item);
                return Ok(Some(vec![ServerIndexEntry { item_id: item.content_id, ids, year: item.year }]));
            }
        }
        let Some(name) = query.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) else {
            return Ok(Some(Vec::new()));
        };
        let mut params = library_query(library, library.kind, None, "small");
        params.push(("q", Some(query.year.map(|y| format!("{name} {y}")).unwrap_or_else(|| name.to_string()))));
        params.push(("limit", Some(TITLE_LOOKUP_LIMIT.to_string())));
        let reply: CatalogPageWire =
            self.get(&session.connection.address, CATALOG_PATH, auth_headers(session), params).await?;
        let mapper = mapper(session);
        Ok(Some(
            reply
                .items
                .iter()
                .filter(|i| silo_kind(&i.kind).is_some_and(|k| library.holds(k)))
                .map(|i| mapper.index_entry(i))
                .collect(),
        ))
    }

    async fn find_episode(
        &self,
        session: &ServerSession,
        series_item_id: &str,
        season: i32,
        episode: i32,
    ) -> ServerResult<Option<ServerEpisode>> {
        if let Some(content_id) = episode_content_id(series_item_id, season, episode) {
            match self.item(session, &content_id, "small").await {
                Ok(item) => {
                    if item.kind.eq_ignore_ascii_case("episode")
                        && item.season_number == Some(season)
                        && item.episode_number == Some(episode)
                    {
                        return Ok(Some(ServerEpisode { item_id: item.content_id, premiere_date: item.air_date }));
                    }
                }
                Err(error) if error.failure == ServerFailure::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        let episodes = match self.season_episodes(session, series_item_id, season).await {
            Ok(episodes) => episodes,
            Err(error) if error.failure == ServerFailure::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut matches = episodes.into_iter().filter(|e| e.episode_number == episode);
        Ok(match (matches.next(), matches.next()) {
            (Some(m), None) => Some(ServerEpisode { item_id: m.content_id, premiere_date: m.air_date }),
            _ => None,
        })
    }

    async fn candidates(&self, session: &ServerSession, item_id: &str) -> ServerResult<Vec<ServerCandidate>> {
        let state = self.watch_state(session, item_id).await?;
        Ok(mapper(session).candidates(item_id, &state.versions))
    }

    async fn prepare_playback(
        &self,
        session: &ServerSession,
        request: &ServerPlaybackRequest,
    ) -> ServerResult<ServerPlaybackSession> {
        let credential = credential_or_none(&session.token)
            .ok_or_else(|| ServerException::new(ServerFailure::AuthRequired, None))?;
        let item_id = &request.target.item.item_id;
        let installation_id = self.installation_id(session).await?;
        let state = self.watch_state(session, item_id).await?;
        let file_id = request
            .target
            .media_source_id
            .clone()
            .or_else(|| {
                state
                    .user_data
                    .as_ref()
                    .and_then(|d| d.last_file_id.clone())
                    .filter(|last| state.versions.iter().any(|v| v.file_id == *last))
            })
            .or_else(|| state.versions.first().map(|v| v.file_id.clone()))
            .ok_or_else(|| ServerException::new(ServerFailure::NotFound, None))?;
        let attempt_id = random_id();
        let support = if request.capabilities.direct_play_all {
            SiloDirectSupport::ANY
        } else {
            SiloDirectSupport::EXOPLAYER
        };
        let start = SiloStartRequest {
            installation_id: &installation_id,
            file_id: &file_id,
            profile_id: &credential.profile_id,
            attempt_id: &attempt_id,
            direct: request.capabilities.allow_direct_play,
            audio_index: request.audio_stream_index,
            subtitle_index: request.subtitle_stream_index,
            platform: self.client.platform(),
            form_factor: self.client.form_factor(),
            app_version: self.client.app_version(),
        };
        let key = cache_key(session);
        let legacy = self.state.lock().legacy_quality.contains(&key);
        let mut body = silo_start_body(&start, &support, legacy);
        let decision: DecisionWire = match self.send_playback(session, Method::POST, PLAYBACK_START_PATH, &body).await {
            Ok(text) => parse(&text)?,
            Err(error) => {
                if silo_status(&error) != Some(422) && !code_is(&error, VALIDATION_FAILED) {
                    return Err(error);
                }
                if self.state.lock().legacy_quality.remove(&key) {
                    return Err(error);
                }
                body = silo_start_body(&start, &support, true);
                let text = self.send_playback(session, Method::POST, PLAYBACK_START_PATH, &body).await?;
                let decision = parse(&text)?;
                self.state.lock().legacy_quality.insert(key.clone());
                decision
            }
        };
        let reason = decision.terminal.as_ref().map(|t| t.reason.clone());
        let playable = decision.outcome == "playable";
        let (started_session, started) = match (decision.session_id, decision.plan) {
            (Some(id), Some(plan)) if playable && !id.trim().is_empty() && !plan.stream.url.trim().is_empty() => {
                (id, plan)
            }
            _ => {
                if reason.as_deref() == Some(INSTALLATION_CHANGED) {
                    self.state.lock().installations.remove(&key);
                }
                return Err(ServerException::new(ServerFailure::Unsupported, reason));
            }
        };
        let (session_id, plan) = self.seekable_plan(session, &body, started_session, started).await;
        let effective_file =
            plan.effective_media_file_id.clone().filter(|f| !f.trim().is_empty()).unwrap_or(file_id);
        let version = state.versions.iter().find(|v| v.file_id == effective_file);
        let method = if plan.delivery == "original_http" {
            ServerPlayMethod::DirectPlay
        } else if plan.delivery.starts_with("server_remux") {
            ServerPlayMethod::DirectStream
        } else {
            ServerPlayMethod::Transcode
        };
        let headers: std::collections::BTreeMap<String, String> =
            auth_headers(session).into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        let subtitles: Vec<StreamSubtitle> = plan
            .subtitle
            .inventory
            .iter()
            .filter(|e| e.delivery == "sidecar" && e.url.as_deref().is_some_and(|u| !u.trim().is_empty()))
            .filter(|e| method != ServerPlayMethod::DirectPlay || e.source != "embedded")
            .filter_map(|entry| {
                let present = |v: &Option<String>| v.clone().filter(|v| !v.trim().is_empty());
                let value = json!({
                    "url": playback_url(session, entry.url.as_deref())?,
                    "language": present(&entry.language).unwrap_or_else(|| "und".into()),
                    "name": present(&entry.label).unwrap_or_else(|| "Silo".into()),
                    "headers": headers,
                });
                serde_json::from_value(value).ok()
            })
            .collect();
        let selected_audio = plan.selected_tracks.audio.as_ref().and_then(|a| a.index);
        let selected_subtitle = plan.selected_tracks.subtitle.as_ref().and_then(|s| s.index);
        self.state.lock().plays.insert(
            session_id.clone(),
            Arc::new(SiloPlayState::new(installation_id, item_id.clone(), plan.timeline.timeline_offset_seconds)),
        );
        Ok(ServerPlaybackSession {
            target: ServerPlaybackTarget {
                item: request.target.item.clone(),
                media_source_id: Some(effective_file.clone()),
            },
            media_source_id: effective_file,
            url: playback_url(session, Some(&plan.stream.url)).ok_or_else(failed)?,
            headers,
            subtitles,
            play_session_id: Some(session_id),
            play_method: method,
            audio_tracks: version
                .map(|v| v.audio_tracks.as_slice())
                .unwrap_or_default()
                .iter()
                .enumerate()
                .map(|(index, track)| ServerTrack {
                    index: index as i32,
                    label: audio_label(track),
                    language: track.language.clone(),
                    selected: Some(index as i32) == selected_audio,
                })
                .collect(),
            burn_in_subtitles: plan
                .subtitle
                .inventory
                .iter()
                .filter(|e| e.delivery == "burn_in_only" && !e.is_unplayable())
                .map(|entry| ServerTrack {
                    index: entry.combined_index,
                    label: entry
                        .label
                        .clone()
                        .or_else(|| entry.language.clone())
                        .unwrap_or_else(|| entry.combined_index.to_string()),
                    language: entry.language.clone(),
                    selected: Some(entry.combined_index) == selected_subtitle,
                })
                .collect(),
            transcode_reasons: if method == ServerPlayMethod::DirectPlay {
                Vec::new()
            } else {
                plan.decision_reason
                    .clone()
                    .into_iter()
                    .chain(plan.degradation_warnings.iter().map(|w| w.code.clone()))
                    .collect()
            },
        })
    }

    async fn report(
        &self,
        session: &ServerSession,
        playback: &ServerPlaybackSession,
        event: &ServerPlaybackEvent,
    ) -> ServerResult<()> {
        let Some(session_id) = playback.play_session_id.clone() else { return Ok(()) };
        let Some(state) = self.state.lock().plays.get(&session_id).cloned() else { return Ok(()) };
        let position = event.position_ms.max(0) as f64 / 1_000.0 + state.timeline_offset_seconds;
        let path = format!("{PLAYBACK_PATH}/{}", path_segment(&session_id));
        let result = match event.kind {
            ServerPlaybackEventType::Start => Ok(()),
            ServerPlaybackEventType::Stop => {
                let body = silo_stop_body(&state.installation_id, &random_id(), state.next_sequence(), position);
                let result = self.stop_with_retries(session, &path, &body).await;
                if !result.as_ref().is_err_and(|e| e.failure == ServerFailure::AuthRequired) {
                    self.state.lock().plays.remove(&session_id);
                }
                result
            }
            _ => {
                let body = silo_progress_body(&state.installation_id, state.next_sequence(), position, event.is_paused);
                self.send_playback(session, Method::POST, &format!("{path}/progress"), &body).await.map(|_| ())
            }
        };
        match result {
            Err(error)
                if error.failure == ServerFailure::NotFound || silo_status(&error) == Some(SESSION_ENDED_STATUS) =>
            {
                self.state.lock().plays.remove(&session_id);
                Ok(())
            }
            other => other,
        }
    }

    async fn sign_out(&self, session: &ServerSession) -> ServerResult<()> {
        if let Some(credential) = credential_or_none(&session.token) {
            self.logout(&session.connection.address, &credential.access).await;
        }
        Ok(())
    }

    /// Renewed once half the token's life has passed, so a play that starts now keeps a valid token to its end.
    fn renewal_due(&self, session: &ServerSession) -> bool {
        let Some(credential) = credential_or_none(&session.token) else { return false };
        let half_life = if credential.issued_at_ms > 0 {
            (credential.access_expires_at_ms - credential.issued_at_ms) / 2
        } else {
            RENEW_BEFORE_MS
        };
        self.now() >= credential.access_expires_at_ms - half_life.max(RENEW_BEFORE_MS)
    }

    /// A new token pair, unless the server ended the sign-in or wants a PIN profile checked again: renewing can't fix
    /// those.
    async fn renew_token(
        &self,
        session: &ServerSession,
        failure: Option<&ServerException>,
    ) -> ServerResult<Option<String>> {
        if failure.is_some_and(|e| code_is(e, PROFILE_VERIFICATION)) {
            return Ok(None);
        }
        let Some(credential) = credential_or_none(&session.token) else { return Ok(None) };
        let started_at = self.now();
        let body = json!({ "refresh_token": credential.refresh });
        let address = &session.connection.address;
        let reply: TokenPairWire =
            match self.send_for(Method::POST, address, REFRESH_PATH, Some(&body), Vec::new()).await {
                Ok(reply) => reply,
                Err(mut error) => {
                    if silo_status(&error).is_some_and(|s| SIGNED_OUT.contains(&s)) {
                        error.failure = ServerFailure::AuthRequired;
                    }
                    return Err(error);
                }
            };
        if reply.access_token.trim().is_empty() {
            return Err(failed());
        }
        log::add_secret(&reply.access_token);
        let synced_at_ms = if started_at - credential.synced_at_ms >= ACCOUNT_REFRESH_MS {
            started_at
        } else {
            credential.synced_at_ms
        };
        let refresh = if reply.refresh_token.trim().is_empty() {
            credential.refresh.clone()
        } else {
            reply.refresh_token
        };
        log::add_secret(&refresh);
        Ok(Some(encode_credential(&SiloCredential {
            access: reply.access_token,
            refresh,
            issued_at_ms: started_at,
            access_expires_at_ms: started_at + reply.expires_in * 1_000,
            synced_at_ms,
            ..credential
        })))
    }

    /// The account gets the refresh token only; each device gets its own short-lived access token from it.
    fn token_for_account(&self, token: &str) -> String {
        match credential_or_none(token) {
            Some(credential) => encode_credential(&SiloCredential {
                access: String::new(),
                issued_at_ms: 0,
                access_expires_at_ms: 0,
                ..credential
            }),
            None => token.to_string(),
        }
    }

    /// The same sign-in on this device is at least as fresh as the account's copy, and its token still works.
    fn keeps_local_token(&self, local: &str, from_account: &str) -> bool {
        let local_sign_in = credential_or_none(local).map(|c| c.sign_in_id).unwrap_or_default();
        !local_sign_in.is_empty()
            && credential_or_none(from_account).is_some_and(|c| c.sign_in_id == local_sign_in)
    }

    /// Refresh tokens last 30 days and older ones keep working, so the account only needs a fresh copy now and then.
    fn renewal_changes_account(&self, previous: &str, renewed: &str) -> bool {
        credential_or_none(previous).map(|c| c.synced_at_ms) != credential_or_none(renewed).map(|c| c.synced_at_ms)
    }
}

#[cfg(test)]
#[path = "silo_provider_tests.rs"]
mod tests;
