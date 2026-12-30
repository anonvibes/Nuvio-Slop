package com.nuvio.desktop.bridge.features

import com.nuvio.app.features.audiosync.AudioSyncSettings
import com.nuvio.app.features.audiosync.ensureAudioSyncInitialized
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith

class PlaybackAudioSyncSettingsBridgeTest {
    @Test fun audioSyncSettingsRoundTripAndRejectUnsupportedValues() = runBlocking {
        ensureAudioSyncInitialized()
        val previousEnabled = AudioSyncSettings.fallbackEnabled.value
        val previousMode = AudioSyncSettings.samplingMode.value
        suspend fun set(key: String, value: JsonPrimitive) = PlaybackSettingsBridge.dispatch(
            "playbackSettings.set", buildJsonObject { put("key", key); put("value", value) },
        )
        try {
            set("audioSyncEnabled", JsonPrimitive(true))
            set("audioSyncSamplingMode", JsonPrimitive("HIGH"))
            val snapshot = PlaybackSettingsBridge.snapshot()["audioSync"]!!.jsonObject
            assertEquals(true, snapshot["enabled"]!!.jsonPrimitive.boolean)
            assertEquals("HIGH", snapshot["samplingMode"]!!.jsonPrimitive.content)
            assertEquals(true, snapshot["model"]!!.jsonObject["supported"]!!.jsonPrimitive.boolean)
            assertFailsWith<BridgeFeatureException> { set("audioSyncSamplingMode", JsonPrimitive("OFF")) }
            assertFailsWith<BridgeFeatureException> {
                PlaybackSettingsBridge.dispatch("playbackSettings.speechModel", buildJsonObject { put("action", "other") })
            }
            Unit
        } finally {
            AudioSyncSettings.setFallbackEnabled(previousEnabled)
            AudioSyncSettings.setSamplingMode(previousMode)
        }
    }
}
