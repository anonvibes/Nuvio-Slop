package com.nuvio.app.features.simkl

import com.nuvio.app.core.time.EpisodeReleaseDatePlatform

internal object SimklPlatformClock {
    fun nowEpochMs(): Long = EpisodeReleaseDatePlatform.nowEpochMs()
}

internal expect object SimklPkceCrypto {
    fun secureRandomBytes(size: Int): ByteArray
    fun sha256(value: ByteArray): ByteArray
}

internal expect object SimklAuthStorage {
    fun loadMetadataPayload(): String?
    fun saveMetadataPayload(payload: String)
    fun loadAccessToken(): String?
    fun saveAccessToken(value: String?)
    fun loadCodeVerifier(): String?
    fun saveCodeVerifier(value: String?)
    fun removeProfile(profileId: Int)
}
