//! Port of core/auth/AuthRepository.kt, AuthStorage(.desktop).kt, AuthSessionErrors.kt.

use std::sync::Arc;

use crate::core::storage::local_account_data_cleaner;
use crate::core::{Core, Session, StateFlow, Store, SupabaseError};

use super::AuthState;

const KEY_HAD_ACCOUNT_SESSION: &str = "had_account_session";
const KEY_SIGNED_OUT_NOTICE: &str = "signed_out_notice";
const KEY_ANONYMOUS_USER_ID: &str = "anonymous_user_id";
const KEY_LAST_ACCOUNT_USER_ID: &str = "last_account_user_id";
/// The server that id belongs to: the same person has another id on another server.
const KEY_LAST_ACCOUNT_SERVER: &str = "last_account_server";
const SIGNED_OUT_NOTICE: &str = "You have been signed out of Nuvio. Please sign in again.";
const SIGN_OUT_FAILED: &str = "Sign-out failed";
const OTHER_ACCOUNT_NOTICE: &str = "Your other Nuvio app is signed in to a different account. Close and reopen Nuvio.";

#[derive(Default)]
struct Inner {
    initialized: bool,
    job: Option<tokio::task::JoinHandle<()>>,
    validated_remote_user_id: Option<String>,
    saw_session: bool,
    /// Another account owns the shared folder now; nothing more is done until a restart.
    detached: bool,
}

pub struct AuthRepository {
    core: Arc<Core>,
    pub state: StateFlow<AuthState>,
    pub error: StateFlow<Option<String>>,
    inner: parking_lot::Mutex<Inner>,
    refresh_mutex: tokio::sync::Mutex<()>,
}

