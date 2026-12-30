package com.nuvio.app.features.player

import com.nuvio.app.core.build.AppFeaturePolicy
import com.nuvio.app.isDesktop
import com.nuvio.app.features.player.skip.AutoSkipSegmentType
import com.nuvio.app.features.player.skip.NextEpisodeThresholdMode
import com.nuvio.app.features.streams.StreamAutoPlayMode
import com.nuvio.app.features.streams.StreamAutoPlaySource
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlin.math.abs

val STREAM_AUTO_PLAY_TIMEOUT_VALUES: List<Int> = listOf(
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 15, 20, 25, 30, Int.MAX_VALUE
)

/**
 * Snaps [value] to the nearest allowed timeout value in [STREAM_AUTO_PLAY_TIMEOUT_VALUES].
 * Ties break to the lower value. Negative values snap to 0.
 */
fun snapToAllowedTimeout(value: Int): Int =
    STREAM_AUTO_PLAY_TIMEOUT_VALUES.minBy { abs(value.toLong() - it) }

data class PlayerSettingsUiState(
    val useLegacyPlayerLayout: Boolean = false,
    val showLoadingOverlay: Boolean = true,
    val showPlayerLoadingStatus: Boolean = true,
    val pauseOverlayEnabled: Boolean = true,
    val seekPreviewEnabled: Boolean = true,
    val showParentalGuide: Boolean = true,
    val resizeMode: PlayerResizeMode = PlayerResizeMode.Fit,
    val holdToSpeedEnabled: Boolean = true,
    val holdToSpeedValue: Float = 2f,
    val touchGesturesEnabled: Boolean = true,
    val externalPlayerEnabled: Boolean = false,
    val externalPlayerForwardSubtitles: Boolean = false,
    val externalPlayerId: String? = ExternalPlayerPlatform.defaultPlayerId(),
    val externalPlayerApp: ExternalPlayerApp? = null,
    val preferredAudioLanguage: String = AudioLanguageOption.DEVICE,
    val secondaryPreferredAudioLanguage: String? = null,
    val preferredSubtitleLanguage: String = SubtitleLanguageOption.NONE,
    val secondaryPreferredSubtitleLanguage: String? = null,
    val subtitleStyle: SubtitleStyleState = SubtitleStyleState.DEFAULT,
    val assSubtitleStyle: SubtitleStyleState = SubtitleStyleState.DEFAULT,
    val streamReuseLastLinkEnabled: Boolean = false,
    val streamReuseLastLinkCacheHours: Int = 24,
    val androidPlaybackEngine: AndroidPlaybackEngine = AndroidPlaybackEngine.ExoPlayer,
    val autoSwitchPlaybackEngineOnError: Boolean = true,
    val streamAutoPlayFallbackOnFailure: Boolean = false,
    val streamAutoPlayFallbackMaxSources: Int = DEFAULT_SOURCE_FALLBACK_MAX_SOURCES,
    val streamAutoPlayFallbackStartupTimeoutSeconds: Int = DEFAULT_SOURCE_STARTUP_TIMEOUT_SECONDS,
    val androidExoChaptersEnabled: Boolean = isDesktop,
    val chapterTitleEnabled: Boolean = true,
    val rememberAudioDelayPerDevice: Boolean = true,
    val persistAudioAmplification: Boolean = false,
    val audioAmplificationDb: Int = 0,
    val downmixEnabled: Boolean = false,
    val centerMixLevelDb: Int = 0,
    val nightMode: NightMode = NightMode.OFF,
    val decoderPriority: Int = 1,
    val streamAutoPlayMode: StreamAutoPlayMode = StreamAutoPlayMode.MANUAL,
    val streamAutoPlaySource: StreamAutoPlaySource = StreamAutoPlaySource.ALL_SOURCES,
    val streamAutoPlaySelectedAddons: Set<String> = emptySet(),
    val streamAutoPlaySelectedPlugins: Set<String> = emptySet(),
    val streamAutoPlayRegex: String = "",
    val streamAutoPlayTimeoutSeconds: Int = 3,
    val skipIntroEnabled: Boolean = true,
    val autoSkipSegmentTypes: Set<AutoSkipSegmentType> = emptySet(),
    val animeSkipEnabled: Boolean = false,
    val animeSkipClientId: String = "",
    val introDbApiKey: String = "",
    val introSubmitEnabled: Boolean = false,
    val streamAutoPlayNextEpisodeEnabled: Boolean = false,
    val streamAutoPlayNextEpisodeFallbackEnabled: Boolean = true,
    val streamAutoPlayPreferBingeGroup: Boolean = true,
    val streamAutoPlayReuseBingeGroup: Boolean = false,
    val nextEpisodeThresholdMode: NextEpisodeThresholdMode = NextEpisodeThresholdMode.PERCENTAGE,
    val nextEpisodeThresholdPercent: Float = 99f,
    val nextEpisodeThresholdMinutesBeforeEnd: Float = 2f,
    val preloadNextEpisodeSources: Boolean = false,
    val stillWatchingEnabled: Boolean = false,
    val stillWatchingEpisodeThreshold: Int = DEFAULT_STILL_WATCHING_EPISODE_THRESHOLD,
    val useLibass: Boolean = !isDesktop,
    val nvidiaRtxSuperResolutionEnabled: Boolean = false,
    val nvidiaRtxHdrEnabled: Boolean = false,
)

/** How many further sources falling back may try after the auto-selected one fails, by default and at most. */
const val DEFAULT_SOURCE_FALLBACK_MAX_SOURCES = 3
val SOURCE_FALLBACK_MAX_SOURCES_RANGE = 1..10

/** How long a source may take to start before falling back treats it as failed, by default and the allowed range, in seconds. */
const val DEFAULT_SOURCE_STARTUP_TIMEOUT_SECONDS = 15
val SOURCE_STARTUP_TIMEOUT_SECONDS_RANGE = 5..45
const val SOURCE_STARTUP_TIMEOUT_SECONDS_STEP = 5

/**
 * Falling back to the next matching source applies only while auto source selection picks the
 * stream and the internal player plays it.
 */
val PlayerSettingsUiState.streamAutoPlayFallbackActive: Boolean
    get() = streamAutoPlayFallbackOnFailure &&
        streamAutoPlayMode != StreamAutoPlayMode.MANUAL &&
        !externalPlayerEnabled

object PlayerSettingsRepository {
    private val _uiState = MutableStateFlow(PlayerSettingsUiState())
    val uiState: StateFlow<PlayerSettingsUiState> = _uiState.asStateFlow()

