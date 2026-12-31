//! Port of desktop-bridge ServersBridge.kt: `servers.*` methods and the "servers" topic. Credentials stay in the
//! engine's profile-scoped server storage, never in snapshots.

use std::sync::Arc;

use serde_json::{json, Value};

use crate::app::App;
use crate::bridge::{Bridge, BridgeError, MethodOptions, Params};

use super::plex::PLEX_PROVIDER_ID;
use super::server_sign_in_bridge::{kids_active, ServerSignInBridge};
use super::silo::SILO_PROVIDER_ID;

const METHODS: [&str; 23] = [
    "servers.snapshot",
    "servers.connect",
    "servers.refresh",
    "servers.remove",
    "servers.setEnabled",
    "servers.setMetadata",
    "servers.setWatchState",
    "servers.setLibrary",
    "servers.signIn.start",
    "servers.signIn.cancel",
    "servers.signIn.acknowledge",
    "servers.signIn.openPage",
    "servers.signIn.plexMode",
    "servers.signIn.plexServer",
    "servers.signIn.plexUser",
    "servers.signIn.back",
    "servers.signIn.pin",
    "servers.signIn.siloAddress",
    "servers.signIn.siloNewCode",
    "servers.signIn.siloUseCode",
    "servers.signIn.siloUsePassword",
    "servers.signIn.siloPassword",
    "servers.signIn.siloProfile",
];

fn guided(provider_id: &str) -> bool {
    provider_id == PLEX_PROVIDER_ID || provider_id == SILO_PROVIDER_ID
}

/// Provider errors can include URLs or tokens. Only a fixed message leaves.
fn operation_failed() -> BridgeError {
    BridgeError::new(
        "SERVER_OPERATION_FAILED",
        "The server operation failed. Check the server address, connection and sign-in details.",
    )
}

/// Kotlin `ServersBridge.snapshot()`.
pub fn snapshot(app: &Arc<App>) -> Value {
    if kids_active(app) {
        return json!({ "cloudSync": false, "providers": [], "connections": [], "signIn": null });
    }
    app.servers.server_repository.ensure_loaded();
    let providers: Vec<Value> = app
        .servers
        .server_providers
        .registered
        .read()
        .iter()
        .map(|p| json!({ "id": p.id(), "name": p.display_name(), "guided": guided(p.id()) }))
        .collect();
    let connections: Vec<Value> = app
        .servers
        .server_repository
        .ui_state
        .value()
        .connections
        .iter()
        .map(|server| {
            json!({
                "id": server.id,
                "provider": server.provider_id,
                "name": server.name,
                "address": server.address,
                "username": server.user_name,
                "enabled": server.enabled,
                "useCatalogMetadata": server.use_catalog_metadata,
                "importWatchState": server.import_watch_state,
                "libraries": server.libraries.iter()
                    .map(|l| json!({ "id": l.id, "name": l.name, "selected": l.selected }))
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    // The official configuration has media server sync switched off (OfficialServerMode).
    json!({
        "cloudSync": false,
        "providers": providers,
        "connections": connections,
        "signIn": app.servers.server_sign_in_bridge.snapshot(app),
    })
}

async fn dispatch(app: &Arc<App>, method: &str, params: &Params) -> Result<(), BridgeError> {
    if ServerSignInBridge::handles(method) {
        return app.servers.server_sign_in_bridge.dispatch(app, method, params);
    }
    let text = |key: &str| params.opt_str(key).ok_or_else(operation_failed);
    let flag = |key: &str| params.bool(key);
    let repository = &app.servers.server_repository;
    match method {
        "servers.snapshot" => {}
        "servers.connect" => {
            let provider =
                app.servers.server_providers.for_id(Some(&text("provider")?)).ok_or_else(operation_failed)?;
            // Plex and Silo sign in through their own guided flows (servers.signIn.*), never with a password here.
            if guided(provider.id()) {
                return Err(operation_failed());
            }
            repository
                .connect_with_password(provider, &text("address")?, &text("username")?, &text("password")?)
                .await
                .map_err(|_| operation_failed())?;
        }
        "servers.refresh" => {
            repository.refresh_libraries(&text("id")?).await.map_err(|_| operation_failed())?;
        }
        "servers.remove" => {
            repository.remove(&text("id")?);
        }
        "servers.setEnabled" => {
            repository.set_enabled(&text("id")?, flag("enabled")?);
        }
        "servers.setMetadata" => {
            repository.set_catalog_metadata(&text("id")?, flag("enabled")?);
        }
        "servers.setWatchState" => {
            repository.set_import_watch_state(&text("id")?, flag("enabled")?);
        }
        "servers.setLibrary" => {
            repository.set_library_selected(&text("id")?, &text("libraryId")?, flag("selected")?);
        }
        _ => return Err(operation_failed()),
    }
    Ok(())
}

pub fn register(app: &Arc<App>, bridge: &Bridge) {
    for method in METHODS {
        let app = app.clone();
        bridge.register(method, MethodOptions::SERIAL, move |params, _context| {
            let app = app.clone();
            async move {
                if let Err(error) = dispatch(&app, method, &params).await {
                    // Kids refusals keep their own message; everything else gets the fixed one.
                    return Err(if kids_active(&app) { error } else { operation_failed() });
                }
                Ok(snapshot(&app))
            }
        });
    }
    let snapshot_app = app.clone();
    bridge.register_snapshot("servers", move || {
        let app = snapshot_app.clone();
        async move { Some(snapshot(&app)) }
    });
    // Sent again whenever the server list or the sign-in changes.
    let app = app.clone();
    let bridge = bridge.clone();
    let mut servers = app.servers.server_repository.ui_state.subscribe();
    let mut sign_in = app.servers.server_sign_in_bridge.revision();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                changed = servers.changed() => if changed.is_err() { break },
                changed = sign_in.changed() => if changed.is_err() { break },
            }
            bridge.emit("servers", snapshot(&app));
        }
    });
}

#[cfg(test)]
#[path = "servers_bridge_tests.rs"]
mod tests;