impl AuthRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            state: StateFlow::new(AuthState::Loading),
            error: StateFlow::new(None),
            inner: Default::default(),
            refresh_mutex: Default::default(),
        }
    }

    fn store(&self) -> Arc<Store> {
        self.core.storage.store("nuvio_auth")
    }

    fn flag(&self, key: &str) -> bool {
        self.store().get_boolean(key) == Some(true)
    }

    fn save_flag(&self, key: &str, value: bool) {
        self.store().put_boolean(key, value)
    }

    fn anonymous_user_id(&self) -> Option<String> {
        self.store().get_string(KEY_ANONYMOUS_USER_ID)
    }

    /// False when the saved id is still on this computer; this run forgets it either way.
    fn clear_anonymous_user_id(&self) -> bool {
        let cleared = self.store().try_put_string(KEY_ANONYMOUS_USER_ID, None);
        if !cleared {
            self.store().remove(KEY_ANONYMOUS_USER_ID);
        }
        cleared
    }

    fn server_url(&self) -> String {
        self.core.supabase.endpoint().map(|endpoint| endpoint.url).unwrap_or_default()
    }

    /// The last account signed in on the current server. None when nothing was saved yet, or the saved
    /// id is from another server (the Kotlin app, which shares the folder, may have switched).
    fn last_account_here(&self) -> Option<String> {
        if self.store().get_string(KEY_LAST_ACCOUNT_SERVER) != Some(self.server_url()) {
            return None;
        }
        self.store().get_string(KEY_LAST_ACCOUNT_USER_ID)
    }

    fn remember_account(&self, user_id: &str) {
        self.store().put_string(KEY_LAST_ACCOUNT_USER_ID, Some(user_id));
        self.store().put_string(KEY_LAST_ACCOUNT_SERVER, Some(&self.server_url()));
    }

    pub fn initialize(&self) {
        {
            let mut inner = self.inner.lock();
            if inner.initialized {
                return;
            }
            inner.initialized = true;
        }
        if let Some(user_id) = self.anonymous_user_id() {
            self.state.set(AuthState::Authenticated { user_id, email: None, is_anonymous: true, session_pending: false });
        }
        if self.flag(KEY_SIGNED_OUT_NOTICE) {
            self.error.set(Some(SIGNED_OUT_NOTICE.into()));
        }
        let app = self.core.app();
        let job = self.core.supabase.session().collect(move |session| {
            let app = app.clone();
            async move { app.account.auth_repository.on_session(session) }
        });
        self.inner.lock().job = Some(job);
    }

    /// One value of Kotlin's `sessionStatus` collector.
    fn on_session(&self, session: Option<Session>) {
        if self.inner.lock().detached || self.anonymous_user_id().is_some() {
            return;
        }
        let Some(session) = session else {
            // Wiping needs a sign-in that this run actually had. A sign-in that was never found (wrong
            // store, a test store) must not delete the data folder.
            if self.flag(KEY_HAD_ACCOUNT_SESSION) && self.inner.lock().saw_session {
                self.reset_after_lost_session();
            } else {
                self.state.set(AuthState::Unauthenticated);
            }
            return;
        };
        self.inner.lock().saw_session = true;
        let user_id = session.user_id().unwrap_or_default().to_string();
        let email = session.email().map(str::to_string);
        // The wipe for a lost sign-in is skipped when this run never saw it (above). Saved data must
        // still not pass to another account, so wipe it here when a different one signs in.
        // With nothing saved for this server the data is kept: it may be what the Kotlin app made.
        let previous = self.last_account_here();
        if !user_id.is_empty() && previous.is_some_and(|previous| previous != user_id) {
            self.inner.lock().validated_remote_user_id = None;
            local_account_data_cleaner::wipe(&self.core.app());
            // The wipe also removes a sign-in kept in the data folder.
            self.core.supabase.import_session(session.clone());
        }
        if !user_id.is_empty() {
            self.remember_account(&user_id);
        }
        // An expired login that cannot be renewed yet still opens the account.
        let session_pending = session
            .expires_at_millis()
            .is_some_and(|at| at <= crate::core::time::now_millis());
        self.save_flag(KEY_HAD_ACCOUNT_SESSION, true);
        self.save_flag(KEY_SIGNED_OUT_NOTICE, false);
        self.state.set(AuthState::Authenticated { user_id: user_id.clone(), email, is_anonymous: false, session_pending });
        if !user_id.trim().is_empty() && self.inner.lock().validated_remote_user_id.as_deref() != Some(user_id.as_str()) {
            let app = self.core.app();
            tokio::spawn(async move { app.account.auth_repository.validate_remote_session(user_id).await });
        }
    }

    async fn validate_remote_session(&self, user_id: String) {
        // Renews an expired login first; a network failure leaves the old one in place.
        let result = match self.core.supabase.access_token().await {
            Ok(_) => self.core.supabase.retrieve_user().await.map(|_| ()),
            Err(error) => Err(error),
        };
        match result {
            Ok(()) => self.inner.lock().validated_remote_user_id = Some(user_id),
            Err(error) => {
                let error = anyhow::Error::from(error);
                let invalid = if is_jwt_expired_error(&error) {
                    self.refresh_rejected().await
                } else {
                    is_invalid_session_error(&error)
                };
                if invalid {
                    crate::core::log::line("Auth", &format!("Stored session no longer belongs to an active account; clearing local auth: {error}"));
                    self.clear_local_session_after_remote_invalidation();
                } else {
                    crate::core::log::line("Auth", &format!("Unable to validate stored session; keeping cached auth state: {error}"));
                }
            }
        }
    }

    pub fn sign_in_anonymously(&self) {
        if self.refuse_if_detached() {
            return;
        }
        self.error.set(None);
        let user_id = uuid::Uuid::new_v4().to_string();
        self.store().put_string(KEY_ANONYMOUS_USER_ID, Some(&user_id));
        self.state.set(AuthState::Authenticated { user_id, email: None, is_anonymous: true, session_pending: false });
    }

    pub async fn sign_up_with_email(&self, email: &str, password: &str) -> anyhow::Result<()> {
        anyhow::ensure!(!self.refuse_if_detached(), OTHER_ACCOUNT_NOTICE);
        self.error.set(None);
        match self.core.supabase.sign_up(email, password).await {
            Ok(_) => Ok(()),
            Err(error) => {
                crate::core::log::line("Auth", &format!("Email sign-up failed: {error}"));
                self.error.set(Some(auth_error_description(&error).unwrap_or_else(|| "Sign-up failed".into())));
                Err(error.into())
            }
        }
    }

    pub async fn sign_in_with_email(&self, email: &str, password: &str) -> anyhow::Result<()> {
        anyhow::ensure!(!self.refuse_if_detached(), OTHER_ACCOUNT_NOTICE);
        self.error.set(None);
        match self.core.supabase.sign_in_with_password(email, password).await {
            Ok(_) => Ok(()),
            Err(error) => {
                crate::core::log::line("Auth", &format!("Email sign-in failed: {error}"));
                self.error.set(Some(auth_error_description(&error).unwrap_or_else(|| "Sign-in failed".into())));
                Err(error.into())
            }
        }
    }

    pub async fn sign_out(&self) -> anyhow::Result<()> {
        self.error.set(None);
        let was_anonymous = self.anonymous_user_id().is_some();
        // The shared folder is someone else's by now: signing out here must not wipe it.
        if !was_anonymous && (self.inner.lock().detached || self.core.supabase.other_saved_account().is_some()) {
            self.detach();
            return Ok(());
        }
        let anonymous_cleared = self.clear_anonymous_user_id();
        self.save_flag(KEY_HAD_ACCOUNT_SESSION, false);
        self.save_flag(KEY_SIGNED_OUT_NOTICE, false);
        self.inner.lock().validated_remote_user_id = None;
        let session_cleared = if was_anonymous { Ok(()) } else { self.core.supabase.sign_out().await };
        local_account_data_cleaner::wipe(&self.core.app());
        self.state.set(AuthState::Unauthenticated);
        if !anonymous_cleared || session_cleared.is_err() {
            self.error.set(Some(SIGN_OUT_FAILED.into()));
            anyhow::bail!(SIGN_OUT_FAILED);
        }
        Ok(())
    }

    pub async fn prepare_for_server_switch(&self) -> anyhow::Result<()> {
        self.error.set(None);
        let anonymous_cleared = self.clear_anonymous_user_id();
        self.save_flag(KEY_HAD_ACCOUNT_SESSION, false);
        // An account on another server has another id: that is not "a different person signed in",
        // so it must not wipe the saved data (Kotlin keeps it across a server switch).
        self.store().remove(KEY_LAST_ACCOUNT_USER_ID);
        self.inner.lock().validated_remote_user_id = None;
        let session_cleared = self.core.supabase.clear_session();
        self.state.set(AuthState::Unauthenticated);
        anyhow::ensure!(anonymous_cleared && session_cleared.is_ok(), SIGN_OUT_FAILED);
        Ok(())
    }

    pub fn reinitialize(&self) {
        {
            let mut inner = self.inner.lock();
            if let Some(job) = inner.job.take() {
                job.abort();
            }
            inner.initialized = false;
            inner.validated_remote_user_id = None;
            // A sign-in seen on the previous server says nothing about this one.
            inner.saw_session = false;
        }
        self.state.set(AuthState::Loading);
        self.initialize();
    }

    pub async fn sign_out_if_session_invalid(&self, error: &anyhow::Error, source: &str) -> bool {
        let invalid = if is_jwt_expired_error(error) {
            self.refresh_rejected().await
        } else {
            is_deleted_account_error(error)
        };
        if !invalid {
            return false;
        }
        crate::core::log::line("Auth", &format!("{source} failed because the account/session is no longer valid; clearing local auth: {error}"));
        self.clear_local_session_after_remote_invalidation();
        true
    }

    async fn refresh_rejected(&self) -> bool {
        let _guard = self.refresh_mutex.lock().await;
        match self.core.supabase.refresh_session().await {
            Ok(_) => false,
            Err(error) => {
                crate::core::log::line("Auth", &format!("Session refresh failed: {error}"));
                is_invalid_refresh_error(&anyhow::Error::from(error))
            }
        }
    }

    fn clear_local_session_after_remote_invalidation(&self) {
        // Cleared first, so the session collector does not reset a second time.
        self.save_flag(KEY_HAD_ACCOUNT_SESSION, false);
        if self.core.supabase.other_saved_account().is_some() {
            // The Kotlin app has signed someone else in: the shared folder is theirs now, so keep it.
            self.detach();
            return;
        }
        let _ = self.core.supabase.clear_session();
        self.reset_after_lost_session();
    }

    /// Leaves the shared folder alone until a restart. This run still holds the old account's data in
    /// memory, so it must not write it back or send it to the account that signs in next.
    fn detach(&self) {
        // Without the record, the next start keeps the folder for whoever is signed in then.
        self.store().remove(KEY_LAST_ACCOUNT_USER_ID);
        self.core.app().account.sync_manager.cancel_account_sync();
        self.core.app().core.storage.freeze();
        {
            let mut inner = self.inner.lock();
            inner.detached = true;
            inner.validated_remote_user_id = None;
        }
        let _ = self.core.supabase.clear_session();
        self.error.set(Some(OTHER_ACCOUNT_NOTICE.into()));
        self.state.set(AuthState::Unauthenticated);
    }

    fn refuse_if_detached(&self) -> bool {
        let detached = self.inner.lock().detached;
        if detached {
            self.error.set(Some(OTHER_ACCOUNT_NOTICE.into()));
        }
        detached
    }

    fn reset_after_lost_session(&self) {
        self.store().remove(KEY_ANONYMOUS_USER_ID);
        self.inner.lock().validated_remote_user_id = None;
        local_account_data_cleaner::wipe(&self.core.app());
        self.save_flag(KEY_HAD_ACCOUNT_SESSION, false);
        self.save_flag(KEY_SIGNED_OUT_NOTICE, true);
        self.error.set(Some(SIGNED_OUT_NOTICE.into()));
        self.state.set(AuthState::Unauthenticated);
    }
}

