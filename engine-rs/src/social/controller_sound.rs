//! Kotlin controller/audio (ControllerSoundSettings + desktop storage). Ported from NuvioDeck, GPLv3.

pub const CONTROLLER_SOUND_STORE: &str = "nuvio_controller_sound";
/// Whether a gamepad is listened to at all (Advanced settings).
pub const CONTROLLER_INPUT_STORE: &str = "nuvio_controller_input";

#[cfg(test)]
#[path = "controller_sound_tests.rs"]
mod ported_tests;
