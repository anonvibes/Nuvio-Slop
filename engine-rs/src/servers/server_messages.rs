//! Port of ServerMessages.kt (English strings copied from the Kotlin resources).

use super::server_models::{ServerFailure, ServerPlayMethod};

/// Kotlin `Throwable.serverFailure()`.
pub fn server_failure(error: &anyhow::Error) -> ServerFailure {
    todo!("{error}")
}

/// Kotlin `Throwable.serverMessage()`.
pub fn server_message(error: &anyhow::Error) -> Option<String> {
    todo!("{error}")
}

/// Kotlin `Throwable.serverPlaybackMessage()`.
pub fn server_playback_message(error: &anyhow::Error) -> String {
    todo!("{error}")
}

/// Kotlin `ServerFailure.message()` (resolved English text).
pub fn message(failure: ServerFailure) -> &'static str {
    todo!("{failure:?}")
}

/// Kotlin `ServerPlayMethod.label()` (resolved English text).
pub fn label(method: ServerPlayMethod) -> &'static str {
    todo!("{method:?}")
}

pub fn readable_transcode_reason(reason: &str) -> String {
    todo!("{reason}")
}
