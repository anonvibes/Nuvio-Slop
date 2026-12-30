package com.nuvio.app.features.simkl

import kotlin.io.encoding.Base64
import kotlin.io.encoding.ExperimentalEncodingApi

internal data class SimklPkceMaterial(
    val verifier: String,
    val challenge: String,
    val state: String,
)

internal fun generateSimklPkceMaterial(): SimklPkceMaterial =
    createSimklPkceMaterial(
        verifierEntropy = SimklPkceCrypto.secureRandomBytes(32),
        stateEntropy = SimklPkceCrypto.secureRandomBytes(32),
    )

internal fun createSimklPkceMaterial(
    verifierEntropy: ByteArray,
    stateEntropy: ByteArray,
): SimklPkceMaterial {
    require(verifierEntropy.size >= 32) { "PKCE verifier entropy must be at least 32 bytes" }
    require(stateEntropy.size >= 16) { "OAuth state entropy must be at least 16 bytes" }
    val verifier = verifierEntropy.base64UrlWithoutPadding()
    require(verifier.length in 43..128) { "PKCE verifier must be 43-128 characters" }
    return SimklPkceMaterial(
        verifier = verifier,
        challenge = SimklPkceCrypto.sha256(verifier.encodeToByteArray()).base64UrlWithoutPadding(),
        state = stateEntropy.base64UrlWithoutPadding(),
    )
}

@OptIn(ExperimentalEncodingApi::class)
internal fun ByteArray.base64UrlWithoutPadding(): String =
    Base64.UrlSafe.withPadding(Base64.PaddingOption.ABSENT).encode(this)