    private var hasLoaded = false
    private var loadedProfileId: Int? = null
    private var useLegacyPlayerLayout = false
    private var showLoadingOverlay = true
    private var showPlayerLoadingStatus = true
    private var pauseOverlayEnabled = true
    private var seekPreviewEnabled = true
    private var showParentalGuide = true
    private var resizeMode = PlayerResizeMode.Fit
    private var holdToSpeedEnabled = true
    private var holdToSpeedValue = 2f
    private var touchGesturesEnabled = true
    private var externalPlayerEnabled = false
    private var externalPlayerForwardSubtitles = false
    private var externalPlayerApp: ExternalPlayerApp? = null
    private var externalPlayerId: String? = ExternalPlayerPlatform.defaultPlayerId()
    private var preferredAudioLanguage = AudioLanguageOption.DEVICE
    private var secondaryPreferredAudioLanguage: String? = null
    private var preferredSubtitleLanguage = SubtitleLanguageOption.NONE
    private var secondaryPreferredSubtitleLanguage: String? = null
    private var subtitleStyle = SubtitleStyleState.DEFAULT
    private var assSubtitleStyle = SubtitleStyleState.DEFAULT
    private var streamReuseLastLinkEnabled = false
    private var streamReuseLastLinkCacheHours = 24
    private var androidPlaybackEngine = AndroidPlaybackEngine.ExoPlayer
    private var autoSwitchPlaybackEngineOnError = true
    private var streamAutoPlayFallbackOnFailure = false
    private var streamAutoPlayFallbackMaxSources = DEFAULT_SOURCE_FALLBACK_MAX_SOURCES
    private var streamAutoPlayFallbackStartupTimeoutSeconds = DEFAULT_SOURCE_STARTUP_TIMEOUT_SECONDS
    private var androidExoChaptersEnabled = isDesktop
    private var chapterTitleEnabled = true
    private var rememberAudioDelayPerDevice = true
    private var persistAudioAmplification = false
    private var audioAmplificationDb = 0
    private var downmixEnabled = false
    private var centerMixLevelDb = 0
    private var nightMode = NightMode.OFF
    private var decoderPriority = 1
    private var streamAutoPlayMode = StreamAutoPlayMode.MANUAL
    private var streamAutoPlaySource = StreamAutoPlaySource.ALL_SOURCES
    private var streamAutoPlaySelectedAddons: Set<String> = emptySet()
    private var streamAutoPlaySelectedPlugins: Set<String> = emptySet()
    private var streamAutoPlayRegex = ""
    private var streamAutoPlayTimeoutSeconds = 3
    private var skipIntroEnabled = true
    private var autoSkipSegmentTypes: Set<AutoSkipSegmentType> = emptySet()
    private var animeSkipEnabled = false
    private var animeSkipClientId = ""
    private var introDbApiKey = ""
    private var introSubmitEnabled = false
    private var streamAutoPlayNextEpisodeEnabled = false
    private var streamAutoPlayNextEpisodeFallbackEnabled = true
    private var streamAutoPlayPreferBingeGroup = true
    private var streamAutoPlayReuseBingeGroup = false
    private var nextEpisodeThresholdMode = NextEpisodeThresholdMode.PERCENTAGE
    private var nextEpisodeThresholdPercent = 99f
    private var nextEpisodeThresholdMinutesBeforeEnd = 2f
    private var preloadNextEpisodeSources = false
    private var stillWatchingEnabled = false
    private var stillWatchingEpisodeThreshold = DEFAULT_STILL_WATCHING_EPISODE_THRESHOLD
    private var useLibass = !isDesktop
    private var nvidiaRtxSuperResolutionEnabled = false
    private var nvidiaRtxHdrEnabled = false

    fun ensureLoaded() {
        if (hasLoaded && loadedProfileId == com.nuvio.app.features.profiles.ProfileRepository.activeProfileId) return
        loadFromDisk()
    }

    fun onProfileChanged() {
        loadFromDisk()
    }

    fun clearLocalState() {
        hasLoaded = false
        useLegacyPlayerLayout = false
        showLoadingOverlay = true
        showPlayerLoadingStatus = true
        pauseOverlayEnabled = true
        seekPreviewEnabled = true
        showParentalGuide = true
        resizeMode = PlayerResizeMode.Fit
        holdToSpeedEnabled = true
        holdToSpeedValue = 2f
        touchGesturesEnabled = true
        externalPlayerEnabled = false
        externalPlayerForwardSubtitles = false
        externalPlayerApp = null
        externalPlayerId = ExternalPlayerPlatform.defaultPlayerId()
        preferredAudioLanguage = AudioLanguageOption.DEVICE
        secondaryPreferredAudioLanguage = null
        preferredSubtitleLanguage = SubtitleLanguageOption.NONE
        secondaryPreferredSubtitleLanguage = null
        subtitleStyle = SubtitleStyleState.DEFAULT
        assSubtitleStyle = SubtitleStyleState.DEFAULT
        streamReuseLastLinkEnabled = false
        streamReuseLastLinkCacheHours = 24
        androidPlaybackEngine = AndroidPlaybackEngine.ExoPlayer
        autoSwitchPlaybackEngineOnError = true
        streamAutoPlayFallbackOnFailure = false
        streamAutoPlayFallbackMaxSources = DEFAULT_SOURCE_FALLBACK_MAX_SOURCES
        streamAutoPlayFallbackStartupTimeoutSeconds = DEFAULT_SOURCE_STARTUP_TIMEOUT_SECONDS
        androidExoChaptersEnabled = isDesktop
        chapterTitleEnabled = true
        rememberAudioDelayPerDevice = true
        persistAudioAmplification = false
        audioAmplificationDb = 0
        downmixEnabled = false
        centerMixLevelDb = 0
        nightMode = NightMode.OFF
        decoderPriority = 1
        streamAutoPlayMode = StreamAutoPlayMode.MANUAL
        streamAutoPlaySource = StreamAutoPlaySource.ALL_SOURCES
        streamAutoPlaySelectedAddons = emptySet()
        streamAutoPlaySelectedPlugins = emptySet()
        streamAutoPlayRegex = ""
        streamAutoPlayTimeoutSeconds = 3
        skipIntroEnabled = true
        autoSkipSegmentTypes = emptySet()
        animeSkipEnabled = false
        animeSkipClientId = ""
        introDbApiKey = ""
        introSubmitEnabled = false
        streamAutoPlayNextEpisodeEnabled = false
        streamAutoPlayNextEpisodeFallbackEnabled = true
        streamAutoPlayPreferBingeGroup = true
        streamAutoPlayReuseBingeGroup = false
        nextEpisodeThresholdMode = NextEpisodeThresholdMode.PERCENTAGE
        nextEpisodeThresholdPercent = 99f
        nextEpisodeThresholdMinutesBeforeEnd = 2f
        preloadNextEpisodeSources = false
        stillWatchingEnabled = false
        stillWatchingEpisodeThreshold = DEFAULT_STILL_WATCHING_EPISODE_THRESHOLD
        useLibass = !isDesktop
        nvidiaRtxSuperResolutionEnabled = false
        nvidiaRtxHdrEnabled = false
        publish()
    }

