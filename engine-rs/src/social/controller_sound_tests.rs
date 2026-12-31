//! Port of ControllerSoundSettingsTest.kt.

use super::*;

#[test]
fn desktop_toggle_updates_and_persists_preference() {
    let core = Core::for_tests(None);
    let settings = ControllerSoundSettings::new(core.clone());
    let stored = || core.storage.store(CONTROLLER_SOUND_STORE).get_boolean(ENABLED_KEY);
    assert!(settings.is_supported());

    settings.set_enabled(false);
    assert!(!settings.is_enabled());
    assert!(!settings.enabled.value());
    assert_eq!(stored(), Some(false));

    settings.set_enabled(true);
    assert!(settings.is_enabled());
    assert!(settings.enabled.value());
    assert_eq!(stored(), Some(true));
}
