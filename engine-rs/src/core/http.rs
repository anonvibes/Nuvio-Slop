//! The shared HTTP client for everything that is not the Nuvio server (add-ons, TMDB, debrid, ...).
//! Same behaviour as Kotlin `ApiHttpClient.desktop.kt`: redirects are NOT followed, request timeout
//! 30 s, connect timeout 15 s. The Nuvio server goes through `core.supabase` instead.

use std::time::Duration;

use serde_json::Value;

pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, thiserror::Error)]
pub enum HttpError {
    /// The server answered with a non-2xx status. `body` may hold add-on text: never log it.
    #[error("HTTP {status}")]
    Status { status: u16, body: String },
    #[error("network error: {0}")]
    Network(String),
    #[error("invalid response: {0}")]
    Decode(String),
}

impl From<reqwest::Error> for HttpError {
    fn from(error: reqwest::Error) -> Self {
        // reqwest's message can contain the URL; keep the kind only.
        let kind = if error.is_timeout() {
            "timeout"
        } else if error.is_connect() {
            "connect"
        } else if error.is_decode() {
            "decode"
        } else {
            "request"
        };
        HttpError::Network(kind.to_string())
    }
}

pub struct HttpResponse {
    pub status: u16,
    pub headers: reqwest::header::HeaderMap,
    pub body: bytes::Bytes,
}

impl HttpResponse {
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    pub fn json(&self) -> Result<Value, HttpError> {
        serde_json::from_slice(&self.body).map_err(|e| HttpError::Decode(e.to_string()))
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }
}

#[derive(Clone)]
pub struct HttpClient {
    client: reqwest::Client,
    following: reqwest::Client,
}

fn builder() -> reqwest::ClientBuilder {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder().timeout(REQUEST_TIMEOUT).connect_timeout(CONNECT_TIMEOUT).use_rustls_tls()
}

impl HttpClient {
    pub fn new() -> Self {
        Self::with_resolver(std::sync::Arc::new(super::network::dns::Ipv4FirstResolver::new(None)))
    }

    /// Names are looked up IPv4 first, over the DNS server chosen in settings (`DesktopDnsSettings`).
    pub fn with_resolver(resolver: std::sync::Arc<super::network::dns::Ipv4FirstResolver>) -> Self {
        Self {
            client: builder().dns_resolver(resolver.clone()).redirect(reqwest::redirect::Policy::none()).build().expect("http client"),
            following: builder().dns_resolver(resolver).redirect(reqwest::redirect::Policy::limited(20)).build().expect("http client"),
        }
    }

    /// The raw reqwest client (no redirects), for streaming, custom timeouts (`.timeout(..)` per request) or multipart.
    pub fn raw(&self) -> &reqwest::Client {
        &self.client
    }

    /// A client that does follow redirects, for the few Kotlin call sites that use a following client.
    pub fn raw_following(&self) -> &reqwest::Client {
        &self.following
    }

    /// Sends and reads the whole body. Any status is returned as Ok; only transport failures are Err.
    pub async fn send(&self, request: reqwest::RequestBuilder) -> Result<HttpResponse, HttpError> {
        let response = request.send().await?;
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let body = response.bytes().await?;
        Ok(HttpResponse { status, headers, body })
    }

    /// GET; any status is Ok.
    pub async fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpResponse, HttpError> {
        let mut request = self.client.get(url);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        self.send(request).await
    }

    /// GET expecting 2xx, body as text.
    pub async fn get_text(&self, url: &str, headers: &[(&str, &str)]) -> Result<String, HttpError> {
        let response = self.get(url, headers).await?;
        if !response.is_success() {
            return Err(HttpError::Status { status: response.status, body: response.text() });
        }
        Ok(response.text())
    }

    /// GET expecting 2xx, body as JSON.
    pub async fn get_json(&self, url: &str, headers: &[(&str, &str)]) -> Result<Value, HttpError> {
        let response = self.get(url, headers).await?;
        if !response.is_success() {
            return Err(HttpError::Status { status: response.status, body: response.text() });
        }
        response.json()
    }

    /// POST a JSON body; any status is Ok.
    pub async fn post_json(&self, url: &str, headers: &[(&str, &str)], body: &Value) -> Result<HttpResponse, HttpError> {
        let mut request = self.client.post(url).json(body);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        self.send(request).await
    }
}

impl Default for HttpClient {
    fn default() -> Self {
        Self::new()
    }
}