fn auth_error_description(error: &SupabaseError) -> Option<String> {
    match error {
        SupabaseError::Http { message, .. } => {
            let message = message.trim();
            (!message.is_empty()).then(|| message.to_string())
        }
        _ => None,
    }
}

fn supabase_error(error: &anyhow::Error) -> Option<&SupabaseError> {
    error.chain().find_map(|cause| cause.downcast_ref::<SupabaseError>())
}

fn auth_messages(error: &anyhow::Error) -> String {
    let mut text = String::new();
    for cause in error.chain() {
        text.push_str(&cause.to_string());
        text.push(' ');
        if let Some(SupabaseError::Http { code, body, .. }) = cause.downcast_ref::<SupabaseError>() {
            if let Some(code) = code {
                text.push_str(code);
                text.push(' ');
            }
            for key in ["error", "error_code", "error_description", "msg", "details"] {
                if let Some(value) = body.get(key).and_then(|v| v.as_str()) {
                    text.push_str(value);
                    text.push(' ');
                }
            }
        }
    }
    text.to_lowercase()
}

fn is_jwt_expired_error(error: &anyhow::Error) -> bool {
    auth_messages(error).contains("jwt expired")
}

fn is_invalid_session_error(error: &anyhow::Error) -> bool {
    if supabase_error(error).and_then(SupabaseError::status) == Some(401) {
        return true;
    }
    let messages = auth_messages(error);
    ["session not found", "session_not_found", "invalid session", "invalid token", "invalid jwt"]
        .iter()
        .any(|marker| messages.contains(marker))
        || is_deleted_account_error(error)
}

