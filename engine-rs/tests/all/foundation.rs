//! End-to-end checks of the foundation: the bridge protocol over real sockets and the server client
//! against a local fake server. Nothing here leaves 127.0.0.1.

use futures::StreamExt;
use nuvio_engine::bridge::{Bridge, BridgeError, MethodOptions};
use nuvio_engine::core::{Core, SupabaseError};
use nuvio_engine::testing::{fake_session_json, test_app, FakeServer};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

async fn rpc(port: u16, token: &str, body: Value) -> (u16, Value) {
    let response = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{port}/rpc"))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap())
}

fn sample_bridge() -> Bridge {
    let bridge = Bridge::new();
    bridge.register("echo.say", MethodOptions::SERIAL, |params, context| async move {
        Ok(json!({ "said": params.str("text")?, "id": context.id }))
    });
    bridge.register("echo.fail", MethodOptions::SERIAL, |_, _| async move { Err::<Value, _>(BridgeError::new("ALREADY_CONNECTED", "nope")) });
    bridge.register("echo.panic", MethodOptions::CONCURRENT, |_, _| async move { panic!("boom") });
    bridge.register("session.snapshot", MethodOptions::SERIAL.epoch_optional().answer_when_stale(), |_, _| async move { Ok(json!({ "status": "signedOut" })) });
    let switching = bridge.clone();
    bridge.register("profiles.select", MethodOptions::SERIAL.epoch_changing(), move |_, _| {
        let bridge = switching.clone();
        async move {
            bridge.bump_epoch();
            Ok(json!({}))
        }
    });
    let slow = bridge.clone();
    bridge.register("slow.read", MethodOptions::CONCURRENT, move |_, _| {
        let bridge = slow.clone();
        async move {
            bridge.bump_epoch();
            Ok(json!({}))
        }
    });
    bridge.register_snapshot("session", || async { Some(json!({ "status": "signedOut" })) });
    bridge
}

#[tokio::test]
async fn rpc_follows_the_kotlin_protocol() {
    let bridge = sample_bridge();
    let port = bridge.start(TOKEN).await.unwrap();

    let (status, body) = rpc(port, "wrong", json!({})).await;
    assert_eq!((status, body["error"]["code"].as_str()), (401, Some("unauthorized")));
    assert_eq!(body["id"], "");

    let (status, body) = rpc(port, TOKEN, json!({ "id": "1", "method": "echo.say", "params": { "text": "hi" }, "epoch": 1 })).await;
    assert_eq!(status, 200);
    assert_eq!(body, json!({ "id": "1", "epoch": 1, "result": { "said": "hi", "id": "1" } }));

    let (status, body) = rpc(port, TOKEN, json!({ "id": "2", "method": "echo.say", "params": {} })).await;
    assert_eq!((status, body["error"]["message"].as_str()), (400, Some("epoch is required for this method")));
    let (status, body) = rpc(port, TOKEN, json!({ "id": "2", "method": "echo.say", "epoch": 1 })).await;
    assert_eq!((status, body["error"]["message"].as_str()), (400, Some("params must be a JSON object")));
    let (status, _) = rpc(port, TOKEN, json!({ "id": "x".repeat(129), "method": "echo.say", "params": {}, "epoch": 1 })).await;
    assert_eq!(status, 400);
    let (status, body) = rpc(port, TOKEN, json!({ "id": "3", "method": "echo.say", "params": {}, "epoch": 7 })).await;
    assert_eq!((status, body["error"]["code"].as_str()), (409, Some("stale_epoch")));

    let (status, body) = rpc(port, TOKEN, json!({ "id": "4", "method": "echo.say", "params": {}, "epoch": 1 })).await;
    assert_eq!((status, body["error"]["code"].as_str(), body["error"]["message"].as_str()), (200, Some("operation_failed"), Some("text is required")));
    let (status, body) = rpc(port, TOKEN, json!({ "id": "5", "method": "echo.fail", "params": {}, "epoch": 1 })).await;
    assert_eq!((status, body["error"]["code"].as_str()), (200, Some("ALREADY_CONNECTED")));
    let (status, body) = rpc(port, TOKEN, json!({ "id": "6", "method": "nope.nothing", "params": {}, "epoch": 1 })).await;
    assert_eq!((status, body["error"]["code"].as_str()), (200, Some("operation_failed")));
    let (status, body) = rpc(port, TOKEN, json!({ "id": "7", "method": "echo.panic", "params": {}, "epoch": 1 })).await;
    assert_eq!((status, body["error"]["code"].as_str()), (200, Some("operation_failed")));

    let (status, body) = rpc(port, TOKEN, json!({ "id": "8", "method": "session.snapshot", "params": {} })).await;
    assert_eq!((status, body["epoch"].as_u64()), (200, Some(1)));
    // An epoch-changing call answers in the new epoch; any other call that outlives its epoch is stale.
    let (status, body) = rpc(port, TOKEN, json!({ "id": "9", "method": "profiles.select", "params": {}, "epoch": 1 })).await;
    assert_eq!((status, body["epoch"].as_u64()), (200, Some(2)));
    let (status, body) = rpc(port, TOKEN, json!({ "id": "10", "method": "slow.read", "params": {}, "epoch": 2 })).await;
    assert_eq!((status, body["error"]["code"].as_str(), body["epoch"].as_u64()), (409, Some("stale_epoch"), Some(3)));
    bridge.stop().await;
}