    private fun loadFromDisk() {
        hasLoaded = true
        loadedProfileId = com.nuvio.app.features.profiles.ProfileRepository.activeProfileId
        useLegacyPlayerLayout = PlayerSettingsStorage.loadUseLegacyPlayerLayout() ?: false
        showLoadingOverlay = PlayerSettingsStorage.loadShowLoadingOverlay() ?: true
        showPlayerLoadingStatus = PlayerSettingsStorage.loadShowPlayerLoadingStatus() ?: true
        pauseOverlayEnabled = PlayerSettingsStorage.loadPauseOverlayEnabled() ?: true
        seekPreviewEnabled = PlayerSettingsStorage.loadSeekPreviewEnabled() ?: true
        showParentalGuide = PlayerSettingsStorage.loadShowParentalGuide() ?: true
        resizeMode = PlayerSettingsStorage.loadResizeMode()
            ?.let { runCatching { PlayerResizeMode.valueOf(it) }.getOrNull() }
            ?: PlayerResizeMode.Fit
        holdToSpeedEnabled = PlayerSettingsStorage.loadHoldToSpeedEnabled() ?: true
        holdToSpeedValue = PlayerSettingsStorage.loadHoldToSpeedValue() ?: 2f
        touchGesturesEnabled = PlayerSettingsStorage.loadTouchGesturesEnabled() ?: true
        externalPlayerEnabled = if (AppFeaturePolicy.externalPlayerSupported) {
            PlayerSettingsStorage.loadExternalPlayerEnabled() ?: false
        } else {
            false
        }
        externalPlayerForwardSubtitles = if (AppFeaturePolicy.externalPlayerSupported) {
            PlayerSettingsStorage.loadExternalPlayerForwardSubtitles() ?: false
        } else {
            false
        }
        externalPlayerId = PlayerSettingsStorage.loadExternalPlayerId()
            ?: ExternalPlayerPlatform.defaultPlayerId()
        if (isDesktop) {
            val installed = ExternalPlayerPlatform.availablePlayers()
            val selected = installed.firstOrNull { it.id == externalPlayerId }
            if (selected == null) externalPlayerEnabled = false
            externalPlayerApp = selected ?: installed.firstOrNull()
            externalPlayerId = externalPlayerApp?.id
        }
        preferredAudioLanguage =
            normalizeLanguageCode(PlayerSettingsStorage.loadPreferredAudioLanguage())
                ?: AudioLanguageOption.DEVICE
        secondaryPreferredAudioLanguage =
            normalizeLanguageCode(PlayerSettingsStorage.loadSecondaryPreferredAudioLanguage())
        preferredSubtitleLanguage =
            normalizeLanguageCode(PlayerSettingsStorage.loadPreferredSubtitleLanguage())
                ?: SubtitleLanguageOption.NONE
        secondaryPreferredSubtitleLanguage =
            normalizeLanguageCode(PlayerSettingsStorage.loadSecondaryPreferredSubtitleLanguage())
        subtitleStyle = SubtitleStyleState(
            textColor = subtitleColorFromStorage(PlayerSettingsStorage.loadSubtitleTextColor())
                ?: SubtitleStyleState.DEFAULT.textColor,
            backgroundColor = subtitleColorFromStorage(PlayerSettingsStorage.loadSubtitleBackgroundColor())
                ?: SubtitleStyleState.DEFAULT.backgroundColor,
            outlineColor = subtitleColorFromStorage(PlayerSettingsStorage.loadSubtitleOutlineColor())
                ?: SubtitleStyleState.DEFAULT.outlineColor,
            outlineEnabled = PlayerSettingsStorage.loadSubtitleOutlineEnabled()
                ?: SubtitleStyleState.DEFAULT.outlineEnabled,
            outlineWidth = (PlayerSettingsStorage.loadSubtitleOutlineWidth()
                ?: SubtitleStyleState.DEFAULT.outlineWidth).coerceIn(subtitleOutlineWidthRange),
            bold = PlayerSettingsStorage.loadSubtitleBold()
                ?: SubtitleStyleState.DEFAULT.bold,
            fontSizeSp = (PlayerSettingsStorage.loadSubtitleFontSizeSp()
                ?: SubtitleStyleState.DEFAULT.fontSizeSp).coerceIn(subtitleFontSizeRangeSp),
            bottomOffset = PlayerSettingsStorage.loadSubtitleBottomOffset()
                ?: SubtitleStyleState.DEFAULT.bottomOffset,
            stripSdh = PlayerSettingsStorage.loadSubtitleStripSdh()
                ?: SubtitleStyleState.DEFAULT.stripSdh,
            useForcedSubtitles = PlayerSettingsStorage.loadSubtitleUseForcedSubtitles()
                ?: SubtitleStyleState.DEFAULT.useForcedSubtitles,
            showOnlyPreferredLanguages = PlayerSettingsStorage.loadSubtitleShowOnlyPreferredLanguages()
                ?: SubtitleStyleState.DEFAULT.showOnlyPreferredLanguages,
            appearance = decodeSubtitleAppearance(PlayerSettingsStorage.loadSubtitleAppearance()),
        )
        assSubtitleStyle = decodeAssSubtitleStyle(PlayerSettingsStorage.loadAssSubtitleStyle())
        streamReuseLastLinkEnabled = PlayerSettingsStorage.loadStreamReuseLastLinkEnabled() ?: false
        streamReuseLastLinkCacheHours = PlayerSettingsStorage.loadStreamReuseLastLinkCacheHours() ?: 24
        androidPlaybackEngine = PlayerSettingsStorage.loadAndroidPlaybackEngine()
            ?.let { runCatching { AndroidPlaybackEngine.valueOf(it) }.getOrNull() }
            ?: AndroidPlaybackEngine.ExoPlayer
        autoSwitchPlaybackEngineOnError = PlayerSettingsStorage.loadAutoSwitchPlaybackEngineOnError() ?: true
        streamAutoPlayFallbackOnFailure = PlayerSettingsStorage.loadStreamAutoPlayFallbackOnFailure() ?: false
        streamAutoPlayFallbackMaxSources = PlayerSettingsStorage.loadStreamAutoPlayFallbackMaxSources()
            ?.coerceIn(SOURCE_FALLBACK_MAX_SOURCES_RANGE)
            ?: DEFAULT_SOURCE_FALLBACK_MAX_SOURCES
        streamAutoPlayFallbackStartupTimeoutSeconds = PlayerSettingsStorage.loadStreamAutoPlayFallbackStartupTimeoutSeconds()
            ?.coerceIn(SOURCE_STARTUP_TIMEOUT_SECONDS_RANGE)
            ?: DEFAULT_SOURCE_STARTUP_TIMEOUT_SECONDS
        androidExoChaptersEnabled = PlayerSettingsStorage.loadAndroidExoChaptersEnabled() ?: isDesktop
        chapterTitleEnabled = PlayerSettingsStorage.loadChapterTitleEnabled() ?: true
        rememberAudioDelayPerDevice = PlayerSettingsStorage.loadRememberAudioDelayPerDevice() ?: true
        persistAudioAmplification = PlayerSettingsStorage.loadPersistAudioAmplification() ?: false
        audioAmplificationDb = (PlayerSettingsStorage.loadAudioAmplificationDb() ?: 0)
            .coerceIn(AUDIO_AMPLIFICATION_MIN_DB, AUDIO_AMPLIFICATION_MAX_DB)
        downmixEnabled = PlayerSettingsStorage.loadDownmixEnabled() ?: false
        centerMixLevelDb = (PlayerSettingsStorage.loadCenterMixLevelDb() ?: 0)
            .coerceIn(CENTER_MIX_LEVEL_MIN_DB, CENTER_MIX_LEVEL_MAX_DB)
        nightMode = NightMode.fromSettingValue(PlayerSettingsStorage.loadNightMode())
        decoderPriority = PlayerSettingsStorage.loadDecoderPriority() ?: 1
        streamAutoPlayMode = PlayerSettingsStorage.loadStreamAutoPlayMode()
            ?.let { runCatching { StreamAutoPlayMode.valueOf(it) }.getOrNull() }
            ?: StreamAutoPlayMode.MANUAL
        streamAutoPlaySource = PlayerSettingsStorage.loadStreamAutoPlaySource()
            ?.let { runCatching { StreamAutoPlaySource.valueOf(it) }.getOrNull() }
            ?: StreamAutoPlaySource.ALL_SOURCES
        streamAutoPlaySelectedAddons = PlayerSettingsStorage.loadStreamAutoPlaySelectedAddons() ?: emptySet()
        streamAutoPlaySelectedPlugins = PlayerSettingsStorage.loadStreamAutoPlaySelectedPlugins() ?: emptySet()
        if (!AppFeaturePolicy.pluginsEnabled) {
            val normalizedSource = normalizeStreamAutoPlaySource(streamAutoPlaySource)
            if (normalizedSource != streamAutoPlaySource) {
                streamAutoPlaySource = normalizedSource
                PlayerSettingsStorage.saveStreamAutoPlaySource(normalizedSource.name)
            }
            if (streamAutoPlaySelectedPlugins.isNotEmpty()) {
                streamAutoPlaySelectedPlugins = emptySet()
                PlayerSettingsStorage.saveStreamAutoPlaySelectedPlugins(emptySet())
            }
        }
        streamAutoPlayRegex = PlayerSettingsStorage.loadStreamAutoPlayRegex() ?: ""
        streamAutoPlayTimeoutSeconds = PlayerSettingsStorage.loadStreamAutoPlayTimeoutSeconds() ?: 3
        // Legacy migration: 11 was the old sentinel for "unlimited"
        if (streamAutoPlayTimeoutSeconds == 11) {
            streamAutoPlayTimeoutSeconds = Int.MAX_VALUE
            PlayerSettingsStorage.saveStreamAutoPlayTimeoutSeconds(streamAutoPlayTimeoutSeconds)
        } else if (streamAutoPlayTimeoutSeconds !in STREAM_AUTO_PLAY_TIMEOUT_VALUES) {
            streamAutoPlayTimeoutSeconds = snapToAllowedTimeout(streamAutoPlayTimeoutSeconds)
            PlayerSettingsStorage.saveStreamAutoPlayTimeoutSeconds(streamAutoPlayTimeoutSeconds)
        }
        skipIntroEnabled = PlayerSettingsStorage.loadSkipIntroEnabled() ?: true
        autoSkipSegmentTypes = PlayerSettingsStorage.loadAutoSkipSegmentTypes()
            ?.mapNotNull(AutoSkipSegmentType::fromStoredValue)?.toSet() ?: buildSet {
                if (PlayerSettingsStorage.loadAutoSkipMovieCredits() == true) add(AutoSkipSegmentType.MOVIE_CREDITS)
            }
        animeSkipEnabled = PlayerSettingsStorage.loadAnimeSkipEnabled() ?: false
        animeSkipClientId = PlayerSettingsStorage.loadAnimeSkipClientId() ?: ""
        introDbApiKey = PlayerSettingsStorage.loadIntroDbApiKey() ?: ""
        introSubmitEnabled = PlayerSettingsStorage.loadIntroSubmitEnabled() ?: false
        streamAutoPlayNextEpisodeEnabled = PlayerSettingsStorage.loadStreamAutoPlayNextEpisodeEnabled() ?: false
        streamAutoPlayNextEpisodeFallbackEnabled = PlayerSettingsStorage.loadStreamAutoPlayNextEpisodeFallbackEnabled() ?: true
        streamAutoPlayPreferBingeGroup = PlayerSettingsStorage.loadStreamAutoPlayPreferBingeGroup() ?: true
        streamAutoPlayReuseBingeGroup = PlayerSettingsStorage.loadStreamAutoPlayReuseBingeGroup() ?: false
        nextEpisodeThresholdMode = PlayerSettingsStorage.loadNextEpisodeThresholdMode()
            ?.let { runCatching { NextEpisodeThresholdMode.valueOf(it) }.getOrNull() }
            ?: NextEpisodeThresholdMode.PERCENTAGE
        nextEpisodeThresholdPercent = PlayerSettingsStorage.loadNextEpisodeThresholdPercent() ?: 99f
        nextEpisodeThresholdMinutesBeforeEnd = PlayerSettingsStorage.loadNextEpisodeThresholdMinutesBeforeEnd() ?: 2f
        preloadNextEpisodeSources = PlayerSettingsStorage.loadPreloadNextEpisodeSources() ?: false
        stillWatchingEnabled = PlayerSettingsStorage.loadStillWatchingEnabled() ?: false
        stillWatchingEpisodeThreshold = (
            PlayerSettingsStorage.loadStillWatchingEpisodeThreshold() ?: DEFAULT_STILL_WATCHING_EPISODE_THRESHOLD
        ).coerceIn(MIN_STILL_WATCHING_EPISODE_THRESHOLD, MAX_STILL_WATCHING_EPISODE_THRESHOLD)
        useLibass = PlayerSettingsStorage.loadUseLibass() ?: !isDesktop
        nvidiaRtxSuperResolutionEnabled = PlayerSettingsStorage.loadNvidiaRtxSuperResolutionEnabled() ?: false
        nvidiaRtxHdrEnabled = PlayerSettingsStorage.loadNvidiaRtxHdrEnabled() ?: false
        publish()
    }

