package com.nuvio.app.features.details

import com.nuvio.app.core.storage.DesktopStorage
import com.nuvio.app.core.storage.ProfileScopedKey
import kotlin.test.AfterTest
import kotlin.test.BeforeTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class RatingsSettingsTest {
    @BeforeTest
    fun initialize() {
        DesktopStorage.wipe()
        MetaScreenSettingsRepository.clearLocalState()
    }

    @AfterTest
    fun clearState() {
        MetaScreenSettingsRepository.clearLocalState()
    }

    @Test
    fun choicesPersistIndependentlyAndRoundTripThroughTheProfilePayload() {
        MetaScreenSettingsRepository.setShowOverallRatings(false)
        MetaScreenSettingsRepository.setEpisodeRatingsVisibility(EpisodeRatingsVisibility.HIDE_UNWATCHED_EPISODES)
        val payload = MetaScreenSettingsStorage.loadPayload()!!

        MetaScreenSettingsRepository.resetToDefaults()
        assertTrue(MetaScreenSettingsRepository.uiState.value.showOverallRatings)
        assertEquals(EpisodeRatingsVisibility.SHOW_ALL, MetaScreenSettingsRepository.uiState.value.episodeRatingsVisibility)

        MetaScreenSettingsStorage.savePayload(payload)
        MetaScreenSettingsRepository.onProfileChanged()
        assertFalse(MetaScreenSettingsRepository.uiState.value.showOverallRatings)
        assertEquals(EpisodeRatingsVisibility.HIDE_UNWATCHED_EPISODES, MetaScreenSettingsRepository.uiState.value.episodeRatingsVisibility)

        MetaScreenSettingsRepository.setShowOverallRatings(true)
        MetaScreenSettingsRepository.onProfileChanged()
        assertTrue(MetaScreenSettingsRepository.uiState.value.showOverallRatings)
        assertEquals(EpisodeRatingsVisibility.HIDE_UNWATCHED_EPISODES, MetaScreenSettingsRepository.uiState.value.episodeRatingsVisibility)
    }

    @Test
    fun olderAndUnknownPayloadsKeepRatingsVisibleWithoutResettingOtherPreferences() {
        MetaScreenSettingsStorage.savePayload("""{"blur_unwatched_episodes":true}""")
        MetaScreenSettingsRepository.onProfileChanged()
        assertTrue(MetaScreenSettingsRepository.uiState.value.showOverallRatings)
        assertTrue(MetaScreenSettingsRepository.uiState.value.blurUnwatchedEpisodes)
        assertEquals(EpisodeRatingsVisibility.SHOW_ALL, MetaScreenSettingsRepository.uiState.value.episodeRatingsVisibility)

        MetaScreenSettingsStorage.savePayload("""{"episode_ratings_visibility":"future","show_overall_ratings":false}""")
        MetaScreenSettingsRepository.onProfileChanged()
        assertFalse(MetaScreenSettingsRepository.uiState.value.showOverallRatings)
        assertEquals(EpisodeRatingsVisibility.SHOW_ALL, MetaScreenSettingsRepository.uiState.value.episodeRatingsVisibility)
    }

    @Test
    fun savingRatingsDoesNotChangeAnotherProfilesPayload() {
        val preferences = DesktopStorage.store("nuvio_meta_screen_settings")
        val otherProfileKey = ProfileScopedKey.of("meta_screen_settings_payload", 99)
        val otherPayload = """{"show_overall_ratings":true,"episode_ratings_visibility":"SHOW_ALL"}"""
        preferences.putString(otherProfileKey, otherPayload)

        MetaScreenSettingsRepository.setShowOverallRatings(false)
        MetaScreenSettingsRepository.setEpisodeRatingsVisibility(EpisodeRatingsVisibility.HIDE_EPISODES)
        MetaScreenSettingsRepository.onProfileChanged()

        assertFalse(MetaScreenSettingsRepository.uiState.value.showOverallRatings)
        assertEquals(EpisodeRatingsVisibility.HIDE_EPISODES, MetaScreenSettingsRepository.uiState.value.episodeRatingsVisibility)
        assertEquals(otherPayload, preferences.getString(otherProfileKey))
    }
}
