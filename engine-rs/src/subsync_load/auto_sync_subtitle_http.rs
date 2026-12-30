//! AutoSyncSubtitleHttp.kt: subtitle download with a body cap, decoded via SubtitleCharsetDetector.
//! Dropping the future cancels the network call.

use std::collections::HashMap;
use std::sync::Arc;

use super::{auto_sync_http_get, AutoSyncHttpBody, AutoSyncHttpClientKind, SubtitleCharsetDetector};
use crate::content::RawHttpResponse;
use crate::core::Core;

const READ_BUFFER_BYTES: usize = 32 * 1024;
const TRUNCATION_SUFFIX: &str = "\n...[truncated]";

pub struct AutoSyncSubtitleHttp {
    core: Arc<Core>,
}

impl AutoSyncSubtitleHttp {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub async fn get(
        &self,
        url: &str,
        headers: &HashMap<String, String>,
        max_response_body_bytes: usize,
        language_hint: Option<&str>,
    ) -> anyhow::Result<RawHttpResponse> {
        // Let the client negotiate compression instead of forwarding a caller's Accept-Encoding.
        let request_headers: HashMap<String, String> = headers
            .iter()
            .filter(|(name, _)| !name.eq_ignore_ascii_case("Accept-Encoding"))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();

        auto_sync_http_get(
            &self.core,
            url,
            &request_headers,
            AutoSyncHttpClientKind::Subtitle,
            None,
            |mut response| async move {
                let (bytes, truncated) = read_body_limited(response.body.as_mut(), max_response_body_bytes).await?;
                // Detect the charset from the bytes: add-on files often use legacy encodings.
                let mut body = SubtitleCharsetDetector::decode(&bytes, 0, bytes.len(), language_hint);
                if truncated {
                    body.push_str(TRUNCATION_SUFFIX);
                }
                Ok(RawHttpResponse {
                    status: response.status as u16,
                    status_text: response.status_text,
                    url: response.final_url,
                    body_bytes: body.clone().into_bytes(),
                    body,
                    headers: response.headers.into_iter().collect(),
                })
            },
        )
        .await
    }
}

async fn read_body_limited(body: &mut dyn AutoSyncHttpBody, limit: usize) -> anyhow::Result<(Vec<u8>, bool)> {
    let mut bytes = Vec::new();
    let mut truncated = false;
    let mut buffer = vec![0u8; READ_BUFFER_BYTES];

    while bytes.len() < limit {
        let wanted = buffer.len().min(limit - bytes.len());
        let read = body.read(&mut buffer, 0, wanted).await?;
        if read < 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..read as usize]);
    }
    if bytes.len() == limit {
        let mut probe = [0u8; 1];
        let mut read = 0;
        while read == 0 {
            read = body.read(&mut probe, 0, 1).await?;
        }
        truncated = read > 0;
    }
    Ok((bytes, truncated))
}