    fun setShowLoadingOverlay(enabled: Boolean) {
        ensureLoaded()
        if (showLoadingOverlay == enabled) return
        showLoadingOverlay = enabled
        publish()
        PlayerSettingsStorage.saveShowLoadingOverlay(enabled)
    }

    fun setShowPlayerLoadingStatus(enabled: Boolean) {
        ensureLoaded()
        if (showPlayerLoadingStatus == enabled) return
        showPlayerLoadingStatus = enabled
        publish()
        PlayerSettingsStorage.saveShowPlayerLoadingStatus(enabled)
    }

    fun setPauseOverlayEnabled(enabled: Boolean) {
        ensureLoaded()
        if (pauseOverlayEnabled == enabled) return
        pauseOverlayEnabled = enabled
        publish()
        PlayerSettingsStorage.savePauseOverlayEnabled(enabled)
    }

    fun setSeekPreviewEnabled(enabled: Boolean) {
        ensureLoaded()
        if (seekPreviewEnabled == enabled) return
        seekPreviewEnabled = enabled
        publish()
        PlayerSettingsStorage.saveSeekPreviewEnabled(enabled)
    }

    fun setShowParentalGuide(enabled: Boolean) {
        ensureLoaded()
        if (showParentalGuide == enabled) return
        showParentalGuide = enabled
        publish()
        PlayerSettingsStorage.saveShowParentalGuide(enabled)
    }

