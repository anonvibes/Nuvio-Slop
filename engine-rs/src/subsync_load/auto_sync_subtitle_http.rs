//! AutoSyncSubtitleHttp.kt: subtitle download with a body cap, decoded via SubtitleCharsetDetector.

use std::collections::HashMap;
use std::sync::Arc;

use crate::content::RawHttpResponse;
use crate::core::Core;

pub struct AutoSyncSubtitleHttp {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl AutoSyncSubtitleHttp {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub async fn get(
        &self,
        _url: &str,
        _headers: &HashMap<String, String>,
        _max_response_body_bytes: usize,
        _language_hint: Option<&str>,
    ) -> anyhow::Result<RawHttpResponse> {
        todo!()
    }
}
