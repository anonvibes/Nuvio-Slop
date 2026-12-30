//! Area `player_settings`. See engine-rs/PORTING.md before adding code here.

use std::sync::Arc;

use crate::app::App;
use crate::bridge::Bridge;
use crate::core::Core;

pub struct Service {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl Service {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
}

/// Called once at startup, inside the tokio runtime, before the bridge accepts calls.
/// Register this area's bridge methods and topic snapshots here and spawn its observers.
pub fn register(_app: &Arc<App>, _bridge: &Bridge) {}
