use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SimklConnectionMode { #[default] Disconnected, AwaitingApproval, Connected }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SimklAuthError { MissingClientId, AuthorizationExpired, TokenExchangeFailed, InvalidTokenResponse, AuthorizationRevoked }

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SimklAuthUiState {
    pub mode: SimklConnectionMode,
    pub credentials_configured: bool,
    pub is_loading: bool,
    pub username: Option<String>,
    pub account_id: Option<i64>,
    pub token_expires_at_epoch_ms: Option<i64>,
    pub pending_authorization_started_at_epoch_ms: Option<i64>,
    pub uses_pin_flow: bool,
    pub pending_pin_user_code: Option<String>,
    pub pending_pin_verification_url: Option<String>,
    pub pending_pin_expires_at_epoch_ms: Option<i64>,
    pub error: Option<SimklAuthError>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SimklStoredAuthState {
    pub username: Option<String>,
    pub account_id: Option<i64>,
    pub has_fetched_user_settings: bool,
    pub settings_activity_watermark: Option<String>,
    pub token_expires_at_epoch_ms: Option<i64>,
    pub pending_authorization_state: Option<String>,
    pub pending_authorization_started_at_epoch_ms: Option<i64>,
    pub pending_pin_user_code: Option<String>,
    pub pending_pin_verification_url: Option<String>,
    pub pending_pin_interval_seconds: Option<i32>,
    pub pending_pin_expires_at_epoch_ms: Option<i64>,
}

impl SimklStoredAuthState {
    pub fn has_pending_pin_authorization(&self) -> bool {
        let filled = |v: &Option<String>| v.as_deref().is_some_and(|s| !s.trim().is_empty());
        filled(&self.pending_pin_user_code)
            && filled(&self.pending_pin_verification_url)
            && self.pending_pin_interval_seconds.is_some()
            && self.pending_pin_expires_at_epoch_ms.is_some()
    }
    pub fn has_pending_authorization(&self) -> bool {
        self.pending_authorization_state.as_deref().is_some_and(|s| !s.trim().is_empty()) || self.has_pending_pin_authorization()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimklSettingsRefreshAction { None, RecordWatermark, Fetch }

pub fn simkl_settings_refresh_action(state: &SimklStoredAuthState, activity_watermark: Option<&str>) -> SimklSettingsRefreshAction {
    match activity_watermark {
        Some(watermark) if !watermark.trim().is_empty() => {
            if Some(watermark) == state.settings_activity_watermark.as_deref() {
                SimklSettingsRefreshAction::None
            } else if state.settings_activity_watermark.is_none() && state.has_fetched_user_settings {
                SimklSettingsRefreshAction::RecordWatermark
            } else {
                SimklSettingsRefreshAction::Fetch
            }
        }
        _ => SimklSettingsRefreshAction::None,
    }
}
