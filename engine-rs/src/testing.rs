//! Test helpers every area uses. Nothing here can reach a real service or the user's data.

use std::sync::Arc;

use axum::body::Bytes;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use parking_lot::Mutex;
use serde_json::Value;

use crate::app::App;
use crate::core::Core;

/// One request a `FakeServer` received.
#[derive(Debug, Clone)]
pub struct Recorded {
    pub method: String,
    /// Path only, e.g. "/rest/v1/profiles".
    pub path: String,
    /// Raw query string ("" when none).
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Recorded {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

type Responder = Arc<dyn Fn(&Recorded) -> (u16, Value) + Send + Sync>;

/// A local HTTP server on 127.0.0.1 that answers with whatever the test's closure returns and
/// records every request. Use it as the Nuvio server (`Core::for_tests(Some(&server.url))`) or as
/// any add-on / third-party API.
pub struct FakeServer {
    /// "http://127.0.0.1:<port>" (no trailing slash).
    pub url: String,
    requests: Arc<Mutex<Vec<Recorded>>>,
    task: tokio::task::JoinHandle<()>,
}

impl FakeServer {
    /// `respond` gets each request and returns (status, JSON body). `Value::Null` sends an empty body;
    /// a `Value::String` is sent as plain text.
    pub async fn start(respond: impl Fn(&Recorded) -> (u16, Value) + Send + Sync + 'static) -> Self {
        let respond: Responder = Arc::new(respond);
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        let handler = move |method: Method, uri: Uri, headers: HeaderMap, body: Bytes| {
            let respond = respond.clone();
            let seen = seen.clone();
            async move {
                let recorded = Recorded {
                    method: method.to_string(),
                    path: uri.path().to_string(),
                    query: uri.query().unwrap_or("").to_string(),
                    headers: headers.iter().map(|(n, v)| (n.to_string(), v.to_str().unwrap_or("").to_string())).collect(),
                    body: body.to_vec(),
                };
                seen.lock().push(recorded.clone());
                let (status, body) = respond(&recorded);
                let status = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
                match body {
                    Value::Null => (status, [("content-type", "application/json")], String::new()),
                    Value::String(text) => (status, [("content-type", "text/plain; charset=utf-8")], text),
                    other => (status, [("content-type", "application/json")], other.to_string()),
                }
            }
        };
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.expect("bind fake server");
        let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let router = axum::Router::new().fallback(handler);
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Self { url, requests, task }
    }

    pub fn requests(&self) -> Vec<Recorded> {
        self.requests.lock().clone()
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// A complete App on throwaway storage with every area registered. `supabase_url` = a FakeServer's url, or None.
pub fn test_app(supabase_url: Option<&str>) -> Arc<App> {
    let app = App::new(Core::for_tests(supabase_url));
    app.register_all();
    app
}

/// A token answer like the auth server gives, for fake sign-ins.
pub fn fake_session_json(user_id: &str, email: &str) -> Value {
    serde_json::json!({
        "access_token": format!("access-{user_id}"),
        "refresh_token": format!("refresh-{user_id}"),
        "token_type": "bearer",
        "expires_in": 3600,
        "user": { "id": user_id, "email": email, "is_anonymous": false }
    })
}
