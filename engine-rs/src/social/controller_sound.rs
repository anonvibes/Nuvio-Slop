//! Kotlin controller/audio (ControllerSoundSettings + desktop storage). Ported from NuvioDeck, GPLv3.

pub const CONTROLLER_SOUND_STORE: &str = "nuvio_controller_sound";

#[cfg(test)]
#[path = "controller_sound_tests.rs"]
mod ported_tests;
