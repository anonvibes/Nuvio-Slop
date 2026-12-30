//! Port of `BridgeBackgroundValue.kt`: network enrichment that must never keep a bridge lock held.

use std::future::Future;
use std::sync::Arc;

use parking_lot::Mutex;

use crate::core::StateFlow;

/// Kotlin `BridgeBackgroundValue<T>(initial, scope)`. The latest `refresh` wins; a failed load keeps the old value.
pub struct BridgeBackgroundValue<T: Clone + PartialEq + Send + Sync + 'static> {
    initial: T,
    inner: Arc<Mutex<BackgroundInner>>,
    pub state: StateFlow<T>,
}

struct BackgroundInner {
    generation: u64,
    job: Option<tokio::task::JoinHandle<()>>,
}

impl<T: Clone + PartialEq + Send + Sync + 'static> BridgeBackgroundValue<T> {
    pub fn new(initial: T) -> Self {
        Self {
            state: StateFlow::new(initial.clone()),
            initial,
            inner: Arc::new(Mutex::new(BackgroundInner { generation: 0, job: None })),
        }
    }

    /// Cancels the previous load and starts `load`; its result is kept only if no newer refresh/reset happened.
    pub fn refresh<F, Fut>(&self, load: F)
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = anyhow::Result<T>> + Send + 'static,
    {
        let mut guard = self.inner.lock();
        if let Some(job) = guard.job.take() {
            job.abort();
        }
        guard.generation += 1;
        let ticket = guard.generation;
        let inner = self.inner.clone();
        let state = self.state.clone();
        guard.job = Some(tokio::spawn(async move {
            let Ok(result) = load().await else { return };
            let lock = inner.lock();
            if ticket == lock.generation {
                state.set(result);
            }
        }));
    }

    /// Cancels any load and restores the initial value.
    pub fn reset(&self) {
        let mut guard = self.inner.lock();
        guard.generation += 1;
        if let Some(job) = guard.job.take() {
            job.abort();
        }
        self.state.set(self.initial.clone());
    }
}

#[cfg(test)]
mod tests {
    //! Port of `BridgeBackgroundValueTest.kt`.
    use super::*;
    use std::time::Duration;
    use tokio::sync::oneshot;

    async fn settle() {
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    #[tokio::test]
    async fn cold_metadata_does_not_keep_the_request_mutex_held() {
        let (tx, rx) = oneshot::channel::<String>();
        let value = BridgeBackgroundValue::new("local progress".to_string());
        let rpc_mutex = tokio::sync::Mutex::new(());
        {
            let _g = rpc_mutex.lock().await;
            value.refresh(move || async move { Ok(rx.await?) });
        }
        let snapshot = tokio::time::timeout(Duration::from_millis(500), async {
            let _g = rpc_mutex.lock().await;
            "home snapshot"
        })
        .await
        .unwrap();
        assert_eq!(snapshot, "home snapshot");
        assert_eq!(value.state.value(), "local progress");
        tx.send("enriched progress".into()).unwrap();
        settle().await;
        assert_eq!(value.state.value(), "enriched progress");
    }

    #[tokio::test]
    async fn a_profile_reset_discards_even_uncooperative_old_metadata() {
        let (tx, rx) = oneshot::channel::<String>();
        let value = BridgeBackgroundValue::new("empty".to_string());
        value.refresh(move || async move { Ok(rx.await?) });
        value.reset();
        let _ = tx.send("previous profile".into());
        settle().await;
        assert_eq!(value.state.value(), "empty");
    }

    #[tokio::test]
    async fn latest_refresh_wins_and_failures_keep_the_available_snapshot() {
        let (tx, rx) = oneshot::channel::<String>();
        let value = BridgeBackgroundValue::new("empty".to_string());
        value.refresh(move || async move { Ok(rx.await?) });
        value.refresh(|| async { Ok("current profile".to_string()) });
        let _ = tx.send("old result".into());
        settle().await;
        assert_eq!(value.state.value(), "current profile");
        value.refresh(|| async { Err(anyhow::anyhow!("metadata unavailable")) });
        settle().await;
        assert_eq!(value.state.value(), "current profile");
    }
}