fn is_invalid_refresh_error(error: &anyhow::Error) -> bool {
    if !matches!(supabase_error(error).and_then(SupabaseError::status), Some(400 | 401 | 403)) {
        return false;
    }
    let messages = auth_messages(error);
    [
        "invalid refresh token",
        "refresh token is not valid",
        "refresh token not found",
        "refresh_token_not_found",
        "invalid_grant",
        "session not found",
        "session_not_found",
        "invalid session",
    ]
    .iter()
    .any(|marker| messages.contains(marker))
}

fn is_deleted_account_error(error: &anyhow::Error) -> bool {
    let messages = auth_messages(error);
    // "user" as its own word, so a missing table such as user_profiles is not a deleted account.
    static DELETED_USER: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let pattern = DELETED_USER.get_or_init(|| {
        regex::Regex::new(r"user_not_found|\buser\b[^.\n]{0,40}(does not exist|not found|deleted)").expect("pattern")
    });
    pattern.is_match(&messages)
        || (messages.contains("foreign key") && (messages.contains("auth.users") || messages.contains("user_id")))
}

#[cfg(test)]
mod account_switch_tests {
    use crate::account::AuthState;
    use crate::core::config::ServerEndpoint;
    use crate::core::supabase::FileSessionStore;
    use crate::core::Session;
    use super::{OTHER_ACCOUNT_NOTICE, SIGN_OUT_FAILED};

    fn session(user: &str) -> Session {
        let text = crate::testing::fake_session_json(user, "someone@example.invalid").to_string();
        Session::from_json(&text).expect("session")
    }

    #[tokio::test]
    async fn saved_data_is_kept_across_a_server_switch() {
        let app = crate::testing::test_app(None);
        let auth = &app.account.auth_repository;
        let kept = || app.core.storage.store("nuvio_switch_test").get_string("key");
        auth.on_session(Some(session("first")));
        app.core.storage.store("nuvio_switch_test").put_string("key", Some("first's data"));
        auth.prepare_for_server_switch().await.expect("switch");
        // The same person has another id on the other server.
        auth.on_session(Some(session("first-on-other-server")));
        assert_eq!(kept().as_deref(), Some("first's data"));
    }

    #[tokio::test]
    async fn a_saved_sign_in_that_cannot_be_removed_is_reported() {
        let app = crate::testing::test_app(None);
        let auth = &app.account.auth_repository;
        // A folder where the file belongs cannot be removed as a file.
        let stuck = app.core.storage.cache_dir().join("stuck_session");
        std::fs::create_dir_all(stuck.join("in-the-way")).unwrap();
        app.core.supabase.reset(None, Some(Box::new(FileSessionStore(stuck.clone())))).expect("reset");
        app.core.supabase.import_session(session("first"));
        assert!(auth.prepare_for_server_switch().await.is_err());
        assert!(app.core.supabase.current_session().is_none());

        app.core.supabase.import_session(session("first"));
        assert!(auth.sign_out().await.is_err());
        assert_eq!(auth.error.value().as_deref(), Some(SIGN_OUT_FAILED));
        assert_eq!(auth.state.value(), AuthState::Unauthenticated);
        assert!(app.core.supabase.current_session().is_none());

        std::fs::remove_dir_all(&stuck).unwrap();
        auth.sign_out().await.expect("sign out");
        assert_eq!(auth.error.value(), None);
    }

