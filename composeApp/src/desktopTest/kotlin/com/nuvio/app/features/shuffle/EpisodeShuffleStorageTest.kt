package com.nuvio.app.features.shuffle

import com.nuvio.app.core.storage.DesktopStorage
import com.nuvio.app.core.storage.PlatformLocalAccountDataCleaner
import com.nuvio.app.features.profiles.ProfileRepository
import kotlin.test.BeforeTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class EpisodeShuffleStorageTest {
    private val profileId get() = ProfileRepository.activeProfileId

    @BeforeTest
    fun initialize() {
        DesktopStorage.wipe()
        EpisodeShuffleRepository.clearLocalState()
    }

    @Test
    fun settingsSurviveReloadAndGlobalPause() {
        assertTrue(EpisodeShuffleRepository.setAvailable(true))
        assertTrue(EpisodeShuffleRepository.save("show", EpisodeShuffleSettings(true, true), profileId))
        EpisodeShuffleRepository.clearLocalState()
        EpisodeShuffleRepository.ensureLoaded()
        assertTrue(EpisodeShuffleRepository.uiState.value.settings("show", "series").enabled)
        assertTrue(EpisodeShuffleRepository.setAvailable(false))
        assertFalse(EpisodeShuffleRepository.uiState.value.settings("show", "series").enabled)
        EpisodeShuffleRepository.setAvailable(true)
        assertEquals(EpisodeShuffleSettings(true, true), EpisodeShuffleRepository.uiState.value.settings("show", "series"))
    }

    @Test
    fun savingAnotherProfileDoesNotChangeActiveSettings() {
        EpisodeShuffleRepository.setAvailable(true)
        EpisodeShuffleRepository.save("show", EpisodeShuffleSettings(true, false), profileId)
        EpisodeShuffleRepository.save("show", EpisodeShuffleSettings(true, true), profileId + 1)
        assertFalse(EpisodeShuffleRepository.uiState.value.shows.getValue("show").includeWatched)
        assertTrue(EpisodeShuffleRepository.readProfile(profileId + 1).shows.getValue("show").includeWatched)
        EpisodeShuffleRepository.save("show", EpisodeShuffleSettings(false, true), profileId + 1)
        assertTrue(EpisodeShuffleRepository.uiState.value.settings("show", "series").enabled)
    }

    @Test
    fun accountWipeRemovesStoredShuffleSettings() {
        EpisodeShuffleRepository.setAvailable(true)
        EpisodeShuffleRepository.save("show", EpisodeShuffleSettings(true, true), profileId)
        PlatformLocalAccountDataCleaner.wipe()
        EpisodeShuffleRepository.clearLocalState()
        EpisodeShuffleRepository.ensureLoaded()
        assertEquals(EpisodeShuffleProfile(), EpisodeShuffleRepository.uiState.value)
    }
}
