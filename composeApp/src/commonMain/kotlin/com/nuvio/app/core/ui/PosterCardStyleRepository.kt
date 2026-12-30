package com.nuvio.app.core.ui

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.serialization.Serializable
import kotlinx.serialization.decodeFromString
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlin.math.roundToInt

internal const val DefaultPosterCardWidthDp = 126
internal const val DefaultPosterCardHeightDp = 189
internal const val DefaultPosterCardCornerRadiusDp = 12
internal const val DefaultHoverPreviewOpenDelayMillis = 2_000
internal const val MinHoverPreviewOpenDelayMillis = 500
internal const val MaxHoverPreviewOpenDelayMillis = 5_000
internal const val HoverPreviewOpenDelayStepMillis = 500
internal const val DefaultHoverPreviewTrailerStartSeconds = 0
internal const val MinHoverPreviewTrailerStartSeconds = 0
internal const val MaxHoverPreviewTrailerStartSeconds = 5

/** How animated GIF / WebP posters and episode thumbnails play on desktop. */
enum class AnimatedArtworkMode {
    Always,
    OnHover,
    Off,
}

@Serializable
data class PosterCardStyleUiState(
    val widthDp: Int = DefaultPosterCardWidthDp,
    val heightDp: Int = DefaultPosterCardHeightDp,
    val cornerRadiusDp: Int = DefaultPosterCardCornerRadiusDp,
    val catalogLandscapeModeEnabled: Boolean = false,
    val hideLabelsEnabled: Boolean = false,
    val hoverPreviewEnabled: Boolean = true,
    val hoverPreviewOpenDelayMillis: Int = DefaultHoverPreviewOpenDelayMillis,
    val hoverPreviewTrailerEnabled: Boolean = false,
    val hoverPreviewTrailerSoundEnabled: Boolean = false,
    val hoverPreviewTrailerStartSeconds: Int = DefaultHoverPreviewTrailerStartSeconds,
    val homeHeroTrailerEnabled: Boolean = false,
    val alwaysShowLandscapeClearlogo: Boolean = false,
    val animatedArtworkMode: AnimatedArtworkMode = AnimatedArtworkMode.Always,
    val showLibraryBadge: Boolean = false,
)

object PosterCardStyleRepository {
    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
        coerceInputValues = true
    }

    private val _uiState = MutableStateFlow(PosterCardStyleUiState())
    val uiState: StateFlow<PosterCardStyleUiState> = _uiState.asStateFlow()

    private var hasLoaded = false

    fun ensureLoaded() {
        if (hasLoaded) return
        loadFromDisk()
    }

    fun onProfileChanged() {
        loadFromDisk()
    }

    fun clearLocalState() {
        hasLoaded = false
        _uiState.value = PosterCardStyleUiState()
    }

    fun setWidthDp(widthDp: Int) {
        update { it.copy(widthDp = widthDp, heightDp = (widthDp * 3) / 2) }
    }

    fun setCornerRadiusDp(cornerRadiusDp: Int) {
        update { it.copy(cornerRadiusDp = cornerRadiusDp) }
    }

    fun setCatalogLandscapeModeEnabled(enabled: Boolean) {
        update { it.copy(catalogLandscapeModeEnabled = enabled) }
    }

    fun setShowLibraryBadge(enabled: Boolean) {
        update { it.copy(showLibraryBadge = enabled) }
    }

    fun setHideLabelsEnabled(enabled: Boolean) {
        update { it.copy(hideLabelsEnabled = enabled) }
    }

    fun setHoverPreviewEnabled(enabled: Boolean) {
        update { it.copy(hoverPreviewEnabled = enabled) }
    }

    fun setHoverPreviewOpenDelayMillis(delayMillis: Int) {
        update { it.copy(hoverPreviewOpenDelayMillis = normalizeHoverPreviewOpenDelayMillis(delayMillis)) }
    }

    fun setHoverPreviewTrailerEnabled(enabled: Boolean) {
        update { it.copy(hoverPreviewTrailerEnabled = enabled) }
    }

    fun setHoverPreviewTrailerSoundEnabled(enabled: Boolean) {
        update { it.copy(hoverPreviewTrailerSoundEnabled = enabled) }
    }

    fun setHoverPreviewTrailerStartSeconds(startSeconds: Int) {
        update { it.copy(hoverPreviewTrailerStartSeconds = normalizeHoverPreviewTrailerStartSeconds(startSeconds)) }
    }

    fun setAlwaysShowLandscapeClearlogo(enabled: Boolean) {
        update { it.copy(alwaysShowLandscapeClearlogo = enabled) }
    }

    fun setAnimatedArtworkMode(mode: AnimatedArtworkMode) {
        update { it.copy(animatedArtworkMode = mode) }
    }

    private fun update(transform: (PosterCardStyleUiState) -> PosterCardStyleUiState) {
        ensureLoaded()
        val next = transform(_uiState.value)
        if (_uiState.value == next) return
        _uiState.value = next
        persist()
    }

    private fun loadFromDisk() {
        hasLoaded = true

        val payload = PosterCardStyleStorage.loadPayload().orEmpty().trim()
        if (payload.isEmpty()) {
            _uiState.value = PosterCardStyleUiState()
            return
        }

        val stored = runCatching {
            json.decodeFromString<PosterCardStyleUiState>(payload)
        }.getOrNull()

        _uiState.value = if (stored != null) {
            val widthDp = stored.widthDp.takeIf { it > 0 } ?: DefaultPosterCardWidthDp
            stored.copy(
                widthDp = widthDp,
                heightDp = stored.heightDp.takeIf { it > 0 } ?: ((widthDp * 3) / 2),
                cornerRadiusDp = stored.cornerRadiusDp.coerceAtLeast(0),
                hoverPreviewOpenDelayMillis = normalizeHoverPreviewOpenDelayMillis(
                    stored.hoverPreviewOpenDelayMillis,
                ),
                hoverPreviewTrailerStartSeconds = normalizeHoverPreviewTrailerStartSeconds(
                    stored.hoverPreviewTrailerStartSeconds,
                ),
            )
        } else {
            PosterCardStyleUiState()
        }
    }

    private fun persist() {
        PosterCardStyleStorage.savePayload(json.encodeToString(_uiState.value))
    }
}

private fun normalizeHoverPreviewOpenDelayMillis(delayMillis: Int): Int =
    (delayMillis.coerceIn(
        MinHoverPreviewOpenDelayMillis,
        MaxHoverPreviewOpenDelayMillis,
    ) / HoverPreviewOpenDelayStepMillis.toFloat()).roundToInt() * HoverPreviewOpenDelayStepMillis

private fun normalizeHoverPreviewTrailerStartSeconds(startSeconds: Int): Int =
    startSeconds.coerceIn(MinHoverPreviewTrailerStartSeconds, MaxHoverPreviewTrailerStartSeconds)
