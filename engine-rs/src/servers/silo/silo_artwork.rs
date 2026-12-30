//! Port of SiloArtwork.kt. Silo signs its artwork links for a few hours; each link the app keeps names its title in
//! the fragment, so an expired one can be swapped for a fresh link to the same picture.

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use url::Url;

use crate::core::log;
use crate::core::time::now_millis;
use crate::servers::http_util::{decode, encode_parameter};
use crate::servers::server_models::{ServerException, ServerFailure};
use crate::servers::server_provider::ServerResult;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SiloArtworkKind {
    Poster,
    Backdrop,
    Logo,
}

impl SiloArtworkKind {
    fn mark_name(self) -> &'static str {
        match self {
            Self::Poster => "poster",
            Self::Backdrop => "background",
            Self::Logo => "logo",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SiloArtworkMark {
    pub connection_id: String,
    pub content_id: String,
    pub kind: SiloArtworkKind,
}

const MARK: &str = "nuvio-silo=";

#[derive(Clone, Copy, Debug, Default)]
pub struct SiloArtworkLink;

impl SiloArtworkLink {
    pub fn mark(url: &str, connection_id: &str, content_id: &str, kind: SiloArtworkKind) -> String {
        if url.contains('#') || content_id.trim().is_empty() {
            return url.to_string();
        }
        let encode = |v: &str| encode_parameter(v).replace('.', "%2E");
        format!("{url}#{MARK}{}.{}.{}", encode(connection_id), encode(content_id), kind.mark_name())
    }

    pub fn parse(url: &str) -> Option<SiloArtworkMark> {
        let fragment = url.split_once('#').map(|(_, f)| f).unwrap_or("");
        let value = fragment.split('&').find_map(|part| part.strip_prefix(MARK))?;
        let parts: Vec<&str> = value.split('.').collect();
        if parts.len() != 3 {
            return None;
        }
        let kind = [SiloArtworkKind::Poster, SiloArtworkKind::Backdrop, SiloArtworkKind::Logo]
            .into_iter()
            .find(|k| k.mark_name().eq_ignore_ascii_case(parts[2]))?;
        let connection_id = Some(decode(parts[0])).filter(|v| !v.trim().is_empty())?;
        let content_id = Some(decode(parts[1])).filter(|v| !v.trim().is_empty())?;
        Some(SiloArtworkMark { connection_id, content_id, kind })
    }

    /// Seconds since 1970 when Silo stops accepting `url`; None when the link carries no expiry of its own.
    pub fn expires_at(url: &str) -> Option<i64> {
        let url = Url::parse(url.split('#').next().unwrap_or(url)).ok()?;
        let value = url.query_pairs().find(|(k, _)| k.eq_ignore_ascii_case("exp"))?.1;
        value.parse().ok()
    }

    pub fn without_mark(url: &str) -> String {
        url.split('#').next().unwrap_or(url).to_string()
    }
}

pub(crate) type SiloArtworkLinks = HashMap<SiloArtworkKind, String>;

const MAX_AT_ONCE: usize = 3;
const FETCH_SPACING_MS: i64 = 200;
const MAX_TITLES: usize = 512;
const FETCH_TIMEOUT_MS: u64 = 6_000;
const RETRY_AFTER_MS: i64 = 60_000;
const RENEW_BEFORE_MS: i64 = 5 * 60_000;
const KEEP_MS: i64 = 60 * 60_000;

#[derive(Clone)]
struct Entry {
    links: Option<SiloArtworkLinks>,
    until_ms: i64,
}

#[derive(Default)]
struct RefresherState {
    entries: HashMap<String, Entry>,
    locks: HashMap<String, Arc<tokio::sync::Mutex<()>>>,
    paused_until: HashMap<String, i64>,
}

/// Fresh Silo artwork links by title, fetched at most a few at a time and kept until shortly before they expire.
pub(crate) struct SiloArtworkRefresher {
    state: Mutex<RefresherState>,
    permits: tokio::sync::Semaphore,
    next_fetch_ms: Mutex<i64>,
}

impl Default for SiloArtworkRefresher {
    fn default() -> Self {
        Self { state: Default::default(), permits: tokio::sync::Semaphore::new(MAX_AT_ONCE), next_fetch_ms: Mutex::new(0) }
    }
}

impl SiloArtworkRefresher {
    /// A link to replace `stale` with, or None when there is no newer one.
    pub async fn fresh<F, Fut>(&self, mark: &SiloArtworkMark, stale: &str, fetch: F) -> Option<String>
    where
        F: FnOnce(SiloArtworkMark) -> Fut,
        Fut: Future<Output = ServerResult<SiloArtworkLinks>>,
    {
        let title = format!("{}|{}", mark.connection_id, mark.content_id);
        let title_lock = self.state.lock().locks.entry(title.clone()).or_default().clone();
        let entry = {
            let _held = title_lock.lock().await;
            let kept = self.state.lock().entries.get(&title).filter(|e| now_millis() < e.until_ms).cloned();
            match kept {
                Some(entry) => entry,
                None => {
                    let loaded = self.load(mark, fetch).await;
                    self.state.lock().entries.insert(title, loaded.clone());
                    loaded
                }
            }
        };
        let fresh = entry.links?.remove(&mark.kind)?;
        Some(fresh).filter(|f| *f != SiloArtworkLink::without_mark(stale))
    }

    /// Silo allows about 20 calls a second per user, shared with browsing and playback: a few lookups at a time.
    async fn load<F, Fut>(&self, mark: &SiloArtworkMark, fetch: F) -> Entry
    where
        F: FnOnce(SiloArtworkMark) -> Fut,
        Fut: Future<Output = ServerResult<SiloArtworkLinks>>,
    {
        {
            let mut state = self.state.lock();
            if state.entries.len() >= MAX_TITLES {
                state.entries.clear();
                state.locks.clear();
            }
            if let Some(until) = state.paused_until.get(&mark.connection_id).copied() {
                if now_millis() < until {
                    return Entry { links: None, until_ms: until };
                }
            }
        }
        let mut unreachable = true;
        let attempt = async {
            let _permit = self.permits.acquire().await.ok();
            self.await_slot().await;
            fetch(mark.clone()).await
        };
        let links = match tokio::time::timeout(Duration::from_millis(FETCH_TIMEOUT_MS), attempt).await {
            Ok(Ok(links)) => Some(links),
            Ok(Err(error)) => {
                unreachable = is_outage(&error);
                log::line(
                    "SiloArtwork",
                    &format!("Fresh Silo artwork failed: {} {}", error.failure.name(), error.silo_code.as_deref().unwrap_or("")),
                );
                None
            }
            Err(_) => None,
        };
        let Some(links) = links else {
            let until = now_millis() + RETRY_AFTER_MS;
            if unreachable {
                self.state.lock().paused_until.insert(mark.connection_id.clone(), until);
            }
            return Entry { links: None, until_ms: until };
        };
        let expiry = links.values().filter_map(|l| SiloArtworkLink::expires_at(l)).min();
        let now = now_millis();
        let until = expiry.map(|e| e.saturating_mul(1_000) - RENEW_BEFORE_MS).unwrap_or(now + KEEP_MS);
        Entry { links: Some(links), until_ms: until.clamp(now + RETRY_AFTER_MS, now + KEEP_MS) }
    }

    async fn await_slot(&self) {
        let wait = {
            let mut next = self.next_fetch_ms.lock();
            let now = now_millis();
            let start = now.max(*next);
            *next = start + FETCH_SPACING_MS;
            start - now
        };
        if wait > 0 {
            tokio::time::sleep(Duration::from_millis(wait as u64)).await;
        }
    }
}

fn is_outage(error: &ServerException) -> bool {
    error.failure == ServerFailure::Unreachable || error.silo_code.as_deref() == Some("rate_limited")
}

/// Kotlin `object SiloScreenArtwork` (used by the /silo-art route).
#[derive(Clone, Copy, Debug, Default)]
pub struct SiloScreenArtwork;

impl SiloScreenArtwork {
    pub fn is_expired(url: &str) -> bool {
        SiloArtworkLink::parse(url).is_some()
            && SiloArtworkLink::expires_at(url).is_some_and(|at| at <= now_millis() / 1_000 + 60)
    }

    /// A current link to the same picture, or `url` itself when the server gives none.
    pub async fn fresh_link(core: &crate::core::Core, url: &str) -> String {
        let Some(mark) = SiloArtworkLink::parse(url) else { return url.to_string() };
        let app = core.app();
        let provider = app.servers.silo_provider.clone();
        let repository = &app.servers.server_repository;
        let fresh = provider
            .artwork
            .fresh(&mark, url, |mark| {
                let provider = provider.clone();
                async move {
                    let content_id = mark.content_id.clone();
                    repository
                        .call(&mark.connection_id, move |_, session| {
                            let provider = provider.clone();
                            let content_id = content_id.clone();
                            async move { provider.fresh_artwork(&session, &content_id).await }
                        })
                        .await
                }
            })
            .await;
        SiloArtworkLink::without_mark(fresh.as_deref().unwrap_or(url))
    }
}