    #[tokio::test]
    async fn a_guest_id_that_cannot_be_removed_is_reported() {
        let app = crate::testing::test_app(None);
        let auth = &app.account.auth_repository;
        auth.sign_in_anonymously();
        let file = app.core.storage.root_dir().join("nuvio_auth.properties");
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir_all(file.join("in-the-way")).unwrap();
        assert!(auth.prepare_for_server_switch().await.is_err());
        assert_eq!(auth.state.value(), AuthState::Unauthenticated);
    }

    #[tokio::test]
    async fn saved_data_does_not_pass_to_another_account() {
        let app = crate::testing::test_app(None);
        let auth = &app.account.auth_repository;
        let kept = || app.core.storage.store("nuvio_switch_test").get_string("key");
        auth.on_session(Some(session("first")));
        app.core.storage.store("nuvio_switch_test").put_string("key", Some("first's data"));
        auth.on_session(Some(session("first")));
        assert_eq!(kept().as_deref(), Some("first's data"));
        // A new run finds no sign-in, keeps the data, then someone else signs in.
        auth.on_session(Some(session("second")));
        assert_eq!(kept(), None);
    }

    #[tokio::test]
    async fn saved_data_is_kept_at_the_first_recorded_sign_in() {
        let app = crate::testing::test_app(None);
        let kept = || app.core.storage.store("nuvio_switch_test").get_string("key");
        app.core.storage.store("nuvio_switch_test").put_string("key", Some("the old app's data"));
        app.account.auth_repository.on_session(Some(session("first")));
        assert_eq!(kept().as_deref(), Some("the old app's data"));
    }

    #[tokio::test]
    async fn saved_data_is_kept_when_the_other_app_switched_server() {
        let app = crate::testing::test_app(Some("http://127.0.0.1:1"));
        let auth = &app.account.auth_repository;
        let kept = || app.core.storage.store("nuvio_switch_test").get_string("key");
        auth.on_session(Some(session("first")));
        app.core.storage.store("nuvio_switch_test").put_string("key", Some("first's data"));
        // This engine never saw the switch: it just starts on the other server.
        app.core.supabase.set_endpoint(Some(ServerEndpoint::new("http://127.0.0.1:2", "test-key"))).expect("endpoint");
        auth.on_session(Some(session("first-on-other-server")));
        assert_eq!(kept().as_deref(), Some("first's data"));
        // On that same server a different account is someone else.
        auth.on_session(Some(session("second")));
        assert_eq!(kept(), None);
    }

    #[tokio::test]
    async fn another_accounts_saved_sign_in_and_data_survive_a_rejected_one() {
        let app = crate::testing::test_app(None);
        let auth = &app.account.auth_repository;
        let kept = || app.core.storage.store("nuvio_switch_test").get_string("key");
        app.core.supabase.import_session(session("first"));
        auth.on_session(Some(session("first")));
        app.core.storage.store("nuvio_switch_test").put_string("key", Some("second's data"));
        // The Kotlin app signs someone else in, then this app's sign-in is rejected.
        app.core.supabase.save_session_elsewhere(&session("second"));
        auth.clear_local_session_after_remote_invalidation();
        assert_eq!(kept().as_deref(), Some("second's data"));
        assert_eq!(app.core.supabase.saved_user_id().as_deref(), Some("second"));
        assert_eq!(auth.state.value(), AuthState::Unauthenticated);
        assert_eq!(auth.error.value().as_deref(), Some(OTHER_ACCOUNT_NOTICE));
        // Nothing more happens in this run: the old account's data in memory must not reach the new one.
        auth.on_session(Some(session("second")));
        assert_eq!(auth.state.value(), AuthState::Unauthenticated);
        app.core.storage.store("nuvio_switch_test").put_string("key", Some("first's data"));
        let file = app.core.storage.root_dir().join("nuvio_switch_test.properties");
        let saved = crate::core::storage::parse_properties(&std::fs::read(file).expect("file"));
        assert_eq!(saved.get("key").map(String::as_str), Some("second's data"));
        app.core.storage.wipe();
        assert!(app.core.storage.root_dir().join("nuvio_switch_test.properties").exists());
    }
}
