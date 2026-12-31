//! Port of PlexAccountClientTest.kt. plex.tv is a FakeServer on 127.0.0.1.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{json, Value};

use super::*;
use crate::app::App;
use crate::testing::{test_app, FakeServer, Recorded};

const START: i64 = 1_000_000;

struct Plex {
    app: Arc<App>,
    plex: PlexAccountClient,
    http: FakeServer,
}

async fn account(route: impl Fn(&Recorded) -> (u16, Value) + Send + Sync + 'static) -> Plex {
    let http = FakeServer::start(route).await;
    let app = test_app(None);
    let mut plex = PlexAccountClient::new(app.core.clone());
    plex.base_url = http.url.clone();
    plex.clients_url = http.url.clone();
    *plex.test_now.lock() = Some(START);
    Plex { app, plex, http }
}

async fn silent() -> Plex {
    account(|request| panic!("No request expected: {}", request.path)).await
}

fn params(text: &str) -> std::collections::HashMap<String, String> {
    url::form_urlencoded::parse(text.as_bytes()).into_owned().collect()
}

fn owner() -> PlexAccount {
    PlexAccount { token: "account-token".into(), id: "1".into(), uuid: "uuid-owner".into(), name: "Paul".into() }
}

fn address(uri: &str, local: bool, relay: bool) -> PlexAddress {
    PlexAddress { uri: uri.into(), local, relay }
}

fn server_with(addresses: Vec<PlexAddress>) -> PlexServer {
    PlexServer {
        machine_id: "m1".into(),
        name: "Home".into(),
        owned: true,
        access_token: "token".into(),
        addresses,
        reach: PlexReach::Offline,
        address: None,
    }
}

fn server() -> PlexServer {
    server_with(vec![
        address("https://203-0-113-5.abc.plex.direct:32400", false, false),
        address("http://192.168.1.20:32400", true, false),
        address("https://relay.plex.direct:8443", false, true),
        address("http://203.0.113.5:32400", false, false),
    ])
}

/// Answers as `machine` at every address holding `part`.
async fn reach_where(p: &Plex, part: &'static str, machine: &'static str) -> PlexServer {
    p.plex
        .reach(&server(), move |address| async move { address.contains(part).then(|| machine.to_string()) })
        .await
}

#[tokio::test]
async fn starts_a_code_and_waits_until_it_is_linked() {
    let linked = Arc::new(AtomicBool::new(false));
    let flag = linked.clone();
    let p = account(move |request| match request.method.as_str() {
        "POST" => (201, json!({ "id": 42, "code": "ABCD", "expiresIn": 900 })),
        _ if flag.load(Ordering::SeqCst) => (200, json!({ "id": 42, "code": "ABCD", "authToken": "account-token" })),
        _ => (200, json!({ "id": 42, "code": "ABCD" })),
    })
    .await;

    let pin = p.plex.start_pin(false).await.unwrap();
    assert_eq!(pin.code, "ABCD");
    assert_eq!(pin.expires_at_ms, START + 900_000);
    assert_eq!(p.plex.check_pin(&pin).await.unwrap(), PlexPinStatus::Waiting);
    linked.store(true, Ordering::SeqCst);
    assert_eq!(
        p.plex.check_pin(&pin).await.unwrap(),
        PlexPinStatus::Linked { account_token: "account-token".into() }
    );
    let start = p.http.requests().remove(0);
    assert_eq!(params(&start.query).get("strong").map(String::as_str), Some("false"));
    assert_eq!(start.header("X-Plex-Product"), Some("Nuvio"));
    let device = p.app.account.sync_client_identity.current_client_id();
    assert_eq!(start.header("X-Plex-Client-Identifier"), Some(device.as_str()));
}

#[tokio::test]
async fn the_browser_sign_in_page_carries_the_code_and_this_device() {
    let p = account(|_| (201, json!({ "id": 42, "code": "long-code-123", "expiresIn": 1800 }))).await;

    let pin = p.plex.start_pin(true).await.unwrap();
    let page = p.plex.auth_page(&pin);

    let requests = p.http.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(params(&requests[0].query).get("strong").map(String::as_str), Some("true"));
    assert!(pin.strong);
    assert!(page.starts_with("https://app.plex.tv/auth#?"), "{page}");
    let fragment = params(page.split_once("#?").unwrap().1);
    assert_eq!(fragment["clientID"], p.app.account.sync_client_identity.current_client_id());
    assert_eq!(fragment["code"], "long-code-123");
    assert_eq!(fragment["context[device][product]"], "Nuvio");
}

#[tokio::test]
async fn a_missing_code_counts_as_waiting_until_it_runs_out() {
    let p = account(|_| (404, Value::Null)).await;
    let pin = PlexPin { id: 42, code: "ABCD".into(), expires_at_ms: START + 1_000, strong: false };

    assert_eq!(p.plex.check_pin(&pin).await.unwrap(), PlexPinStatus::Waiting);
    *p.plex.test_now.lock() = Some(START + 2_000);
    assert_eq!(p.plex.check_pin(&pin).await.unwrap(), PlexPinStatus::Expired);
}

