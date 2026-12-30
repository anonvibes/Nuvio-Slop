//! Port of ServerMessages.kt (English strings copied from the Kotlin resources).

use super::server_models::{ServerException, ServerFailure, ServerPlayMethod};

/// Kotlin `Throwable.serverFailure()`.
pub fn server_failure(error: &anyhow::Error) -> ServerFailure {
    error.downcast_ref::<ServerException>().map(|e| e.failure).unwrap_or(ServerFailure::Failed)
}

/// Kotlin `Throwable.serverMessage()`.
pub fn server_message(error: &anyhow::Error) -> Option<String> {
    error.downcast_ref::<ServerException>().map(|e| message(e.failure).to_string())
}

/// Kotlin `Throwable.serverPlaybackMessage()`.
pub fn server_playback_message(error: &anyhow::Error) -> String {
    let failure = server_failure(error);
    if failure == ServerFailure::Failed {
        "Could not start playback from the server.".to_string()
    } else {
        message(failure).to_string()
    }
}

/// Kotlin `ServerFailure.message()` (resolved English text).
pub fn message(failure: ServerFailure) -> &'static str {
    match failure {
        ServerFailure::AuthRequired => "Sign in to this server again in Settings.",
        ServerFailure::Unreachable => "The server is unavailable.",
        ServerFailure::NotFound => "This item is no longer available on the server.",
        ServerFailure::Incomplete => "Still checking this server's library. Try again in a moment.",
        ServerFailure::Forbidden => "This user does not have access.",
        ServerFailure::Unsupported => "The server doesn't support this item.",
        ServerFailure::RemotePlaybackBlocked => "Plex only allows playback from this server away from its home network with Plex Pass or a Remote Watch Pass.",
        ServerFailure::Failed => "Could not connect to the server.",
    }
}

/// Kotlin `ServerPlayMethod.label()` (resolved English text).
pub fn label(method: ServerPlayMethod) -> &'static str {
    match method {
        ServerPlayMethod::DirectPlay => "Direct play",
        ServerPlayMethod::DirectStream => "Direct stream",
        ServerPlayMethod::Transcode => "Transcoding",
    }
}

pub fn readable_transcode_reason(reason: &str) -> String {
    // A space at every lower-to-upper boundary, lower case, first letter capital.
    let mut spaced = String::with_capacity(reason.len() + 8);
    let mut previous_lower = false;
    for c in reason.chars() {
        if previous_lower && c.is_ascii_uppercase() {
            spaced.push(' ');
        }
        previous_lower = c.is_ascii_lowercase();
        spaced.push(c);
    }
    let lower = spaced.to_lowercase();
    let mut chars = lower.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}
