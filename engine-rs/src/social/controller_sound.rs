//! Kotlin controller/audio (ControllerSoundSettings + desktop storage).

use std::sync::Arc;

use crate::core::{Core, StateFlow};

pub const CONTROLLER_SOUND_STORE: &str = "nuvio_controller_sound";

pub struct ControllerSoundSettings {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub enabled: StateFlow<bool>,
}

impl ControllerSoundSettings {
    pub fn new(core: Arc<Core>) -> Self { Self { core, enabled: StateFlow::new(true) } }
    pub fn is_supported(&self) -> bool { todo!() }
    pub fn set_enabled(&self, enabled: bool) { let _ = enabled; todo!() }
}
