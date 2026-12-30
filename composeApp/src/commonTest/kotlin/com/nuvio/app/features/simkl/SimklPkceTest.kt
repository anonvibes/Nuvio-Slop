package com.nuvio.app.features.simkl

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertIs
import kotlin.test.assertTrue

class SimklPkceTest {
    @Test
    fun `base64 url encoding is unpadded and url safe`() {
        assertEquals("", byteArrayOf().base64UrlWithoutPadding())
        assertEquals("Zg", "f".encodeToByteArray().base64UrlWithoutPadding())
        assertEquals("Zm8", "fo".encodeToByteArray().base64UrlWithoutPadding())
        assertEquals("Zm9v", "foo".encodeToByteArray().base64UrlWithoutPadding())
        assertEquals("-_8", byteArrayOf(0xfb.toByte(), 0xff.toByte()).base64UrlWithoutPadding())
    }

    @Test
    fun `pkce material uses compliant verifier and S256 challenge`() {
        val material = createSimklPkceMaterial(
            verifierEntropy = ByteArray(32) { it.toByte() },
            stateEntropy = ByteArray(32) { (it + 32).toByte() },
        )

        assertEquals(43, material.verifier.length)
        assertEquals("AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8", material.verifier)
        assertEquals("6oZqdX5MOLq_qBJ8vppAnT4fk6AP8UiP9zX8-Rev_9A", material.challenge)
        assertTrue(material.verifier.all { it.isLetterOrDigit() || it in "-._~" })
        assertFalse('=' in material.verifier)
        assertEquals(43, material.challenge.length)
        assertTrue(material.state.length >= 22)
    }
}