    fun setResizeMode(mode: PlayerResizeMode) {
        ensureLoaded()
        if (resizeMode == mode) return
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        resizeMode = mode
        publish()
        PlayerSettingsStorage.saveResizeMode(mode.name)
    }

    fun setHoldToSpeedEnabled(enabled: Boolean) {
        ensureLoaded()
        if (holdToSpeedEnabled == enabled) return
        holdToSpeedEnabled = enabled
        publish()
        PlayerSettingsStorage.saveHoldToSpeedEnabled(enabled)
    }

    fun setHoldToSpeedValue(speed: Float) {
        ensureLoaded()
        val normalized = speed.coerceIn(1f, 4f)
        if (holdToSpeedValue == normalized) return
        holdToSpeedValue = normalized
        publish()
        PlayerSettingsStorage.saveHoldToSpeedValue(normalized)
    }

    fun setExternalPlayerEnabled(enabled: Boolean) {
        ensureLoaded()
        val normalizedEnabled = enabled && AppFeaturePolicy.externalPlayerSupported
        if (normalizedEnabled && isDesktop) {
            val installed = ExternalPlayerPlatform.availablePlayers()
            val player = if (externalPlayerId == null) installed.firstOrNull() else installed.find { it.id == externalPlayerId }
            externalPlayerApp = player ?: return
            externalPlayerId = player.id
            PlayerSettingsStorage.saveExternalPlayerId(player.id)
        } else if (normalizedEnabled && externalPlayerId.isNullOrBlank()) {
            externalPlayerId = ExternalPlayerPlatform.defaultPlayerId()
                ?: ExternalPlayerPlatform.availablePlayers().firstOrNull()?.id
            PlayerSettingsStorage.saveExternalPlayerId(externalPlayerId)
        }
        if (externalPlayerEnabled == normalizedEnabled) {
            publish()
            return
        }
        externalPlayerEnabled = normalizedEnabled
        publish()
        if (AppFeaturePolicy.externalPlayerSupported) {
            PlayerSettingsStorage.saveExternalPlayerEnabled(normalizedEnabled)
        }
    }

    fun setExternalPlayerId(playerId: String?) {
        ensureLoaded()
        val normalized = playerId?.takeIf { it.isNotBlank() }
        if (externalPlayerId == normalized) return
        if (isDesktop) {
            externalPlayerApp = ExternalPlayerPlatform.availablePlayers().firstOrNull { it.id == normalized }
        }
        externalPlayerId = normalized
        publish()
        PlayerSettingsStorage.saveExternalPlayerId(normalized)
    }

    fun setExternalPlayerForwardSubtitles(enabled: Boolean) {
        ensureLoaded()
        val normalizedEnabled = enabled && AppFeaturePolicy.externalPlayerSupported
        if (externalPlayerForwardSubtitles == normalizedEnabled) return
        externalPlayerForwardSubtitles = normalizedEnabled
        publish()
        if (AppFeaturePolicy.externalPlayerSupported) {
            PlayerSettingsStorage.saveExternalPlayerForwardSubtitles(normalizedEnabled)
        }
    }

    fun setPreferredAudioLanguage(language: String) {
        ensureLoaded()
        val normalized = normalizeLanguageCode(language) ?: AudioLanguageOption.DEVICE
        if (preferredAudioLanguage == normalized) return
        preferredAudioLanguage = normalized
        publish()
        PlayerSettingsStorage.savePreferredAudioLanguage(normalized)
    }

    fun setSecondaryPreferredAudioLanguage(language: String?) {
        ensureLoaded()
        val normalized = normalizeLanguageCode(language)
        if (secondaryPreferredAudioLanguage == normalized) return
        secondaryPreferredAudioLanguage = normalized
        publish()
        PlayerSettingsStorage.saveSecondaryPreferredAudioLanguage(normalized)
    }

    fun setPreferredSubtitleLanguage(language: String) {
        ensureLoaded()
        val normalized = normalizeLanguageCode(language) ?: SubtitleLanguageOption.NONE
        if (preferredSubtitleLanguage == normalized) return
        preferredSubtitleLanguage = normalized
        clearShowOnlyPreferredWithoutLanguage()
        publish()
        PlayerSettingsStorage.savePreferredSubtitleLanguage(normalized)
    }

    fun setSecondaryPreferredSubtitleLanguage(language: String?) {
        ensureLoaded()
        val normalized = normalizeLanguageCode(language)
        if (secondaryPreferredSubtitleLanguage == normalized) return
        secondaryPreferredSubtitleLanguage = normalized
        clearShowOnlyPreferredWithoutLanguage()
        publish()
        PlayerSettingsStorage.saveSecondaryPreferredSubtitleLanguage(normalized)
    }

    private fun clearShowOnlyPreferredWithoutLanguage() {
        if (!subtitleStyle.showOnlyPreferredLanguages) return
        if (hasPreferredSubtitleLanguage(preferredSubtitleLanguage, secondaryPreferredSubtitleLanguage)) return
        subtitleStyle = subtitleStyle.copy(showOnlyPreferredLanguages = false)
        PlayerSettingsStorage.saveSubtitleShowOnlyPreferredLanguages(false)
    }

    private fun SubtitleStyleState.withClampedValues() = copy(
        fontSizeSp = fontSizeSp.coerceIn(subtitleFontSizeRangeSp),
        outlineWidth = outlineWidth.coerceIn(subtitleOutlineWidthRange),
        bottomOffset = bottomOffset.coerceIn(0, 200),
        appearance = appearance.normalized(),
    )

