//! Port of core/auth/AuthModels.kt.

#[derive(Clone, Debug, PartialEq, Default)]
pub enum AuthState {
    #[default]
    Loading,
    Unauthenticated,
    Authenticated { user_id: String, email: Option<String>, is_anonymous: bool, session_pending: bool },
}

impl AuthState {
    /// Kotlin extension `AuthState.isAnonymous`.
    pub fn is_anonymous(&self) -> bool {
        matches!(self, AuthState::Authenticated { is_anonymous: true, .. })
    }
}
