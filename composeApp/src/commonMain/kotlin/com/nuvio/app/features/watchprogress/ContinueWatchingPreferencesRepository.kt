package com.nuvio.app.features.watchprogress

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.decodeFromString
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

@Serializable
private data class StoredContinueWatchingPreferences(
    val isVisible: Boolean = true,
    val style: ContinueWatchingSectionStyle = ContinueWatchingSectionStyle.Card,
    val upNextFromFurthestEpisode: Boolean = true,
    @SerialName("use_episode_thumbnails_in_cw")
    val useEpisodeThumbnails: Boolean = true,
    @SerialName("show_unaired_next_up")
    val showUnairedNextUp: Boolean = true,
    @SerialName("blur_continue_watching_next_up")
    val blurNextUp: Boolean = false,
    val dismissedNextUpKeys: Set<String> = emptySet(),
    val showResumePromptOnLaunch: Boolean = true,
    @SerialName("sort_mode")
    val sortMode: ContinueWatchingSortMode = ContinueWatchingSortMode.DEFAULT,
    @SerialName("click_action")
    val clickAction: ContinueWatchingClickAction = ContinueWatchingClickAction.STREAM,
)

object ContinueWatchingPreferencesRepository {
    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
    }

    private val _uiState = MutableStateFlow(ContinueWatchingPreferencesUiState())
    val uiState: StateFlow<ContinueWatchingPreferencesUiState> = _uiState.asStateFlow()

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
        _uiState.value = ContinueWatchingPreferencesUiState()
    }

    private fun loadFromDisk() {
        hasLoaded = true

        val payload = ContinueWatchingPreferencesStorage.loadPayload().orEmpty().trim()
        if (payload.isEmpty()) {
            _uiState.value = ContinueWatchingPreferencesUiState()
            return
        }

        val stored = runCatching {
            json.decodeFromString<StoredContinueWatchingPreferences>(payload)
        }.getOrNull()

        _uiState.value = if (stored != null) {
            ContinueWatchingPreferencesUiState(
                isVisible = stored.isVisible,
                style = stored.style,
                upNextFromFurthestEpisode = stored.upNextFromFurthestEpisode,
                useEpisodeThumbnails = stored.useEpisodeThumbnails,
                showUnairedNextUp = stored.showUnairedNextUp,
                blurNextUp = stored.blurNextUp,
                dismissedNextUpKeys = normalizeDismissedNextUpKeys(stored.dismissedNextUpKeys),
                showResumePromptOnLaunch = stored.showResumePromptOnLaunch,
                sortMode = stored.sortMode,
                clickAction = stored.clickAction,
            )
        } else {
            ContinueWatchingPreferencesUiState()
        }
    }

    fun setVisible(isVisible: Boolean) {
        update { it.copy(isVisible = isVisible) }
    }

    fun setStyle(style: ContinueWatchingSectionStyle) {
        update { it.copy(style = style) }
    }

    fun setUpNextFromFurthestEpisode(enabled: Boolean) {
        update { it.copy(upNextFromFurthestEpisode = enabled) }
    }

    fun setUseEpisodeThumbnails(enabled: Boolean) {
        update { it.copy(useEpisodeThumbnails = enabled) }
    }

    fun setShowUnairedNextUp(enabled: Boolean) {
        update { it.copy(showUnairedNextUp = enabled) }
    }

    fun setBlurNextUp(enabled: Boolean) {
        update { it.copy(blurNextUp = enabled) }
    }

    fun addDismissedNextUpKey(key: String) {
        ensureLoaded()
        val normalizedKey = key.trim().substringBefore("|")
        if (normalizedKey.isBlank()) return
        val current = _uiState.value.dismissedNextUpKeys
        if (normalizedKey in current) return
        _uiState.value = _uiState.value.copy(dismissedNextUpKeys = current + normalizedKey)
        persist()
    }

    fun setShowResumePromptOnLaunch(enabled: Boolean) {
        update { it.copy(showResumePromptOnLaunch = enabled) }
    }

    fun setSortMode(mode: ContinueWatchingSortMode) {
        update { it.copy(sortMode = mode) }
    }

    fun setClickAction(action: ContinueWatchingClickAction) {
        update { it.copy(clickAction = action) }
    }

    fun removeDismissedNextUpKeysForContent(contentId: String) {
        val normalizedContentId = contentId.trim()
        if (normalizedContentId.isBlank()) return
        update { it.copy(dismissedNextUpKeys = it.dismissedNextUpKeys - normalizedContentId) }
    }

    private fun update(transform: (ContinueWatchingPreferencesUiState) -> ContinueWatchingPreferencesUiState) {
        ensureLoaded()
        val next = transform(_uiState.value)
        if (_uiState.value == next) return
        _uiState.value = next
        persist()
    }

    private fun normalizeDismissedNextUpKeys(keys: Set<String>): Set<String> =
        keys.map { it.trim().substringBefore("|") }
            .filter(String::isNotBlank)
            .toSet()

    private fun persist() {
        ContinueWatchingPreferencesStorage.savePayload(
            json.encodeToString(
                StoredContinueWatchingPreferences(
                    isVisible = _uiState.value.isVisible,
                    style = _uiState.value.style,
                    upNextFromFurthestEpisode = _uiState.value.upNextFromFurthestEpisode,
                    useEpisodeThumbnails = _uiState.value.useEpisodeThumbnails,
                    showUnairedNextUp = _uiState.value.showUnairedNextUp,
                    blurNextUp = _uiState.value.blurNextUp,
                    dismissedNextUpKeys = _uiState.value.dismissedNextUpKeys,
                    showResumePromptOnLaunch = _uiState.value.showResumePromptOnLaunch,
                    sortMode = _uiState.value.sortMode,
                    clickAction = _uiState.value.clickAction,
                ),
            ),
        )
    }
}
