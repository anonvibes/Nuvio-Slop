package com.nuvio.app.features.player

import androidx.compose.ui.Modifier

internal fun testPlayerScreenArgs(subtitleExtras: SubtitleRequestExtras? = null) = PlayerScreenArgs(
    profileId = 1,
    title = "Title",
    sourceUrl = "https://example.com/video.mp4",
    sourceAudioUrl = null,
    sourceHeaders = emptyMap(),
    sourceResponseHeaders = emptyMap(),
    streamType = null,
    providerName = "Provider",
    streamTitle = "Source",
    streamSubtitle = null,
    initialBingeGroup = null,
    pauseDescription = null,
    onBack = {},
    onOpenInExternalPlayer = null,
    onOpenExternalUrl = null,
    modifier = Modifier,
    logo = null,
    poster = null,
    background = null,
    seasonNumber = null,
    episodeNumber = null,
    episodeTitle = null,
    episodeThumbnail = null,
    contentType = "movie",
    videoId = "tt1234567",
    parentMetaId = "tt1234567",
    parentMetaType = "movie",
    providerAddonId = null,
    torrentInfoHash = null,
    torrentFileIdx = null,
    torrentFilename = null,
    torrentTrackers = emptyList(),
    initialPositionMs = 0L,
    initialProgressFraction = null,
    subtitleExtras = subtitleExtras,
)

internal open class RecordingController(
    var tracks: List<AudioTrack> = emptyList(),
    var subtitles: List<SubtitleTrack> = emptyList(),
) : PlayerEngineController {
    val audioSelections = mutableListOf<Int>()
    val audioLanguagePreferences = mutableListOf<List<String>>()
    val subtitleSelections = mutableListOf<Int>()
    val subtitleUrls = mutableListOf<String>()

    override fun getAudioTracks() = tracks
    override fun getSubtitleTracks() = subtitles
    override fun applyAudioLanguagePreferences(languages: List<String>) {
        audioLanguagePreferences += languages
    }
    override fun selectAudioTrack(index: Int) {
        audioSelections += index
        reportAudioSelection(index)
    }
    fun reportAudioSelection(index: Int) {
        tracks = tracks.map { it.copy(isSelected = it.index == index) }
    }
    override fun selectSubtitleTrack(index: Int) {
        subtitleSelections += index
        subtitles = subtitles.map { it.copy(isSelected = it.index == index) }
    }
    override fun setSubtitleUri(url: String) {
        subtitleUrls += url
    }

    override fun play() = Unit
    override fun pause() = Unit
    override fun seekTo(positionMs: Long) = Unit
    override fun seekBy(offsetMs: Long) = Unit
    override fun retry() = Unit
    override fun setPlaybackSpeed(speed: Float) = Unit
    override fun clearExternalSubtitle() = Unit
    override fun clearExternalSubtitleAndSelect(trackIndex: Int) = Unit
}
