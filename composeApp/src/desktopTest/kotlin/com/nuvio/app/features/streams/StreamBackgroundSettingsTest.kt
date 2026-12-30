package com.nuvio.app.features.streams

import com.nuvio.app.core.storage.DesktopStorage
import com.nuvio.app.core.storage.ProfileScopedKey
import com.nuvio.app.core.sync.decodeSyncString
import kotlinx.serialization.json.buildJsonObject
import kotlin.test.AfterTest
import kotlin.test.BeforeTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class StreamBackgroundSettingsTest {
    @BeforeTest
    fun initialize() {
        DesktopStorage.wipe()
        StreamBadgeSettingsRepository.clearLocalState()
    }

    @AfterTest
    fun clearState() {
        StreamBadgeSettingsRepository.clearLocalState()
    }

    @Test
    fun existingProfilesUseTheAppBackgroundByDefault() {
        StreamBadgeSettingsRepository.ensureLoaded()
        assertEquals(StreamBackgroundMode.Normal, StreamBadgeSettingsRepository.uiState.value.backgroundMode)
    }

    @Test
    fun cinematicBackgroundSurvivesReloadAndSettingsSync() {
        StreamBadgeSettingsRepository.setBackgroundMode(StreamBackgroundMode.Cinematic)
        StreamBadgeSettingsRepository.clearLocalState()
        StreamBadgeSettingsRepository.ensureLoaded()
        assertEquals(StreamBackgroundMode.Cinematic, StreamBadgeSettingsRepository.uiState.value.backgroundMode)

        val payload = StreamBadgeSettingsStorage.exportToSyncPayload()
        assertEquals("cinematic", payload.decodeSyncString("stream_background_mode"))
        StreamBadgeSettingsRepository.setBackgroundMode(StreamBackgroundMode.Normal)
        StreamBadgeSettingsStorage.replaceFromSyncPayload(payload)
        StreamBadgeSettingsRepository.onProfileChanged()
        assertEquals(StreamBackgroundMode.Cinematic, StreamBadgeSettingsRepository.uiState.value.backgroundMode)
    }

    @Test
    fun olderSettingsRestoreTheDefaultWithoutChangingOtherProfiles() {
        val preferences = DesktopStorage.store("nuvio_stream_badge_settings")
        val otherProfileKey = ProfileScopedKey.of("stream_background_mode", 99)
        preferences.putString(otherProfileKey, "normal")
        StreamBadgeSettingsRepository.setBackgroundMode(StreamBackgroundMode.Cinematic)

        StreamBadgeSettingsStorage.replaceFromSyncPayload(buildJsonObject {})
        StreamBadgeSettingsRepository.onProfileChanged()

        assertEquals(StreamBackgroundMode.Normal, StreamBadgeSettingsRepository.uiState.value.backgroundMode)
        assertNull(StreamBadgeSettingsStorage.loadStreamBackgroundMode())
        assertEquals("normal", preferences.getString(otherProfileKey))
    }

    @Test
    fun removedAndUnknownBackgroundModesFallBackToNormal() {
        listOf("dominantcolor", "unknown").forEach { mode ->
            StreamBadgeSettingsStorage.saveStreamBackgroundMode(mode)
            StreamBadgeSettingsRepository.onProfileChanged()
            assertEquals(StreamBackgroundMode.Normal, StreamBadgeSettingsRepository.uiState.value.backgroundMode)
        }
    }

}
