//! Port of ControllerSoundSettingsTest.kt.

use super::*;
use crate::core::{BoolSetting, Core};

#[test]
fn desktop_toggle_updates_and_persists_preference() {
    let core = Core::for_tests(None);
    let settings = BoolSetting::new(core.clone(), CONTROLLER_SOUND_STORE, true);
    let stored = || core.storage.store(CONTROLLER_SOUND_STORE).get_boolean("enabled");

    settings.set_enabled(false);
    assert!(!settings.is_enabled());
    assert!(!settings.enabled.value());
    assert_eq!(stored(), Some(false));

    settings.set_enabled(true);
    assert!(settings.is_enabled());
    assert!(settings.enabled.value());
    assert_eq!(stored(), Some(true));
}
