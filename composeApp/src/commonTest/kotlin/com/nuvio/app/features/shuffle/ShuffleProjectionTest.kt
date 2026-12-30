package com.nuvio.app.features.shuffle

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class ShuffleProjectionTest {
    private val settings = EpisodeShuffleSettings(enabled = true)
    private val profile = EpisodeShuffleProfile(available = true, shows = mapOf("show" to settings))

    @Test
    fun globalTogglePausesSavedSettingsAndNonSeriesNeverShuffle() {
        assertFalse(profile.copy(available = false).settings("show", "series").enabled)
        assertTrue(profile.settings("show", "tv").enabled)
        assertFalse(profile.settings("show", "movie").enabled)
        assertTrue(profile.copy(available = false).shows.getValue("show").enabled)
    }
}
