//! Port of desktop-bridge ServerSignInBridge.kt: `servers.signIn.*` methods (Plex PIN, Silo code, password).

use std::sync::Arc;

use serde_json::Value;

use crate::app::App;
use crate::bridge::Bridge;

pub struct ServerSignInBridge {
    state: parking_lot::Mutex<Value>,
}

impl Default for ServerSignInBridge {
    fn default() -> Self {
        Self { state: parking_lot::Mutex::new(Value::Null) }
    }
}

impl ServerSignInBridge {
    pub fn handles(method: &str) -> bool {
        method.starts_with("servers.signIn.")
    }

    pub fn cancel(&self) {
        let _ = &self.state;
        todo!()
    }

    pub fn snapshot(&self) -> Value {
        todo!()
    }

    pub fn acknowledge(&self) {
        todo!()
    }
}

pub fn register(app: &Arc<App>, bridge: &Bridge) {
    let _ = (app, bridge);
}
