package com.nuvio.app.features.tracking

import com.nuvio.app.features.library.LibrarySourceMode
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertContains
import kotlin.test.assertEquals

class RetiredTrackingSourceTest {
    @AfterTest
    fun reset() {
        TrackingSettingsStorage.savePayload("")
        TrackingSettingsRepository.clearLocalState()
    }

    @Test
    fun `a saved Trakt choice reads as the default and is kept until that setting changes`() {
        TrackingSettingsStorage.savePayload(
            """{"watchProgressSource":"TRAKT","librarySourceMode":"TRAKT","moreLikeThisSource":"TRAKT"}""",
        )
        TrackingSettingsRepository.onProfileChanged()

        val state = TrackingSettingsRepository.uiState.value
        assertEquals(WatchProgressSource.NUVIO_SYNC, state.watchProgressSource)
        assertEquals(LibrarySourceMode.LOCAL, state.librarySourceMode)
        assertEquals(MoreLikeThisSourcePreference.TMDB, state.moreLikeThisSource)

        TrackingSettingsRepository.setMoreLikeThisSource(MoreLikeThisSourcePreference.SIMKL)

        val saved = TrackingSettingsStorage.loadPayload().orEmpty()
        assertContains(saved, """"watchProgressSource":"TRAKT"""")
        assertContains(saved, """"librarySourceMode":"TRAKT"""")
        assertContains(saved, """"moreLikeThisSource":"SIMKL"""")
    }
}
