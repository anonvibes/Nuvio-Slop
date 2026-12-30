//! Port of SiloModels.kt.

#[derive(Clone, Debug, PartialEq)]
pub struct SiloServer {
    pub address: String,
    pub server_id: String,
    pub name: String,
    pub password_sign_in: bool,
    pub code_sign_in: bool,
    pub cancels_codes: bool,
}

#[derive(Clone, PartialEq)]
pub struct SiloCode {
    pub device_code: String,
    pub user_code: String,
    pub link: String,
    pub link_with_code: String,
    pub expires_at_ms: i64,
    pub server_expires_at: Option<String>,
    pub poll_every_ms: i64,
}

impl SiloCode {
    pub fn shown_code(&self) -> String {
        todo!()
    }
}

impl std::fmt::Debug for SiloCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SiloCode(expiresAtMs={})", self.expires_at_ms)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SiloCodeStatus {
    Waiting { opened: bool, expires_at_ms: i64, poll_after_ms: i64 },
    Approved { tokens: SiloTokens },
    Ended { reason: SiloCodeEnd },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiloCodeEnd {
    Expired,
    Denied,
    Canceled,
    Used,
}

#[derive(Clone, PartialEq)]
pub struct SiloTokens {
    pub access: String,
    pub refresh: String,
    pub issued_at_ms: i64,
    pub access_expires_at_ms: i64,
    pub user_id: String,
    pub user_name: String,
    pub password_change_needed: bool,
}

impl std::fmt::Debug for SiloTokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SiloTokens(userId={})", self.user_id)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SiloProfile {
    pub id: String,
    pub name: String,
    pub has_pin: bool,
    pub is_child: bool,
    pub is_primary: bool,
}
