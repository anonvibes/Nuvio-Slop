//! Port of `BridgeSyncLifecycle.kt`: the account/profile and foreground sync triggers of MainAppContent.
//! Kotlin takes its five callbacks in the constructor; here each step is returned for the caller to run.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncAction {
    StopPeriodic,
    StartWatchSource,
    PullProfile(i32),
    StartPeriodic(i32),
    PullForeground(i32),
}

#[derive(Default)]
pub struct BridgeSyncLifecycle {
    active: Option<(String, i32)>,
}

impl BridgeSyncLifecycle {
    /// Kotlin `update(userId, profileId, visible)`: the steps to run, in order.
    pub fn update(&mut self, user_id: Option<String>, profile_id: Option<i32>, visible: bool) -> Vec<SyncAction> {
        let next = match (user_id, profile_id) {
            (Some(user), Some(profile)) => Some((user, profile)),
            _ => None,
        };
        let mut actions = Vec::new();
        if next != self.active {
            actions.push(SyncAction::StopPeriodic);
            self.active = next.clone();
            if let Some((_, profile)) = &next {
                actions.push(SyncAction::StartWatchSource);
                actions.push(SyncAction::PullProfile(*profile));
            }
        }
        match &next {
            Some((_, profile)) if visible => {
                actions.push(SyncAction::StartPeriodic(*profile));
                actions.push(SyncAction::PullForeground(*profile));
            }
            _ => actions.push(SyncAction::StopPeriodic),
        }
        actions
    }

    pub fn stop(&mut self) -> Vec<SyncAction> {
        self.active = None;
        vec![SyncAction::StopPeriodic]
    }
}

#[cfg(test)]
mod tests {
    //! Port of `BridgeSyncLifecycleTest.kt`.
    use super::SyncAction::*;
    use super::*;

    fn account(name: &str) -> Option<String> {
        Some(name.to_string())
    }

    #[test]
    fn focus_before_authentication_does_not_lose_the_initial_cloud_pull() {
        let mut lifecycle = BridgeSyncLifecycle::default();
        lifecycle.update(None, None, true);
        assert_eq!(
            lifecycle.update(account("account"), Some(2), true),
            vec![StopPeriodic, StartWatchSource, PullProfile(2), StartPeriodic(2), PullForeground(2)]
        );
    }

    #[test]
    fn profile_and_account_switches_pull_the_new_profile() {
        let mut lifecycle = BridgeSyncLifecycle::default();
        lifecycle.update(account("account"), Some(1), true);
        let mut calls = lifecycle.update(account("account"), Some(3), true);
        calls.extend(lifecycle.update(account("other-account"), Some(3), true));
        assert_eq!(calls.iter().filter(|c| **c == PullProfile(3)).count(), 2);
        assert_eq!(calls.iter().filter(|c| **c == StartWatchSource).count(), 2);
        let position = |action| calls.iter().position(|c| *c == action);
        let stopped = position(StopPeriodic).expect("the old polling stops");
        assert!(stopped < position(PullProfile(3)).expect("the new profile is pulled"));
    }

    #[test]
    fn background_stops_polling_and_foreground_uses_the_shared_throttled_pull() {
        let mut lifecycle = BridgeSyncLifecycle::default();
        let calls = lifecycle.update(account("account"), Some(1), false);
        assert!(calls.contains(&PullProfile(1)));
        assert!(!calls.iter().any(|c| matches!(c, StartPeriodic(_))));
        assert_eq!(lifecycle.update(account("account"), Some(1), true), vec![StartPeriodic(1), PullForeground(1)]);
        assert_eq!(lifecycle.update(account("account"), Some(1), false), vec![StopPeriodic]);
    }

    #[test]
    fn signed_out_and_guest_sessions_never_pull_cloud_progress_and_stop_clears_the_session() {
        let mut lifecycle = BridgeSyncLifecycle::default();
        assert!(lifecycle.update(None, Some(1), true).iter().all(|c| *c == StopPeriodic));
        lifecycle.update(account("account"), Some(1), true);
        lifecycle.stop();
        assert!(lifecycle.update(account("account"), Some(1), true).contains(&PullProfile(1)));
    }
}