    fun setSubtitleStyle(style: SubtitleStyleState) {
        ensureLoaded()
        val normalized = style.withClampedValues()
        if (subtitleStyle == normalized) return
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        subtitleStyle = normalized
        publish()
        PlayerSettingsStorage.saveSubtitleTextColor(normalized.textColor.toStorageHexString())
        PlayerSettingsStorage.saveSubtitleBackgroundColor(normalized.backgroundColor.toStorageHexString())
        PlayerSettingsStorage.saveSubtitleAppearance(normalized.appearance.encode())
        PlayerSettingsStorage.saveSubtitleOutlineColor(normalized.outlineColor.toStorageHexString())
        PlayerSettingsStorage.saveSubtitleOutlineEnabled(normalized.outlineEnabled)
        PlayerSettingsStorage.saveSubtitleOutlineWidth(normalized.outlineWidth)
        PlayerSettingsStorage.saveSubtitleBold(normalized.bold)
        PlayerSettingsStorage.saveSubtitleFontSizeSp(normalized.fontSizeSp)
        PlayerSettingsStorage.saveSubtitleBottomOffset(normalized.bottomOffset)
        PlayerSettingsStorage.saveSubtitleStripSdh(normalized.stripSdh)
        PlayerSettingsStorage.saveSubtitleUseForcedSubtitles(normalized.useForcedSubtitles)
        PlayerSettingsStorage.saveSubtitleShowOnlyPreferredLanguages(normalized.showOnlyPreferredLanguages)
    }

    fun setAssSubtitleStyle(style: SubtitleStyleState) {
        ensureLoaded()
        setSubtitleStyle(
            subtitleStyle.copy(
                stripSdh = style.stripSdh,
                useForcedSubtitles = style.useForcedSubtitles,
                showOnlyPreferredLanguages = style.showOnlyPreferredLanguages,
            ),
        )
        val normalized = style.withClampedValues()
        if (assSubtitleStyle == normalized) return
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        assSubtitleStyle = normalized
        publish()
        PlayerSettingsStorage.saveAssSubtitleStyle(normalized.encodeAssStyle())
    }

    fun setStreamReuseLastLinkEnabled(enabled: Boolean) {
        ensureLoaded()
        if (streamReuseLastLinkEnabled == enabled) return
        streamReuseLastLinkEnabled = enabled
        publish()
        PlayerSettingsStorage.saveStreamReuseLastLinkEnabled(enabled)
    }

    fun setStreamReuseLastLinkCacheHours(hours: Int) {
        ensureLoaded()
        if (streamReuseLastLinkCacheHours == hours) return
        streamReuseLastLinkCacheHours = hours
        publish()
        PlayerSettingsStorage.saveStreamReuseLastLinkCacheHours(hours)
    }

    fun setStreamAutoPlayFallbackOnFailure(enabled: Boolean) {
        ensureLoaded()
        if (streamAutoPlayFallbackOnFailure == enabled) return
        streamAutoPlayFallbackOnFailure = enabled
        publish()
        PlayerSettingsStorage.saveStreamAutoPlayFallbackOnFailure(enabled)
    }

    fun setStreamAutoPlayFallbackMaxSources(count: Int) {
        ensureLoaded()
        val normalized = count.coerceIn(SOURCE_FALLBACK_MAX_SOURCES_RANGE)
        if (streamAutoPlayFallbackMaxSources == normalized) return
        streamAutoPlayFallbackMaxSources = normalized
        publish()
        PlayerSettingsStorage.saveStreamAutoPlayFallbackMaxSources(normalized)
    }

    fun setStreamAutoPlayFallbackStartupTimeoutSeconds(seconds: Int) {
        ensureLoaded()
        val normalized = seconds.coerceIn(SOURCE_STARTUP_TIMEOUT_SECONDS_RANGE)
        if (streamAutoPlayFallbackStartupTimeoutSeconds == normalized) return
        streamAutoPlayFallbackStartupTimeoutSeconds = normalized
        publish()
        PlayerSettingsStorage.saveStreamAutoPlayFallbackStartupTimeoutSeconds(normalized)
    }

    fun setAndroidExoChaptersEnabled(enabled: Boolean) {
        ensureLoaded()
        if (androidExoChaptersEnabled == enabled) return
        androidExoChaptersEnabled = enabled
        publish()
        PlayerSettingsStorage.saveAndroidExoChaptersEnabled(enabled)
    }

    fun setChapterTitleEnabled(enabled: Boolean) {
        ensureLoaded()
        if (chapterTitleEnabled == enabled) return
        chapterTitleEnabled = enabled
        publish()
        PlayerSettingsStorage.saveChapterTitleEnabled(enabled)
    }

    fun setRememberAudioDelayPerDevice(enabled: Boolean) {
        ensureLoaded()
        if (rememberAudioDelayPerDevice == enabled) return
        rememberAudioDelayPerDevice = enabled
        publish()
        PlayerSettingsStorage.saveRememberAudioDelayPerDevice(enabled)
    }

    fun setPersistAudioAmplification(enabled: Boolean) {
        ensureLoaded()
        if (persistAudioAmplification == enabled) return
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        persistAudioAmplification = enabled
        publish()
        PlayerSettingsStorage.savePersistAudioAmplification(enabled)
    }

    fun setAudioAmplificationDb(db: Int) {
        ensureLoaded()
        val clamped = db.coerceIn(AUDIO_AMPLIFICATION_MIN_DB, AUDIO_AMPLIFICATION_MAX_DB)
        if (audioAmplificationDb == clamped) return
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        audioAmplificationDb = clamped
        publish()
        PlayerSettingsStorage.saveAudioAmplificationDb(clamped)
    }

    fun setCenterMixLevelDb(db: Int) {
        ensureLoaded()
        val clamped = db.coerceIn(CENTER_MIX_LEVEL_MIN_DB, CENTER_MIX_LEVEL_MAX_DB)
        if (centerMixLevelDb == clamped) return
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        centerMixLevelDb = clamped
        publish()
        PlayerSettingsStorage.saveCenterMixLevelDb(clamped)
    }

    fun setNightMode(mode: NightMode) {
        ensureLoaded()
        if (nightMode == mode) return
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        nightMode = mode
        publish()
        PlayerSettingsStorage.saveNightMode(mode.settingValue)
    }

    fun setDecoderPriority(priority: Int) {
        ensureLoaded()
        if (decoderPriority == priority) return
        decoderPriority = priority
        publish()
        PlayerSettingsStorage.saveDecoderPriority(priority)
    }

    fun setStreamAutoPlayMode(mode: StreamAutoPlayMode) {
        ensureLoaded()
        if (streamAutoPlayMode == mode) return
        streamAutoPlayMode = mode
        publish()
        PlayerSettingsStorage.saveStreamAutoPlayMode(mode.name)
    }

    fun setStreamAutoPlaySource(source: StreamAutoPlaySource) {
        ensureLoaded()
        val normalizedSource = normalizeStreamAutoPlaySource(source)
        if (streamAutoPlaySource == normalizedSource) return
        streamAutoPlaySource = normalizedSource
        publish()
        PlayerSettingsStorage.saveStreamAutoPlaySource(normalizedSource.name)
    }

    fun setStreamAutoPlaySelectedAddons(addons: Set<String>) {
        ensureLoaded()
        if (streamAutoPlaySelectedAddons == addons) return
        streamAutoPlaySelectedAddons = addons
        publish()
        PlayerSettingsStorage.saveStreamAutoPlaySelectedAddons(addons)
    }

