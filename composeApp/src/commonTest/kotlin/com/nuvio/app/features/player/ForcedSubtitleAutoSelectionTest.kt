package com.nuvio.app.features.player

import kotlin.test.Test
import kotlin.test.assertEquals

class ForcedSubtitleAutoSelectionTest {
    @Test
    fun wrongLanguageForcedTrackIsTurnedOffWhileAddonSubtitlesLoad() {
        // The player auto-selected a Russian forced track (container default flag).
        val controller = RecordingController(
            tracks = englishAudio,
            subtitles = listOf(
                subtitleTrack(index = 0, language = "eng", isForced = false),
                subtitleTrack(index = 1, language = "rus", isForced = true, isSelected = true),
            ),
        )
        val runtime = runtime(controller).apply { isLoadingAddonSubtitles = true }

        runtime.refreshTracks()
        runtime.refreshTracks()

        assertEquals(listOf(-1), controller.subtitleSelections)
        assertEquals(-1, runtime.selectedSubtitleIndex)
    }

    @Test
    fun matchingForcedTrackIsKeptWhileAddonSubtitlesLoad() {
        val controller = RecordingController(
            tracks = englishAudio,
            subtitles = listOf(
                subtitleTrack(index = 0, language = "eng", isForced = false),
                subtitleTrack(index = 1, language = "eng", isForced = true, isSelected = true),
            ),
        )
        val runtime = runtime(controller).apply { isLoadingAddonSubtitles = true }

        runtime.refreshTracks()
        runtime.refreshTracks()

        assertEquals(1, runtime.selectedSubtitleIndex)
    }

    private fun runtime(controller: RecordingController) =
        PlayerScreenRuntime(
            testPlayerScreenArgs().copy(
                title = "Test movie",
                sourceUrl = "https://example.com/video.mkv",
                providerName = "Test provider",
                streamTitle = "Test stream",
                videoId = "tt-forced-subtitle-test",
                parentMetaId = "tt-forced-subtitle-test",
            ),
        ).apply {
            playerController = controller
            playbackSnapshot = PlayerPlaybackSnapshot(isLoading = false, isPlaying = true)
            playerSettingsUiState = PlayerSettingsUiState(
                preferredAudioLanguage = "en",
                preferredSubtitleLanguage = "en",
                subtitleStyle = SubtitleStyleState.DEFAULT.copy(useForcedSubtitles = true),
            )
            trackPreferenceRestoreApplied = true
        }

    private val englishAudio = listOf(AudioTrack(0, "1", "English", "eng", true))

    private fun subtitleTrack(
        index: Int,
        language: String,
        isForced: Boolean,
        isSelected: Boolean = false,
    ) = SubtitleTrack(
        index = index,
        id = "track-$index",
        label = "Track $index",
        language = language,
        isSelected = isSelected,
        isForced = isForced,
    )

}
