//! Kotlin features/mdblist: settings, ratings on the details page, and the MDBList account
//! (sign-in, sync, library, scrobbling) registered as a tracking provider.
pub mod account;
pub mod auth;
pub mod http;
pub mod library;
pub mod projection;
pub mod ratings;
pub mod settings;
pub mod sync;
pub mod tracker;
pub mod values;
pub mod writes;
#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod auth_tests;
#[cfg(test)]
mod http_tests;
#[cfg(test)]
mod sync_tests;
#[cfg(test)]
mod api_tests;
#[cfg(test)]
mod writes_tests;
#[cfg(test)]
mod library_writer_tests;

pub use account::{MdbListAccountController, MdbListAccountStatus};
pub use auth::{
    MdbListAuthError, MdbListAuthRepository, MdbListAuthScope, MdbListAuthState, MdbListAuthStore,
    MdbListDeviceSession, MdbListTokens, MdbListUser,
};
pub use library::{MdbListLibraryListOption, MdbListLibraryService, MdbListLibrarySnapshot};
pub use ratings::MdbListMetadataService;
pub use settings::{MdbListSettings, MdbListSettingsRepository, MdbListSettingsStorage};
pub use sync::{MdbListSyncError, MdbListSyncRepository, MdbListSyncState};
pub use tracker::MdbListTracker;
pub use values::MdbListSyncSnapshot;

impl MdbListAuthError {
    /// The English strings behind Kotlin `messageResource()`.
    pub fn message(self) -> &'static str {
        match self {
            Self::MissingClientId => "MDBList connection is unavailable in this build.",
            Self::InvalidResponse => "MDBList returned an incomplete response. Please try again.",
            Self::InsufficientScope => "MDBList did not grant permission to update watch history. Reconnect and allow write access.",
            Self::CodeExpired => "This code has expired. Try again to get a new code.",
            Self::AccessDenied => "Connection was declined. Try again to connect your account.",
            Self::AuthorizationRevoked => "Your MDBList connection has expired or been revoked. Connect again to resume syncing.",
        }
    }
}
#[cfg(test)]
mod network_tests;
#[cfg(test)]
mod library_tests;