    fun setStreamAutoPlaySelectedPlugins(plugins: Set<String>) {
        ensureLoaded()
        val normalizedPlugins = if (AppFeaturePolicy.pluginsEnabled) plugins else emptySet()
        if (streamAutoPlaySelectedPlugins == normalizedPlugins) return
        streamAutoPlaySelectedPlugins = normalizedPlugins
        publish()
        PlayerSettingsStorage.saveStreamAutoPlaySelectedPlugins(normalizedPlugins)
    }

    fun setStreamAutoPlayRegex(regex: String) {
        ensureLoaded()
        if (streamAutoPlayRegex == regex) return
        streamAutoPlayRegex = regex
        publish()
        PlayerSettingsStorage.saveStreamAutoPlayRegex(regex)
    }

    fun setStreamAutoPlayTimeoutSeconds(seconds: Int) {
        ensureLoaded()
        if (streamAutoPlayTimeoutSeconds == seconds) return
        streamAutoPlayTimeoutSeconds = seconds
        publish()
        PlayerSettingsStorage.saveStreamAutoPlayTimeoutSeconds(seconds)
    }

    fun setSkipIntroEnabled(enabled: Boolean) = com.nuvio.app.features.profiles.ProfileRepository.settingsGuard.withLock {
        ensureLoaded()
        if (skipIntroEnabled == enabled) return@withLock
        skipIntroEnabled = enabled
        PlayerSettingsStorage.saveSkipIntroEnabled(enabled)
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        publish()
    }

    fun setAutoSkipSegmentTypeEnabled(segmentType: AutoSkipSegmentType, enabled: Boolean) = com.nuvio.app.features.profiles.ProfileRepository.settingsGuard.withLock {
        ensureLoaded()
        val updated = if (enabled) autoSkipSegmentTypes + segmentType else autoSkipSegmentTypes - segmentType
        if (autoSkipSegmentTypes == updated) return@withLock
        autoSkipSegmentTypes = updated
        PlayerSettingsStorage.saveAutoSkipSegmentTypes(updated.mapTo(linkedSetOf()) { it.storedValue })
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        publish()
    }

    fun setAnimeSkipEnabled(enabled: Boolean) = com.nuvio.app.features.profiles.ProfileRepository.settingsGuard.withLock {
        ensureLoaded()
        if (animeSkipEnabled == enabled) return@withLock
        animeSkipEnabled = enabled
        PlayerSettingsStorage.saveAnimeSkipEnabled(enabled)
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        publish()
    }

    fun setAnimeSkipClientId(clientId: String) = com.nuvio.app.features.profiles.ProfileRepository.settingsGuard.withLock {
        ensureLoaded()
        if (animeSkipClientId == clientId) return@withLock
        com.nuvio.app.core.sync.ProviderCredentialSync.recordLocalEdit(com.nuvio.app.core.sync.ProviderCredentialIds.ANIMESKIP, clientId.trim())
        animeSkipClientId = clientId
        PlayerSettingsStorage.saveAnimeSkipClientId(clientId)
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        publish()
    }

    fun setIntroDbApiKey(apiKey: String) = com.nuvio.app.features.profiles.ProfileRepository.settingsGuard.withLock {
        ensureLoaded()
        if (introDbApiKey == apiKey) return@withLock
        com.nuvio.app.core.sync.ProviderCredentialSync.recordLocalEdit(com.nuvio.app.core.sync.ProviderCredentialIds.INTRODB, apiKey.trim())
        introDbApiKey = apiKey
        PlayerSettingsStorage.saveIntroDbApiKey(apiKey)
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        publish()
    }

    fun setIntroSubmitEnabled(enabled: Boolean) = com.nuvio.app.features.profiles.ProfileRepository.settingsGuard.withLock {
        ensureLoaded()
        if (introSubmitEnabled == enabled) return@withLock
        introSubmitEnabled = enabled
        PlayerSettingsStorage.saveIntroSubmitEnabled(enabled)
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        publish()
    }

    fun setStreamAutoPlayNextEpisodeEnabled(enabled: Boolean) {
        ensureLoaded()
        if (streamAutoPlayNextEpisodeEnabled == enabled) return
        streamAutoPlayNextEpisodeEnabled = enabled
        PlayerSettingsStorage.saveStreamAutoPlayNextEpisodeEnabled(enabled)
        // Without a pending marker a cloud pull can overwrite this edit with the old remote value.
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        publish()
    }

    fun setStreamAutoPlayNextEpisodeFallbackEnabled(enabled: Boolean) {
        ensureLoaded()
        if (streamAutoPlayNextEpisodeFallbackEnabled == enabled) return
        streamAutoPlayNextEpisodeFallbackEnabled = enabled
        PlayerSettingsStorage.saveStreamAutoPlayNextEpisodeFallbackEnabled(enabled)
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        publish()
    }

    fun setStreamAutoPlayPreferBingeGroup(enabled: Boolean) {
        ensureLoaded()
        if (streamAutoPlayPreferBingeGroup == enabled) return
        streamAutoPlayPreferBingeGroup = enabled
        PlayerSettingsStorage.saveStreamAutoPlayPreferBingeGroup(enabled)
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        publish()
    }

    fun setStreamAutoPlayReuseBingeGroup(enabled: Boolean) {
        ensureLoaded()
        if (streamAutoPlayReuseBingeGroup == enabled) return
        streamAutoPlayReuseBingeGroup = enabled
        PlayerSettingsStorage.saveStreamAutoPlayReuseBingeGroup(enabled)
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        publish()
    }

    fun setNextEpisodeThresholdMode(mode: NextEpisodeThresholdMode) {
        ensureLoaded()
        if (nextEpisodeThresholdMode == mode) return
        nextEpisodeThresholdMode = mode
        publish()
        PlayerSettingsStorage.saveNextEpisodeThresholdMode(mode.name)
    }

    fun setNextEpisodeThresholdPercent(percent: Float) {
        ensureLoaded()
        if (nextEpisodeThresholdPercent == percent) return
        nextEpisodeThresholdPercent = percent
        publish()
        PlayerSettingsStorage.saveNextEpisodeThresholdPercent(percent)
    }

    fun setNextEpisodeThresholdMinutesBeforeEnd(minutes: Float) {
        ensureLoaded()
        if (nextEpisodeThresholdMinutesBeforeEnd == minutes) return
        nextEpisodeThresholdMinutesBeforeEnd = minutes
        publish()
        PlayerSettingsStorage.saveNextEpisodeThresholdMinutesBeforeEnd(minutes)
    }

    fun setPreloadNextEpisodeSources(enabled: Boolean) {
        ensureLoaded()
        if (preloadNextEpisodeSources == enabled) return
        preloadNextEpisodeSources = enabled
        publish()
        PlayerSettingsStorage.savePreloadNextEpisodeSources(enabled)
    }