#[tokio::test]
async fn lists_servers_with_the_token_each_one_takes() {
    let p = account(|_| {
        (200, json!([
            { "name": "Home", "provides": "server", "clientIdentifier": "m1", "owned": true, "connections": [
                { "address": "192.168.1.20", "port": 32400, "uri": "https://192-168-1-20.abc.plex.direct:32400", "local": true },
                { "address": "203.0.113.5", "port": 32400, "uri": "https://203-0-113-5.abc.plex.direct:32400", "local": false },
            ] },
            { "name": "Friend", "provides": "server", "clientIdentifier": "m2", "owned": false, "accessToken": "friend-token", "connections": [] },
            { "name": "No token", "provides": "server", "clientIdentifier": "m3", "owned": false, "connections": [] },
            { "name": "Phone", "provides": "player", "clientIdentifier": "p1", "owned": true },
        ]))
    })
    .await;

    let servers = p.plex.servers("account-token").await.unwrap();

    assert_eq!(servers.iter().map(|s| s.machine_id.as_str()).collect::<Vec<_>>(), ["m1", "m2"]);
    assert_eq!(servers.iter().map(|s| s.access_token.as_str()).collect::<Vec<_>>(), ["account-token", "friend-token"]);
    assert_eq!(
        servers[0].addresses.iter().map(|a| a.uri.as_str()).collect::<Vec<_>>(),
        [
            "https://192-168-1-20.abc.plex.direct:32400",
            "http://192.168.1.20:32400",
            "https://203-0-113-5.abc.plex.direct:32400",
        ]
    );
}

#[tokio::test]
async fn an_account_without_plex_home_is_its_only_user() {
    let p = account(|_| (404, Value::Null)).await;

    let users = p.plex.home_users(&owner()).await.unwrap();

    assert_eq!(users.iter().map(|u| u.uuid.as_str()).collect::<Vec<_>>(), ["uuid-owner"]);
    assert!(users[0].admin);
}

#[tokio::test]
async fn a_wrong_pin_gives_no_user() {
    let p = account(|_| (403, Value::Null)).await;
    let kid = PlexHomeUser {
        id: "2".into(),
        uuid: "uuid-kid".into(),
        name: "Kid".into(),
        has_pin: true,
        admin: false,
        restricted: true,
    };

    assert_eq!(p.plex.switch_user(&owner(), &kid, Some("1234")).await.unwrap(), None);
    let requests = p.http.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(params(&requests[0].query).get("pin").map(String::as_str), Some("1234"));
}

#[tokio::test]
async fn the_owner_without_pin_needs_no_switch() {
    let p = silent().await;
    let this = PlexHomeUser {
        id: "1".into(),
        uuid: "uuid-owner".into(),
        name: "Paul".into(),
        has_pin: false,
        admin: true,
        restricted: false,
    };

    assert_eq!(p.plex.switch_user(&owner(), &this, None).await.unwrap(), Some(owner()));
    assert!(p.http.requests().is_empty());
}

#[tokio::test]
async fn prefers_the_internet_then_the_home_network_then_relay() {
    let p = silent().await;

    let both = reach_where(&p, "", "m1").await;
    let home_only = reach_where(&p, "192.168", "m1").await;
    let relay = reach_where(&p, "relay", "m1").await;
    let offline = reach_where(&p, "", "another-server").await;

    assert_eq!(
        (both.reach, both.address.as_deref()),
        (PlexReach::Remote, Some("https://203-0-113-5.abc.plex.direct:32400"))
    );
    assert_eq!((home_only.reach, home_only.address.as_deref()), (PlexReach::Local, Some("http://192.168.1.20:32400")));
    assert_eq!(relay.reach, PlexReach::Relay);
    assert_eq!((offline.reach, offline.address.as_deref()), (PlexReach::Offline, None));
}

#[tokio::test]
async fn never_uses_an_unencrypted_address_away_from_home() {
    let p = silent().await;
    let tried = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = tried.clone();

    p.plex
        .reach(&server(), move |address| {
            seen.lock().push(address);
            async { None }
        })
        .await;

    assert!(!tried.lock().iter().any(|a| a == "http://203.0.113.5:32400"));
}

#[tokio::test]
async fn dead_addresses_do_not_use_up_the_time_of_the_others() {
    let p = silent().await;
    let mut addresses: Vec<PlexAddress> =
        (0..8).map(|i| address(&format!("https://10-0-0-{i}.abc.plex.direct:32400"), true, false)).collect();
    addresses.push(address("https://203-0-113-5.abc.plex.direct:32400", false, false));

    let reached = p
        .plex
        .reach(&server_with(addresses), |address| async move {
            if address.contains("10-0-0") {
                std::future::pending::<()>().await;
            }
            Some("m1".to_string())
        })
        .await;

    assert_eq!(reached.address.as_deref(), Some("https://203-0-113-5.abc.plex.direct:32400"));
}
