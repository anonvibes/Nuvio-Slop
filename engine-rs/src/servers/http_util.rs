//! What the server clients share: requests with a bounded body, URL building and escaping.

use std::sync::Arc;

use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use reqwest::Method;
use serde_json::{json, Value};
use url::Url;

use crate::content::{MetaDetails, MetaPerson, MetaVideo};
use crate::core::Core;
use crate::home::MetaPreview;

use super::server_models::{ServerException, ServerFailure};
use super::server_provider::ServerResult;

const MAX_BYTES: usize = 16 * 1024 * 1024;

/// Ktor `encodeURLParameter`: everything but letters, digits and `-._~`.
const PARAMETER: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');
/// Ktor `encodeURLPathPart`.
const PATH_PART: &AsciiSet = &PARAMETER
    .remove(b'!')
    .remove(b'$')
    .remove(b'&')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')')
    .remove(b'*')
    .remove(b'+')
    .remove(b',')
    .remove(b';')
    .remove(b'=')
    .remove(b':')
    .remove(b'@');

pub(crate) fn encode_parameter(value: &str) -> String {
    utf8_percent_encode(value, PARAMETER).to_string()
}

pub(crate) fn path_segment(value: &str) -> String {
    utf8_percent_encode(value, PATH_PART).to_string()
}

pub(crate) fn decode(value: &str) -> String {
    percent_decode_str(value).decode_utf8_lossy().into_owned()
}

pub(crate) fn query_value<'a>(url: &'a str, name: &str) -> Option<&'a str> {
    let query = url.split_once('?').map(|(_, q)| q).unwrap_or("");
    query
        .split('&')
        .find(|part| part.split('=').next().unwrap_or("").eq_ignore_ascii_case(name))
        .map(|part| part.split_once('=').map(|(_, v)| v).unwrap_or(""))
}

/// Printable ASCII only, for a request header.
pub(crate) fn header_value(value: &str) -> String {
    value.chars().filter(|c| (' '..='~').contains(c)).collect()
}

/// One decimal, as Kotlin shows it (7.0 stays "7.0").
pub(crate) fn format_rating(value: f64) -> String {
    format!("{:?}", (value * 10.0).round() / 10.0)
}

/// An http(s) address with a host, or None.
pub(crate) fn web_url(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    matches!(url.scheme(), "http" | "https").then_some(url)
}

/// `scheme://host[:port]` of a parsed address.
pub(crate) fn origin(url: &Url) -> String {
    let host = url.host_str().unwrap_or("");
    match url.port() {
        Some(port) => format!("{}://{host}:{port}", url.scheme()),
        None => format!("{}://{host}", url.scheme()),
    }
}

/// Kotlin `buildUrl`: `path` (already escaped) under the base address's own path, with `query`.
pub(crate) fn build_url(base_url: &str, path: &str, query: &[(&str, Option<String>)]) -> ServerResult<String> {
    let base = web_url(base_url).ok_or_else(|| ServerException::new(ServerFailure::Failed, None))?;
    let mut text = format!("{}{}{path}", origin(&base), base.path().trim_end_matches('/'));
    let pairs: Vec<(&str, &String)> = query.iter().filter_map(|(k, v)| v.as_ref().map(|v| (*k, v))).collect();
    if !pairs.is_empty() {
        let mut serializer = url::form_urlencoded::Serializer::new(String::new());
        for (key, value) in pairs {
            serializer.append_pair(key, value);
        }
        text.push('?');
        text.push_str(&serializer.finish());
    }
    Ok(text)
}

pub(crate) struct ApiResponse {
    pub status: u16,
    pub body: String,
    pub location: Option<String>,
}

/// Sends one request. No redirects are followed; any transport trouble is UNREACHABLE.
pub(crate) async fn send(
    core: &Arc<Core>,
    method: Method,
    url: &str,
    headers: &[(&str, String)],
    body: Option<String>,
) -> ServerResult<ApiResponse> {
    let unreachable = || ServerException::new(ServerFailure::Unreachable, None);
    let mut request = core.http.raw().request(method, url);
    for (name, value) in headers {
        request = request.header(*name, value);
    }
    if let Some(body) = body {
        request = request.body(body);
    }
    let response = request.send().await.map_err(|_| unreachable())?;
    let status = response.status().as_u16();
    let location = response.headers().get("location").and_then(|v| v.to_str().ok()).map(str::to_string);
    let body = read_bounded(response).await?;
    Ok(ApiResponse { status, body, location })
}

/// The body as text; one over the size limit, or cut off, is UNREACHABLE.
pub(crate) async fn read_bounded(mut response: reqwest::Response) -> ServerResult<String> {
    let unreachable = || ServerException::new(ServerFailure::Unreachable, None);
    if response.content_length().is_some_and(|length| length > MAX_BYTES as u64) {
        return Err(unreachable());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| unreachable())? {
        if bytes.len() + chunk.len() > MAX_BYTES {
            return Err(unreachable());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// A body that doesn't have the expected shape is a plain failure.
pub(crate) fn parse<T: serde::de::DeserializeOwned>(body: &str) -> ServerResult<T> {
    serde_json::from_str(body).map_err(|_| ServerException::new(ServerFailure::Failed, Some("Unexpected answer".into())))
}

fn blank<T: serde::de::DeserializeOwned>(value: Value) -> ServerResult<T> {
    serde_json::from_value(value).map_err(|_| ServerException::new(ServerFailure::Failed, None))
}

/// The screen models with every optional field left at its default.
pub(crate) fn new_preview(id: String, kind: &str, name: String) -> ServerResult<MetaPreview> {
    blank(json!({ "id": id, "type": kind, "name": name }))
}

pub(crate) fn new_details(id: String, kind: &str, name: String) -> ServerResult<MetaDetails> {
    blank(json!({ "id": id, "type": kind, "name": name }))
}

pub(crate) fn new_person(name: String) -> ServerResult<MetaPerson> {
    blank(json!({ "name": name }))
}

pub(crate) fn new_video(id: String, title: String) -> ServerResult<MetaVideo> {
    blank(json!({ "id": id, "title": title }))
}
