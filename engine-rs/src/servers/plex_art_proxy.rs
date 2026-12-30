//! Port of desktop-bridge PlexArtProxy.kt: the `/plex-art` (and `/silo-art`) routes and the rewriting of results/events
//! so screens load server artwork through the local port instead of seeing tokens.

use std::sync::Arc;

use serde_json::Value;

use crate::app::App;
use crate::bridge::Bridge;

pub struct PlexArtProxy {
    pub port: u16,
}

impl PlexArtProxy {
    pub fn new(port: u16) -> Self {
        Self { port }
    }

    /// Rewrites every Plex/Silo artwork link inside `value` to the local proxy address.
    pub fn rewrite(&self, value: Value) -> Value {
        todo!("{}", value.is_null())
    }

    pub fn proxied_url(&self, link: &str) -> String {
        todo!("{}", link.len())
    }
}

pub fn routes(app: &Arc<App>) -> axum::Router {
    let _ = app;
    todo!()
}

pub fn register(app: &Arc<App>, bridge: &Bridge) {
    let _ = (app, bridge);
}
