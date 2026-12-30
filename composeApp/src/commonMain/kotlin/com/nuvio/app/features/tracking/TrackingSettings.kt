package com.nuvio.app.features.tracking

import com.nuvio.app.features.library.LibrarySourceMode
import com.nuvio.app.features.profiles.ProfileRepository
import com.nuvio.app.features.simkl.DEFAULT_SIMKL_ANIME_ID_PREFERENCE
import com.nuvio.app.features.simkl.SimklAnimeIdPreference
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.serialization.Serializable
import kotlinx.serialization.decodeFromString
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

private const val DEFAULT_STORED_DAYS_CAP = 60
private const val RETIRED_SOURCE = "TRAKT"

@Serializable
enum class MoreLikeThisSourcePreference {
    TMDB,
    SIMKL;

    companion object {
        fun fromStorage(value: String?): MoreLikeThisSourcePreference =
            entries.firstOrNull { it.name == value } ?: DEFAULT_MORE_LIKE_THIS_SOURCE
    }
}

val DEFAULT_MORE_LIKE_THIS_SOURCE: MoreLikeThisSourcePreference = MoreLikeThisSourcePreference.TMDB

data class TrackingSettingsUiState(
    val watchProgressSource: WatchProgressSource = DEFAULT_WATCH_PROGRESS_SOURCE,
    val librarySourceMode: LibrarySourceMode = DEFAULT_LIBRARY_SOURCE_MODE,
    val moreLikeThisSource: MoreLikeThisSourcePreference = DEFAULT_MORE_LIKE_THIS_SOURCE,
    val simklAnimeIdPreference: SimklAnimeIdPreference = DEFAULT_SIMKL_ANIME_ID_PREFERENCE,
    val ratingSource: TrackingProviderId? = null,
)

@Serializable
private data class StoredTrackingSettings(
    val watchProgressSource: String? = null,
    val continueWatchingDaysCap: Int = DEFAULT_STORED_DAYS_CAP,
    val librarySourceMode: String? = null,
    val moreLikeThisSource: String? = null,
    val simklAnimeIdPreference: String? = null,
    val ratingSource: String? = null,
)

object TrackingSettingsRepository {
    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
    }

    private val _uiState = MutableStateFlow(TrackingSettingsUiState())
    val uiState: StateFlow<TrackingSettingsUiState> = _uiState.asStateFlow()

    private var hasLoaded = false
    // Not used here; written back so other apps sharing this record keep their value.
    private var storedDaysCap = DEFAULT_STORED_DAYS_CAP
    // A saved Trakt choice reads as the default here, but is written back until that setting is changed.
    private var retiredWatchProgressSource: String? = null
    private var retiredLibrarySourceMode: String? = null
    private var retiredMoreLikeThisSource: String? = null

    fun ensureLoaded() {
        if (hasLoaded) return
        loadFromDisk()
    }

    fun onProfileChanged() {
        loadFromDisk()
    }

    fun clearLocalState() {
        hasLoaded = false
        storedDaysCap = DEFAULT_STORED_DAYS_CAP
        forgetRetiredSources()
        _uiState.value = TrackingSettingsUiState()
    }

    fun setWatchProgressSource(
        source: WatchProgressSource,
        profileId: Int = ProfileRepository.activeProfileId,
    ) {
        ensureLoaded()
        if (_uiState.value.watchProgressSource == source) return
        val nextState = _uiState.value.copy(watchProgressSource = source)
        retiredWatchProgressSource = null
        persist(nextState)
        _uiState.value = nextState
    }

    fun setLibrarySourceMode(mode: LibrarySourceMode) {
        ensureLoaded()
        if (_uiState.value.librarySourceMode == mode) return
        _uiState.value = _uiState.value.copy(librarySourceMode = mode)
        retiredLibrarySourceMode = null
        persist()
    }

    fun setMoreLikeThisSource(source: MoreLikeThisSourcePreference) {
        ensureLoaded()
        if (_uiState.value.moreLikeThisSource == source) return
        _uiState.value = _uiState.value.copy(moreLikeThisSource = source)
        retiredMoreLikeThisSource = null
        persist()
    }

    fun setSimklAnimeIdPreference(preference: SimklAnimeIdPreference) {
        ensureLoaded()
        if (_uiState.value.simklAnimeIdPreference == preference) return
        _uiState.value = _uiState.value.copy(simklAnimeIdPreference = preference)
        persist()
        com.nuvio.app.features.simkl.SimklSyncRepository.invalidateProjections()
    }

    fun setRatingSource(source: TrackingProviderId?) {
        ensureLoaded()
        if (_uiState.value.ratingSource == source) return
        _uiState.value = _uiState.value.copy(ratingSource = source)
        persist()
    }

    private fun loadFromDisk() {
        hasLoaded = true
        storedDaysCap = DEFAULT_STORED_DAYS_CAP
        forgetRetiredSources()

        val payload = TrackingSettingsStorage.loadPayload().orEmpty().trim()
        if (payload.isEmpty()) {
            _uiState.value = TrackingSettingsUiState()
            return
        }

        val stored = runCatching {
            json.decodeFromString<StoredTrackingSettings>(payload)
        }.getOrNull()

        storedDaysCap = stored?.continueWatchingDaysCap ?: DEFAULT_STORED_DAYS_CAP
        retiredWatchProgressSource = stored?.watchProgressSource?.takeIf { it == RETIRED_SOURCE }
        retiredLibrarySourceMode = stored?.librarySourceMode?.takeIf { it == RETIRED_SOURCE }
        retiredMoreLikeThisSource = stored?.moreLikeThisSource?.takeIf { it == RETIRED_SOURCE }
        _uiState.value = if (stored != null) {
            TrackingSettingsUiState(
                watchProgressSource = WatchProgressSource.fromStorage(stored.watchProgressSource),
                librarySourceMode = librarySourceModeFromStorage(stored.librarySourceMode),
                moreLikeThisSource = MoreLikeThisSourcePreference.fromStorage(stored.moreLikeThisSource),
                simklAnimeIdPreference = SimklAnimeIdPreference.fromStorage(stored.simklAnimeIdPreference),
                ratingSource = TrackingProviderId.fromStorage(stored.ratingSource),
            )
        } else {
            TrackingSettingsUiState()
        }
    }

    private fun forgetRetiredSources() {
        retiredWatchProgressSource = null
        retiredLibrarySourceMode = null
        retiredMoreLikeThisSource = null
    }

    private fun persist(state: TrackingSettingsUiState = _uiState.value) {
        TrackingSettingsStorage.savePayload(
            json.encodeToString(
                StoredTrackingSettings(
                    watchProgressSource = retiredWatchProgressSource ?: state.watchProgressSource.name,
                    continueWatchingDaysCap = storedDaysCap,
                    librarySourceMode = retiredLibrarySourceMode ?: state.librarySourceMode.name,
                    moreLikeThisSource = retiredMoreLikeThisSource ?: state.moreLikeThisSource.name,
                    simklAnimeIdPreference = state.simklAnimeIdPreference.name,
                    ratingSource = state.ratingSource?.storageId,
                ),
            ),
        )
    }
}
