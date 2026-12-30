//! Port of SiloClient.kt: requests to Silo's own API (`/api/v2`). Failures keep Silo's problem code, which the
//! sign-in and playback act on.

use std::sync::Arc;

use reqwest::Method;
use serde::Deserialize;

use crate::core::{config, Core};
use crate::servers::http_util::{build_url, send, ApiResponse};
use crate::servers::mediabrowser::server_failure_for;
use crate::servers::server_models::{ServerException, ServerFailure};
use crate::servers::server_provider::ServerResult;

const MAX_HEADER: usize = 64;
const PREFIX: &str = "Silo ";

/// A refused request: the HTTP status and Silo's problem code, when it sent one.
pub(crate) fn silo_problem(status: u16, code: Option<&str>) -> ServerException {
    let message = format!("{PREFIX}{status} {}", code.unwrap_or("")).trim().to_string();
    let mut error = ServerException::new(server_failure_for(status), Some(message));
    error.silo_code = code.map(str::to_string);
    error
}

/// The status an exception thrown for a Silo reply carries; None for any other failure.
pub(crate) fn silo_status(error: &ServerException) -> Option<u16> {
    error.message.strip_prefix(PREFIX)?.split(' ').next()?.parse().ok()
}

/// An RFC 9457 problem reply; Silo names the error in the last part of its type.
#[derive(Deserialize)]
struct ProblemWire {
    #[serde(default, rename = "type")]
    kind: Option<String>,
}

fn problem_from(response: &ApiResponse) -> ServerException {
    let code = serde_json::from_str::<ProblemWire>(&response.body)
        .ok()
        .and_then(|p| p.kind)
        .map(|k| k.rsplit('/').next().unwrap_or("").to_string())
        .filter(|k| !k.trim().is_empty());
    silo_problem(response.status, code.as_deref())
}

fn header_value(value: &str) -> String {
    value.chars().filter(|c| (' '..='~').contains(c)).collect()
}

pub(crate) struct SiloClient {
    core: Arc<Core>,
}

impl SiloClient {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub fn device_id(&self) -> String {
        self.core.app().account.sync_client_identity.current_client_id()
    }

    /// As Silo's own apps name their platform.
    pub fn platform(&self) -> &'static str {
        if cfg!(windows) {
            "windows"
        } else {
            "macos"
        }
    }

    pub fn form_factor(&self) -> &'static str {
        "desktop"
    }

    pub fn app_version(&self) -> &'static str {
        config::VERSION_NAME
    }

    /// The name the server shows for this device in its list of signed-in devices.
    pub fn device_name(&self) -> &'static str {
        if cfg!(windows) {
            "Nuvio on Windows"
        } else {
            "Nuvio on Mac"
        }
    }

    pub fn device_headers(&self) -> Vec<(&'static str, String)> {
        let id = self.device_id();
        vec![
            ("X-Device-ID", id.clone()),
            ("X-Silo-Device-Id", id),
            ("X-Client-Name", "Nuvio".into()),
            ("X-Client-Version", self.app_version().chars().take(MAX_HEADER).collect()),
        ]
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn execute(
        &self,
        method: Method,
        base_url: &str,
        path: &str,
        headers: &[(&'static str, String)],
        query: &[(&str, Option<String>)],
        body: Option<String>,
        allow_redirect: bool,
    ) -> ServerResult<ApiResponse> {
        let url = build_url(base_url, path, query).map_err(|_| ServerException::new(ServerFailure::NotFound, None))?;
        let mut all: Vec<(&str, String)> =
            vec![("Accept", "application/json".into()), ("User-Agent", header_value(self.device_name()))];
        all.extend(headers.iter().map(|(n, v)| (*n, header_value(v))));
        if body.is_some() {
            all.push(("Content-Type", "application/json".into()));
        }
        let response = send(&self.core, method, &url, &all, body).await?;
        if (200..300).contains(&response.status) || allow_redirect && (300..400).contains(&response.status) {
            return Ok(response);
        }
        Err(problem_from(&response))
    }
}
