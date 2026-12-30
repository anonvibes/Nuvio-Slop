//! HomeBridge.kt, CatalogBridge.kt, CollectionsBridge.kt, BridgeHomeCatalogLifecycle.kt,
//! BridgeHomeLoadingState.kt, features/ProgressiveHomeVisibility.kt.
//! Bridge methods are registered in `home::register`; these are the parts other areas call.

use std::sync::Arc;

use serde_json::Value;

use crate::core::Core;

/// Kotlin `object HomeBridge` (topic "home").
pub struct HomeBridge {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl HomeBridge {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    pub fn snapshot(&self) -> Value {
        todo!()
    }
    pub async fn refresh_snapshot(&self) -> Value {
        todo!()
    }
    pub async fn rebuild_up_next_if_history_changed(&self) {
        todo!()
    }
    pub fn reset(&self) {
        todo!()
    }
}

/// Kotlin `object CatalogBridge`.
pub struct CatalogBridge {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl CatalogBridge {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    pub fn reset(&self) {
        todo!()
    }
    /// None when the topic is not one of this bridge's.
    pub fn snapshot(&self, topic: &str) -> Option<Value> {
        let _ = topic;
        todo!()
    }
}

/// Kotlin `object CollectionsBridge`.
pub struct CollectionsBridge {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl CollectionsBridge {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    pub fn reset(&self) {
        todo!()
    }
    pub fn snapshot(&self, topic: &str) -> Option<Value> {
        let _ = topic;
        todo!()
    }
}
