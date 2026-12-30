package com.nuvio.app.core.auth

sealed interface AuthState {
    data object Loading : AuthState
    data object Unauthenticated : AuthState
    data class Authenticated(
        val userId: String,
        val email: String?,
        val isAnonymous: Boolean,
        /** Opened from the saved login because it could not be renewed; the cloud is not usable yet. */
        val sessionPending: Boolean = false,
    ) : AuthState
}

val AuthState.isAnonymous: Boolean
    get() = (this as? AuthState.Authenticated)?.isAnonymous == true
