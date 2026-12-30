//! Port of PlexClient.kt: requests to plex.tv and to Plex Media Server with the X-Plex-* headers both expect.

use std::sync::Arc;

use reqwest::Method;

use crate::core::{config, Core};
use crate::servers::http_util::build_url;
use crate::servers::mediabrowser::server_failure_for;
use crate::servers::server_models::{ServerException, ServerFailure};
use crate::servers::server_provider::ServerResult;

pub(crate) const PRODUCT: &str = "Nuvio";
pub(crate) const TOKEN_HEADER: &str = "X-Plex-Token";
const MAX_HEADER: usize = 64;
const MAX_BYTES: usize = 16 * 1024 * 1024;

pub(crate) struct PlexResponse {
    pub status: u16,
    pub body: String,
}

#[derive(Default)]
pub(crate) struct PlexRequest<'a> {
    pub token: Option<&'a str>,
    pub query: &'a [(&'a str, Option<String>)],
    pub extra_headers: &'a [(&'a str, String)],
    /// Ask for the first byte only; the body is never read.
    pub first_byte_only: bool,
    pub accepted: &'a [u16],
}

#[derive(Clone)]
pub(crate) struct PlexClient {
    core: Arc<Core>,
}

fn header_value(value: &str) -> String {
    value.chars().filter(|c| (' '..='~').contains(c)).collect()
}

impl PlexClient {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub fn client_id(&self) -> String {
        self.core.app().account.sync_client_identity.current_client_id()
    }

    pub fn headers(&self) -> Vec<(&'static str, String)> {
        let platform = if cfg!(windows) { "Windows" } else { "macOS" };
        vec![
            ("X-Plex-Product", PRODUCT.to_string()),
            ("X-Plex-Version", config::VERSION_NAME.chars().take(MAX_HEADER).collect()),
            ("X-Plex-Client-Identifier", self.client_id()),
            ("X-Plex-Platform", platform.to_string()),
            ("X-Plex-Device", platform.to_string()),
            ("X-Plex-Device-Name", format!("{PRODUCT} on {platform}")),
            ("X-Plex-Provides", "player".to_string()),
        ]
    }

    pub async fn execute(
        &self,
        method: Method,
        base_url: &str,
        path: &str,
        options: PlexRequest<'_>,
    ) -> ServerResult<PlexResponse> {
        let url = build_url(base_url, path, options.query)
            .map_err(|_| ServerException::new(ServerFailure::NotFound, None))?;
        let unreachable = || ServerException::new(ServerFailure::Unreachable, None);
        let mut request = self.core.http.raw().request(method, url).header("Accept", "application/json");
        for (name, value) in self.headers().iter().map(|(n, v)| (*n, v)).chain(options.extra_headers.iter().map(|(n, v)| (*n, v))) {
            request = request.header(name, header_value(value));
        }
        if let Some(token) = options.token {
            request = request.header(TOKEN_HEADER, header_value(token));
        }
        if options.first_byte_only {
            request = request.header("Range", "bytes=0-0");
        }
        let mut response = request.send().await.map_err(|_| unreachable())?;
        let status = response.status().as_u16();
        let mut bytes = Vec::new();
        if !options.first_byte_only {
            if response.content_length().is_some_and(|length| length > MAX_BYTES as u64) {
                return Err(unreachable());
            }
            while let Some(chunk) = response.chunk().await.map_err(|_| unreachable())? {
                if bytes.len() + chunk.len() > MAX_BYTES {
                    return Err(unreachable());
                }
                bytes.extend_from_slice(&chunk);
            }
        }
        if (200..300).contains(&status) || options.accepted.contains(&status) {
            return Ok(PlexResponse { status, body: String::from_utf8_lossy(&bytes).into_owned() });
        }
        Err(ServerException::new(server_failure_for(status), Some(format!("HTTP {status}"))))
    }
}
