//! Port of `BridgeBackgroundValue.kt`: network enrichment that must never keep a bridge lock held.

use std::future::Future;
use std::sync::Arc;

use parking_lot::Mutex;

use crate::core::StateFlow;

/// Kotlin `BridgeBackgroundValue<T>(initial, scope)`. The latest `refresh` wins; a failed load keeps the old value.
pub struct BridgeBackgroundValue<T: Clone + PartialEq + Send + Sync + 'static> {
    #[allow(dead_code)]
    initial: T,
    #[allow(dead_code)]
    inner: Arc<Mutex<BackgroundInner>>,
    pub state: StateFlow<T>,
}

#[allow(dead_code)]
struct BackgroundInner {
    generation: u64,
    job: Option<tokio::task::JoinHandle<()>>,
}

impl<T: Clone + PartialEq + Send + Sync + 'static> BridgeBackgroundValue<T> {
    pub fn new(initial: T) -> Self {
        let _ = initial;
        todo!()
    }

    /// Cancels the previous load and starts `load`; its result is kept only if no newer refresh/reset happened.
    pub fn refresh<F, Fut>(&self, load: F)
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = anyhow::Result<T>> + Send + 'static,
    {
        let _ = load;
        todo!()
    }

    /// Cancels any load and restores the initial value.
    pub fn reset(&self) {
        todo!()
    }
}
