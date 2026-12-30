//! Port of DesktopAsrModel.kt (body in stage 2).

use std::sync::Arc;

use crate::core::Core;

/// Kotlin `object DesktopAsrModel` (held as `app.audiosync.desktop_asr_model`).
pub struct DesktopAsrModel {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl DesktopAsrModel {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub fn initialize(&self) {
        todo!()
    }

    pub fn is_ready(&self) -> bool {
        todo!()
    }
}