    fun setStillWatchingEnabled(enabled: Boolean) {
        ensureLoaded()
        if (stillWatchingEnabled == enabled) return
        stillWatchingEnabled = enabled
        publish()
        PlayerSettingsStorage.saveStillWatchingEnabled(enabled)
    }

    fun setStillWatchingEpisodeThreshold(threshold: Int) {
        ensureLoaded()
        val clamped = threshold.coerceIn(MIN_STILL_WATCHING_EPISODE_THRESHOLD, MAX_STILL_WATCHING_EPISODE_THRESHOLD)
        if (stillWatchingEpisodeThreshold == clamped) return
        stillWatchingEpisodeThreshold = clamped
        publish()
        PlayerSettingsStorage.saveStillWatchingEpisodeThreshold(clamped)
    }

    fun setUseLibass(enabled: Boolean) {
        ensureLoaded()
        if (useLibass == enabled) return
        useLibass = enabled
        publish()
        PlayerSettingsStorage.saveUseLibass(enabled)
    }

    fun setNvidiaRtxSuperResolutionEnabled(enabled: Boolean) {
        ensureLoaded()
        if (nvidiaRtxSuperResolutionEnabled == enabled) return
        nvidiaRtxSuperResolutionEnabled = enabled
        publish()
        PlayerSettingsStorage.saveNvidiaRtxSuperResolutionEnabled(enabled)
    }

    fun setNvidiaRtxHdrEnabled(enabled: Boolean) {
        ensureLoaded()
        if (nvidiaRtxHdrEnabled == enabled) return
        nvidiaRtxHdrEnabled = enabled
        publish()
        PlayerSettingsStorage.saveNvidiaRtxHdrEnabled(enabled)
    }


    private fun publish() {
        _uiState.value = PlayerSettingsUiState(
            useLegacyPlayerLayout = useLegacyPlayerLayout,
            showLoadingOverlay = showLoadingOverlay,
            showPlayerLoadingStatus = showPlayerLoadingStatus,
            pauseOverlayEnabled = pauseOverlayEnabled,
            seekPreviewEnabled = seekPreviewEnabled,
            showParentalGuide = showParentalGuide,
            resizeMode = resizeMode,
            holdToSpeedEnabled = holdToSpeedEnabled,
            holdToSpeedValue = holdToSpeedValue,
            touchGesturesEnabled = touchGesturesEnabled,
            externalPlayerEnabled = externalPlayerEnabled && AppFeaturePolicy.externalPlayerSupported,
            externalPlayerForwardSubtitles = externalPlayerForwardSubtitles &&
                externalPlayerApp?.supportsPlaybackOptions != false && AppFeaturePolicy.externalPlayerSupported,
            externalPlayerId = externalPlayerId,
            externalPlayerApp = externalPlayerApp,
            preferredAudioLanguage = preferredAudioLanguage,
            secondaryPreferredAudioLanguage = secondaryPreferredAudioLanguage,
            preferredSubtitleLanguage = preferredSubtitleLanguage,
            secondaryPreferredSubtitleLanguage = secondaryPreferredSubtitleLanguage,
            subtitleStyle = subtitleStyle,
            assSubtitleStyle = assSubtitleStyle.copy(
                stripSdh = subtitleStyle.stripSdh,
                useForcedSubtitles = subtitleStyle.useForcedSubtitles,
                showOnlyPreferredLanguages = subtitleStyle.showOnlyPreferredLanguages,
            ),
            streamReuseLastLinkEnabled = streamReuseLastLinkEnabled,
            streamReuseLastLinkCacheHours = streamReuseLastLinkCacheHours,
            androidPlaybackEngine = androidPlaybackEngine,
            autoSwitchPlaybackEngineOnError = autoSwitchPlaybackEngineOnError,
            streamAutoPlayFallbackOnFailure = streamAutoPlayFallbackOnFailure,
            streamAutoPlayFallbackMaxSources = streamAutoPlayFallbackMaxSources,
            streamAutoPlayFallbackStartupTimeoutSeconds = streamAutoPlayFallbackStartupTimeoutSeconds,
            androidExoChaptersEnabled = androidExoChaptersEnabled,
            chapterTitleEnabled = chapterTitleEnabled,
            rememberAudioDelayPerDevice = rememberAudioDelayPerDevice,
            persistAudioAmplification = persistAudioAmplification,
            audioAmplificationDb = audioAmplificationDb,
            downmixEnabled = downmixEnabled,
            centerMixLevelDb = centerMixLevelDb,
            nightMode = nightMode,
            decoderPriority = decoderPriority,
            streamAutoPlayMode = streamAutoPlayMode,
            streamAutoPlaySource = streamAutoPlaySource,
            streamAutoPlaySelectedAddons = streamAutoPlaySelectedAddons,
            streamAutoPlaySelectedPlugins = streamAutoPlaySelectedPlugins,
            streamAutoPlayRegex = streamAutoPlayRegex,
            streamAutoPlayTimeoutSeconds = streamAutoPlayTimeoutSeconds,
            skipIntroEnabled = skipIntroEnabled,
            autoSkipSegmentTypes = autoSkipSegmentTypes,
            animeSkipEnabled = animeSkipEnabled,
            animeSkipClientId = animeSkipClientId,
            introDbApiKey = introDbApiKey,
            introSubmitEnabled = introSubmitEnabled,
            streamAutoPlayNextEpisodeEnabled = streamAutoPlayNextEpisodeEnabled,
            streamAutoPlayNextEpisodeFallbackEnabled = streamAutoPlayNextEpisodeFallbackEnabled,
            streamAutoPlayPreferBingeGroup = streamAutoPlayPreferBingeGroup,
            streamAutoPlayReuseBingeGroup = streamAutoPlayReuseBingeGroup,
            nextEpisodeThresholdMode = nextEpisodeThresholdMode,
            nextEpisodeThresholdPercent = nextEpisodeThresholdPercent,
            nextEpisodeThresholdMinutesBeforeEnd = nextEpisodeThresholdMinutesBeforeEnd,
            preloadNextEpisodeSources = preloadNextEpisodeSources,
            stillWatchingEnabled = stillWatchingEnabled,
            stillWatchingEpisodeThreshold = stillWatchingEpisodeThreshold,
            useLibass = useLibass,
            nvidiaRtxSuperResolutionEnabled = nvidiaRtxSuperResolutionEnabled,
            nvidiaRtxHdrEnabled = nvidiaRtxHdrEnabled,
        )
    }

    private fun normalizeStreamAutoPlaySource(source: StreamAutoPlaySource): StreamAutoPlaySource {
        return if (!AppFeaturePolicy.pluginsEnabled && source == StreamAutoPlaySource.ENABLED_PLUGINS_ONLY) {
            StreamAutoPlaySource.ALL_SOURCES
        } else {
            source
        }
    }
}