#[tokio::test]
async fn events_need_the_token_and_carry_epoch_and_revision() {
    let bridge = sample_bridge();
    let port = bridge.start(TOKEN).await.unwrap();
    let url = format!("ws://127.0.0.1:{port}/events");

    assert!(tokio_tungstenite::connect_async(url.clone().into_client_request().unwrap()).await.is_err());

    let mut request = url.into_client_request().unwrap();
    request.headers_mut().insert("authorization", format!("Bearer {TOKEN}").parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    macro_rules! next {
        () => {{
            let frame = tokio::time::timeout(std::time::Duration::from_secs(5), socket.next()).await.unwrap().unwrap().unwrap();
            serde_json::from_str::<Value>(frame.to_text().unwrap()).unwrap()
        }};
    }
    let first = next!();
    assert_eq!(first, json!({ "topic": "session", "epoch": 1, "revision": 1, "data": { "status": "signedOut" } }));
    // Field order is part of what the Kotlin engine sends.
    bridge.emit("library", json!({ "items": [] }));
    let stale_epoch = bridge.epoch();
    bridge.bump_epoch();
    bridge.emit_for_epoch("library", json!({ "old": true }), stale_epoch);
    bridge.emit("home", json!({ "rows": 1 }));
    let second = next!();
    assert_eq!((second["topic"].as_str(), second["epoch"].as_u64(), second["revision"].as_u64()), (Some("library"), Some(1), Some(2)));
    let third = next!();
    assert_eq!(third, json!({ "topic": "home", "epoch": 2, "revision": 3, "data": { "rows": 1 } }));
    bridge.stop().await;
}

#[tokio::test]
async fn server_client_signs_in_and_queries_a_fake_server() {
    let server = FakeServer::start(|request| match (request.method.as_str(), request.path.as_str()) {
        ("POST", "/auth/v1/token") if request.query == "grant_type=password" => {
            if request.json()["password"] == "right" {
                (200, fake_session_json("user-1", "a@example.test"))
            } else {
                (400, json!({ "error_code": "invalid_credentials", "msg": "Invalid login credentials" }))
            }
        }
        ("POST", "/auth/v1/token") => (200, fake_session_json("user-1b", "a@example.test")),
        ("GET", "/rest/v1/profiles") => (200, json!([{ "id": 1, "name": "Main" }])),
        ("POST", "/rest/v1/rpc/do_thing") => (200, json!({ "ok": true })),
        ("POST", "/functions/v1/hello") => (200, json!({ "hello": "world" })),
        ("POST", "/auth/v1/logout") => (204, Value::Null),
        _ => (404, json!({ "message": "not found" })),
    })
    .await;
    let app = test_app(Some(&server.url));
    let supabase = &app.core.supabase;

    let wrong = supabase.sign_in_with_password("a@example.test", "wrong").await.unwrap_err();
    assert!(matches!(&wrong, SupabaseError::Http { status: 400, code: Some(code), .. } if code == "invalid_credentials"));
    assert_eq!(wrong.to_string(), "Invalid login credentials");
    assert!(supabase.current_session().is_none());

    let session = supabase.sign_in_with_password("a@example.test", "right").await.unwrap();
    assert_eq!(session.user_id(), Some("user-1"));
    assert!(session.expires_at_millis().unwrap() > nuvio_engine::core::time::now_millis());
    assert_eq!(supabase.session().value().unwrap().email(), Some("a@example.test"));

    let rows = supabase.from("profiles").select("id,name").eq("user_id", "user-1").order("id", true).limit(5).execute().await.unwrap();
    assert_eq!(rows[0]["name"], "Main");
    let asked = server.requests().into_iter().find(|r| r.path == "/rest/v1/profiles").unwrap();
    assert_eq!(asked.header("apikey"), Some("test-key"));
    assert_eq!(asked.header("authorization"), Some("Bearer access-user-1"));
    assert_eq!(asked.query, "select=id%2Cname&user_id=eq.user-1&order=id.asc&limit=5");
    assert!(asked.header("user-agent").unwrap().starts_with("NuvioMobile/"));

    assert_eq!(supabase.rpc("do_thing", json!({ "a": 1 })).await.unwrap()["ok"], true);
    assert_eq!(supabase.invoke_function("hello", json!({})).await.unwrap()["hello"], "world");
    assert_eq!(supabase.refresh_session().await.unwrap().user_id(), Some("user-1b"));
    supabase.sign_out().await;
    assert!(supabase.current_session().is_none());

    // No server configured: a clear error, and never the official one.
    let offline = Core::for_tests(None);
    assert!(matches!(offline.supabase.from("profiles").select("*").execute().await, Err(SupabaseError::NotConfigured)));
}

#[test]
fn javascript_runtime_runs() {
    let runtime = rquickjs::Runtime::new().unwrap();
    let context = rquickjs::Context::full(&runtime).unwrap();
    let value: i32 = context.with(|ctx| ctx.eval("[1, 2, 3].map((n) => n * 2).reduce((a, b) => a + b)").unwrap());
    assert_eq!(value, 12);
}

#[tokio::test]
async fn areas_reach_each_other_through_core_app() {
    let app = test_app(None);
    assert!(std::sync::Arc::ptr_eq(&app, &app.core.app()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn title_pages_do_not_wait_behind_other_calls() {
    let app = test_app(None);
    let port = app.core.bridge.start(TOKEN).await.unwrap();
    // Stands in for a slow call that is holding the queue.
    let _queue = app.core.bridge.lock_calls().await;
    let epoch = app.core.bridge.epoch();
    for method in ["details.load", "details.extras", "details.person", "details.entity", "details.entity.page", "details.rating.snapshot"] {
        let call = rpc(port, TOKEN, json!({ "id": method, "method": method, "params": {}, "epoch": epoch }));
        let answered = tokio::time::timeout(std::time::Duration::from_secs(5), call).await;
        assert!(answered.is_ok(), "{method} waited for the queue");
    }
}
