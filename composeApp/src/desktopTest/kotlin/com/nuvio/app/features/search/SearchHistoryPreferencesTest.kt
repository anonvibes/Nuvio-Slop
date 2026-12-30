package com.nuvio.app.features.search

import com.nuvio.app.core.storage.DesktopStorage
import com.nuvio.app.core.storage.ProfileScopedKey
import kotlin.test.BeforeTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class SearchHistoryPreferencesTest {
    @BeforeTest
    fun initialize() {
        DesktopStorage.wipe()
        SearchHistoryRepository.onProfileChanged()
    }

    @Test
    fun existingHistoryRemainsEnabledWhenNoPreferenceIsSaved() {
        SearchHistoryStorage.savePayload("[\"dune\",\"silo\"]")

        SearchHistoryRepository.onProfileChanged()

        assertTrue(SearchHistoryRepository.enabled.value)
        assertEquals(listOf("dune", "silo"), SearchHistoryRepository.uiState.value)
    }

    @Test
    fun disablingHistorySurvivesReloadAndStopsRecordingUntilReenabled() {
        SearchHistoryRepository.recordSearch("dune")
        SearchHistoryRepository.setEnabled(false)
        assertTrue(SearchHistoryRepository.uiState.value.isEmpty())

        SearchHistoryRepository.onProfileChanged()
        assertFalse(SearchHistoryRepository.enabled.value)
        assertTrue(SearchHistoryRepository.uiState.value.isEmpty())
        SearchHistoryRepository.recordSearch("silo")

        SearchHistoryRepository.setEnabled(true)
        SearchHistoryRepository.onProfileChanged()
        assertTrue(SearchHistoryRepository.enabled.value)
        assertEquals(listOf("dune"), SearchHistoryRepository.uiState.value)

        SearchHistoryRepository.recordSearch("arrival")
        assertEquals(listOf("arrival", "dune"), SearchHistoryRepository.uiState.value)
    }

    @Test
    fun changingPreferenceDoesNotReadOrOverwriteAnotherProfile() {
        val preferences = DesktopStorage.store("nuvio_search_history")
        val otherProfileKey = ProfileScopedKey.of("recent_searches_enabled", 99)
        preferences.putBoolean(otherProfileKey, false)

        SearchHistoryRepository.onProfileChanged()
        assertTrue(SearchHistoryRepository.enabled.value)

        SearchHistoryRepository.setEnabled(false)
        SearchHistoryRepository.setEnabled(true)

        assertEquals(false, preferences.getBoolean(otherProfileKey))
    }
}
