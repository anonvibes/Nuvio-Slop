//! MdbListAccountController.
use std::sync::Arc;

use parking_lot::Mutex;

use super::auth::{is_cancelled, MdbListAuthError, MdbListAuthException, MdbListAuthScope, MdbListDevicePollResult};
use super::sync::{to_sync_error, MdbListSyncError};
use crate::core::time::now_millis;
use crate::core::{Core, StateFlow};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct MdbListAccountStatus {
    pub scope: Option<MdbListAuthScope>,
    pub is_busy: bool,
    pub error: Option<MdbListSyncError>,
    pub auth_error: Option<MdbListAuthError>,
    pub revoke_failed: bool,
}

fn failed(scope: MdbListAuthScope, error: &anyhow::Error) -> MdbListAccountStatus {
    MdbListAccountStatus {
        scope: Some(scope),
        error: Some(to_sync_error(error)),
        auth_error: error.downcast_ref::<MdbListAuthException>().map(|e| e.0),
        ..Default::default()
    }
}

pub struct MdbListAccountController {
    core: Arc<Core>,
    pub status: StateFlow<MdbListAccountStatus>,
    actions: tokio::sync::Mutex<()>,
    poll_job: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl MdbListAccountController {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, status: StateFlow::new(MdbListAccountStatus::default()), actions: Default::default(), poll_job: Mutex::new(None) }
    }

    fn done(&self, scope: MdbListAuthScope) {
        if self.status.with(|s| s.scope) == Some(scope) {
            self.status.modify(|s| s.is_busy = false);
        }
    }

    /// `scope = None` means Kotlin's default `store.scope()`. Returns the verification URL to open.
    pub async fn connect(&self, requested_scope: Option<MdbListAuthScope>) -> Option<String> {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        let requested = requested_scope.unwrap_or_else(|| tracker.store.scope());
        let _lock = self.actions.lock().await;
        tracker.store.check_scope(requested).ok()?;
        if tracker.auth.state.with(|s| s.is_authenticated) {
            return None;
        }
        self.status.set(MdbListAccountStatus { scope: Some(requested), is_busy: true, ..Default::default() });
        let pending = match tracker.auth.state.with(|s| s.session.clone()).filter(|s| s.expires_at_epoch_ms > now_millis()) {
            Some(session) => Ok(session),
            None => tracker.auth.start_device_authorization(requested).await,
        };
        let url = match pending {
            Ok(session) => {
                self.status.set(MdbListAccountStatus { scope: Some(tracker.store.scope()), ..Default::default() });
                self.resume_polling(None);
                Some(session.verification_uri_complete)
            }
            Err(error) => {
                if !is_cancelled(&error) && tracker.store.is_current(requested) {
                    self.status.set(failed(requested, &error));
                }
                None
            }
        };
        self.done(requested);
        url
    }

    pub fn resume_polling(&self, scope: Option<MdbListAuthScope>) -> Option<String> {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        let scope = scope.unwrap_or_else(|| tracker.store.scope());
        tracker.store.check_scope(scope).ok()?;
        let session = tracker.auth.state.with(|s| s.session.clone())?;
        let mut job = self.poll_job.lock();
        if job.as_ref().is_none_or(|j| j.is_finished()) {
            let core = self.core.clone();
            *job = Some(tokio::spawn(async move {
                let app = core.app();
                let tracker = &app.metadata.mdb_list_tracker;
                let outcome: anyhow::Result<()> = async {
                    while tracker.store.is_current(scope) {
                        let Some(current) = tracker.auth.state.with(|s| s.session.clone()) else { break };
                        let wait = (current.next_poll_at_epoch_ms - now_millis()).max(250);
                        tokio::time::sleep(std::time::Duration::from_millis(wait as u64)).await;
                        match tracker.auth.poll_device_authorization(scope).await? {
                            MdbListDevicePollResult::Pending => {}
                            MdbListDevicePollResult::Authorized => {
                                tracker.api.refresh_user(tracker.store.scope()).await?;
                                return Ok(());
                            }
                            MdbListDevicePollResult::Denied | MdbListDevicePollResult::Expired => return Ok(()),
                        }
                    }
                    Ok(())
                }
                .await;
                if let Err(error) = outcome {
                    let current = tracker.store.scope();
                    if !is_cancelled(&error) && current.profile_id == scope.profile_id {
                        tracker.account.status.set(failed(current, &error));
                    }
                }
            }));
        }
        Some(session.verification_uri_complete)
    }

    pub fn cancel(&self, scope: Option<MdbListAuthScope>) {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        let scope = scope.unwrap_or_else(|| tracker.store.scope());
        if tracker.store.check_scope(scope).is_err() {
            return;
        }
        self.stop_polling();
        tracker.auth.cancel_device_authorization();
        self.status.set(MdbListAccountStatus { scope: Some(tracker.store.scope()), ..Default::default() });
    }

    pub async fn disconnect(&self, scope: Option<MdbListAuthScope>) {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        let scope = scope.unwrap_or_else(|| tracker.store.scope());
        let _lock = self.actions.lock().await;
        if tracker.store.check_scope(scope).is_err() {
            return;
        }
        self.stop_polling();
        self.status.set(MdbListAccountStatus { scope: Some(scope), is_busy: true, ..Default::default() });
        let disconnected = MdbListAuthScope { generation: scope.generation + 1, ..scope };
        let revoke_status = |revoke_failed| MdbListAccountStatus { scope: Some(disconnected), revoke_failed, ..Default::default() };
        match tracker.auth.try_disconnect(scope).await {
            Ok(revoked) => {
                if tracker.store.is_current(disconnected) {
                    self.status.set(revoke_status(!revoked));
                }
            }
            Err(error) if is_cancelled(&error) => {}
            Err(error) => {
                if tracker.store.is_current(disconnected) {
                    self.status.set(revoke_status(true));
                } else if tracker.store.is_current(scope) {
                    self.status.set(MdbListAccountStatus { scope: Some(scope), error: Some(to_sync_error(&error)), ..Default::default() });
                }
            }
        }
        self.done(scope);
    }

    pub fn stop_polling(&self) {
        if let Some(job) = self.poll_job.lock().take() {
            job.abort();
        }
    }
}
