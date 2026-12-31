//! Port of desktop-bridge PlexArtProxy.kt. Plex pictures need the server token, which the app's links do not carry,
//! and Silo's signed picture links run out after a few hours. The screens get an address on this backend instead, and
//! it is turned back into the plain link when they send it here, so neither the token nor this run's address is saved
//! or synced. Supporter profile backgrounds need the signed-in account to download, so they are served the same way.
//!
//! The bridge must run `for_screens` on every result and event and `from_screens` on every request's params.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::Query;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::Value;

use crate::app::App;
use crate::bridge::Bridge;

use super::http_util::{decode, encode_parameter};
use super::plex::PlexArtwork;
use super::silo::SiloScreenArtwork;

/// Kotlin `ProfilesBridge.PROFILE_BACKGROUND_LINK`.
const PROFILE_BACKGROUND_LINK: &str = "nuvio-profile-background:";
const CACHE: &str = "private, max-age=86400";

pub struct PlexArtProxy {
    key: String,
}

impl Default for PlexArtProxy {
    fn default() -> Self {
        Self { key: uuid::Uuid::new_v4().to_string() }
    }
}

impl PlexArtProxy {
    fn prefixes(&self, port: u16) -> [String; 3] {
        let base = format!("http://127.0.0.1:{port}");
        [
            format!("{base}/plex-art?key={}&url=", self.key),
            format!("{base}/silo-art?key={}&url=", self.key),
            format!("{base}/profile-background?key={}&link=", self.key),
        ]
    }

    /// Every Plex, expired Silo and profile background link inside `value`, pointed at the local proxy.
    pub fn for_screens(&self, port: u16, value: Value) -> Value {
        let [plex, silo, background] = self.prefixes(port);
        map_strings(value, &|text| {
            let prefix = if PlexArtwork::needs_token(text) {
                &plex
            } else if SiloScreenArtwork::is_expired(text) {
                &silo
            } else if text.starts_with(PROFILE_BACKGROUND_LINK) {
                &background
            } else {
                return None;
            };
            Some(format!("{prefix}{}", encode_parameter(text)))
        })
    }

    pub fn from_screens(&self, port: u16, value: Value) -> Value {
        let prefixes = self.prefixes(port);
        map_strings(value, &|text| prefixes.iter().find_map(|p| text.strip_prefix(p.as_str())).map(decode))
    }
}

fn map_strings(value: Value, transform: &dyn Fn(&str) -> Option<String>) -> Value {
    match value {
        Value::Object(map) => Value::Object(map.into_iter().map(|(k, v)| (k, map_strings(v, transform))).collect()),
        Value::Array(list) => Value::Array(list.into_iter().map(|v| map_strings(v, transform)).collect()),
        Value::String(text) => Value::String(transform(&text).unwrap_or(text)),
        other => other,
    }
}

type Params = Query<HashMap<String, String>>;

fn keyed(app: &App, params: &HashMap<String, String>) -> bool {
    params.get("key") == Some(&app.servers.plex_art_proxy.key)
}

async fn serve_plex(app: Arc<App>, client: reqwest::Client, Query(params): Params) -> Response {
    if !keyed(&app, &params) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(target) = params.get("url").and_then(|u| PlexArtwork::signed_url(&app.core, u)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(response) = client.get(target).timeout(Duration::from_secs(30)).send().await else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    let kind = response.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    if response.status().as_u16() != 200 || !kind.to_ascii_lowercase().starts_with("image/") {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    let Ok(bytes) = response.bytes().await else { return StatusCode::BAD_GATEWAY.into_response() };
    (
        [
            (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*".to_string()),
            (header::CACHE_CONTROL, CACHE.to_string()),
            (header::CONTENT_TYPE, kind),
        ],
        bytes,
    )
        .into_response()
}

/// Sends the screen on to a fresh Silo link, or to the old one when there is none.
async fn serve_silo(app: Arc<App>, Query(params): Params) -> Response {
    if !keyed(&app, &params) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(stale) = params.get("url").filter(|u| SiloScreenArtwork::is_expired(u)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let fresh = SiloScreenArtwork::fresh_link(&app.core, stale).await;
    (StatusCode::FOUND, [(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*".to_string()), (header::LOCATION, fresh)])
        .into_response()
}

async fn serve_profile_background(app: Arc<App>, Query(params): Params) -> Response {
    if !keyed(&app, &params) {
        return StatusCode::FORBIDDEN.into_response();
    }
    // The link is "<prefix><version>:<id>"; the version only makes a changed picture a new address.
    let id = params.get("link").map(|link| {
        let rest = link.strip_prefix(PROFILE_BACKGROUND_LINK).unwrap_or(link);
        rest.split_once(':').map(|(_, id)| id).unwrap_or(rest).to_string()
    });
    let repository = &app.account.profile_background_repository;
    let mut path = id.as_deref().and_then(|id| repository.local_background_path(id));
    if let (None, Some(id)) = (&path, id.as_deref()) {
        // Not saved yet (the preload is still running, or failed): fetch what is missing.
        repository.refresh(false).await;
        path = repository.local_background_path(id);
    }
    let bytes = match path {
        Some(path) => tokio::fs::read(path).await.ok(),
        None => None,
    };
    let Some(bytes) = bytes else { return StatusCode::NOT_FOUND.into_response() };
    // The web view goes by the bytes, not this label.
    ([(header::CACHE_CONTROL, CACHE), (header::CONTENT_TYPE, "image/png")], bytes).into_response()
}

pub fn routes(app: &Arc<App>) -> axum::Router {
    // No referrer: a redirect to another host must never see the address that carries the token.
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .referer(false)
        .build()
        .unwrap_or_default();
    let (plex_app, silo_app, background_app) = (app.clone(), app.clone(), app.clone());
    axum::Router::new()
        .route("/plex-art", get(move |query: Params| serve_plex(plex_app.clone(), client.clone(), query)))
        .route("/silo-art", get(move |query: Params| serve_silo(silo_app.clone(), query)))
        .route(
            "/profile-background",
            get(move |query: Params| serve_profile_background(background_app.clone(), query)),
        )
}

pub fn register(app: &Arc<App>, bridge: &Bridge) {
    bridge.add_routes(routes(app));
}

/// Port of PlexArtProxyTest.
#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn screens_get_local_addresses_and_send_the_plain_links_back() {
        let proxy = PlexArtProxy::default();
        let plex = "http://192.168.1.20:32400/photo/:/transcode?width=400&url=%2Fa%2Fthumb#nuvio-plex=c1";
        let original = json!({
            "poster": plex,
            "background": "https://image.tmdb.org/a.jpg",
            "year": 2001,
            "more": [plex],
            "profile": "nuvio-profile-background:3:aurora",
            "expired": "https://silo.example/a.jpg?exp=1#nuvio-silo=c1.movie-1.poster",
            "current": "https://silo.example/b.jpg?exp=99999999999#nuvio-silo=c1.movie-2.poster",
        });
        let shown = proxy.for_screens(4321, original.clone());
        let starts = |key: &str, route: &str| {
            shown[key].as_str().is_some_and(|v| v.starts_with(&format!("http://127.0.0.1:4321/{route}?key=")))
        };
        assert!(starts("poster", "plex-art"));
        assert!(starts("profile", "profile-background"));
        assert!(starts("expired", "silo-art"));
        assert_eq!(shown["background"], original["background"]);
        assert_eq!(shown["current"], original["current"]);
        assert_eq!(proxy.from_screens(4321, shown), original);
    }
}
