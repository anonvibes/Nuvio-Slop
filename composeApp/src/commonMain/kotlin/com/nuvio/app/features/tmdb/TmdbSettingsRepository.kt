package com.nuvio.app.features.tmdb

import com.nuvio.app.features.watchprogress.ContinueWatchingEnrichmentCache
import com.nuvio.app.core.sync.ProfileSettingsSync
import com.nuvio.app.features.details.MetaDetailsRepository
import com.nuvio.app.features.profiles.ProfileRepository
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

object TmdbSettingsRepository {
    private val _uiState = MutableStateFlow(TmdbSettings())
    val uiState: StateFlow<TmdbSettings> = _uiState.asStateFlow()

    private var hasLoaded = false
    private var loadedProfileId: Int? = null

    fun ensureLoaded() {
        if (hasLoaded && loadedProfileId == ProfileRepository.activeProfileId) return
        loadFromDisk()
    }

    fun onProfileChanged() {
        loadFromDisk()
    }

    fun clearLocalState() {
        hasLoaded = false
        loadedProfileId = null
        _uiState.value = TmdbSettings()
    }

    fun snapshot(): TmdbSettings = ProfileRepository.settingsGuard.withLock {
        ensureLoaded()
        _uiState.value
    }

    /** Called only after KidsScreen has validated the key and saved the kids policy. */
    fun configureKidsProfile(profileId: Int, validatedApiKey: String, enableByDefault: Boolean) {
        if (validatedApiKey.trim().isEmpty()) return
        TmdbSettingsStorage.saveKidsProfileSettings(
            profileId, null,
            enabled = if (enableByDefault) true else null,
            useCredits = if (enableByDefault) false else null,
            useProductions = if (enableByDefault) false else null,
            useNetworks = if (enableByDefault) false else null,
        )
        if (ProfileRepository.activeProfileId == profileId) onProfileChanged()
    }

    fun hasEffectiveAccess(): Boolean = TmdbTransport.hasAccess()

    fun hasProxyAccess(): Boolean = TmdbTransport.hasProxyAccess()

    fun effectiveApiKey(): String = snapshot().apiKey.ifBlank { TmdbConfig.API_KEY }

    fun setEnabled(value: Boolean) = com.nuvio.app.features.profiles.ProfileRepository.settingsGuard.withLock { setEnabledLocked(value) }
    private fun setEnabledLocked(value: Boolean) {
        ensureLoaded()
        if (_uiState.value.enabled == value) return
        TmdbSettingsStorage.saveEnabled(value)
        ProfileSettingsSync.markIntegrationPreferencesChanged()
        _uiState.value = _uiState.value.copy(enabled = value)
        invalidateMetadata()
    }

    fun setApiKey(value: String) = com.nuvio.app.features.profiles.ProfileRepository.settingsGuard.withLock { setApiKeyLocked(value) }
    internal fun setApiKeyFromSync(value: String) = ProfileRepository.settingsGuard.withLock { setApiKeyLocked(value, fromSync = true) }
    private fun setApiKeyLocked(value: String, fromSync: Boolean = false) {
        ensureLoaded()
        val normalized = value.trim()
        if (_uiState.value.apiKey == normalized) return
        if (com.nuvio.app.isDesktop && !fromSync) TmdbSettingsStorage.savePendingApiKey(normalized)
        else TmdbSettingsStorage.saveApiKey(normalized)
        _uiState.value = _uiState.value.copy(apiKey = normalized)
        invalidateMetadata()
    }

    fun setLanguage(value: String) = com.nuvio.app.features.profiles.ProfileRepository.settingsGuard.withLock { setLanguageLocked(value) }
    private fun setLanguageLocked(value: String) {
        ensureLoaded()
        val normalized = normalizeLanguage(value)
        if (_uiState.value.language == normalized) return
        _uiState.value = _uiState.value.copy(language = normalized)
        TmdbSettingsStorage.saveLanguage(normalized)
        ProfileSettingsSync.markIntegrationPreferencesChanged()
        invalidateMetadata()
    }

    fun setUseTrailers(value: Boolean) =
        setBoolean({ it.copy(useTrailers = value) }, value, TmdbSettingsStorage::saveUseTrailers)

    fun setUseArtwork(value: Boolean) =
        setBoolean({ it.copy(useArtwork = value) }, value, TmdbSettingsStorage::saveUseArtwork)

    fun setUseBasicInfo(value: Boolean) =
        setBoolean({ it.copy(useBasicInfo = value) }, value, TmdbSettingsStorage::saveUseBasicInfo)

    fun setUseDetails(value: Boolean) =
        setBoolean({ it.copy(useDetails = value) }, value, TmdbSettingsStorage::saveUseDetails)

    fun setUseCredits(value: Boolean) =
        setBoolean({ it.copy(useCredits = value) }, value, TmdbSettingsStorage::saveUseCredits)

    fun setUseProductions(value: Boolean) =
        setBoolean({ it.copy(useProductions = value) }, value, TmdbSettingsStorage::saveUseProductions)

    fun setUseNetworks(value: Boolean) =
        setBoolean({ it.copy(useNetworks = value) }, value, TmdbSettingsStorage::saveUseNetworks)

    fun setUseEpisodes(value: Boolean) =
        setBoolean({ it.copy(useEpisodes = value) }, value, TmdbSettingsStorage::saveUseEpisodes)

    fun setUseSeasonPosters(value: Boolean) =
        setBoolean({ it.copy(useSeasonPosters = value) }, value, TmdbSettingsStorage::saveUseSeasonPosters)

    fun setUseMoreLikeThis(value: Boolean) =
        setBoolean({ it.copy(useMoreLikeThis = value) }, value, TmdbSettingsStorage::saveUseMoreLikeThis)

    fun setUseCollections(value: Boolean) =
        setBoolean({ it.copy(useCollections = value) }, value, TmdbSettingsStorage::saveUseCollections)

    private fun setBoolean(
        change: (TmdbSettings) -> TmdbSettings,
        value: Boolean,
        persist: (Boolean) -> Unit,
    ) = ProfileRepository.settingsGuard.withLock {
        ensureLoaded()
        val next = change(_uiState.value)
        if (_uiState.value == next) return@withLock
        persist(value)
        ProfileSettingsSync.markIntegrationPreferencesChanged()
        _uiState.value = next
        invalidateMetadata()
    }

    private fun loadFromDisk() {
        val wasLoaded = hasLoaded
        val previous = _uiState.value
        hasLoaded = true
        loadedProfileId = ProfileRepository.activeProfileId
        val storedLanguage = TmdbSettingsStorage.loadLanguage()
        val notKids = ProfileRepository.state.value.activeProfile?.kidsEnabled != true
        _uiState.value = TmdbSettings(
            enabled = TmdbSettingsStorage.loadEnabled() ?: !notKids,
            apiKey = TmdbSettingsStorage.loadApiKey()?.trim().orEmpty(),
            language = if (storedLanguage == null) "en" else normalizeLanguage(storedLanguage),
            useTrailers = TmdbSettingsStorage.loadUseTrailers() ?: true,
            useArtwork = TmdbSettingsStorage.loadUseArtwork() ?: true,
            useBasicInfo = TmdbSettingsStorage.loadUseBasicInfo() ?: true,
            useDetails = TmdbSettingsStorage.loadUseDetails() ?: true,
            useCredits = TmdbSettingsStorage.loadUseCredits() ?: notKids,
            useProductions = TmdbSettingsStorage.loadUseProductions() ?: notKids,
            useNetworks = TmdbSettingsStorage.loadUseNetworks() ?: notKids,
            useEpisodes = TmdbSettingsStorage.loadUseEpisodes() ?: true,
            useSeasonPosters = TmdbSettingsStorage.loadUseSeasonPosters() ?: true,
            useMoreLikeThis = TmdbSettingsStorage.loadUseMoreLikeThis() ?: true,
            useCollections = TmdbSettingsStorage.loadUseCollections() ?: true,
        )
        if (wasLoaded && previous != _uiState.value) {
            invalidateMetadata()
        }
    }

    private fun invalidateMetadata() {
        MetaDetailsRepository.clear()
        ContinueWatchingEnrichmentCache.clearAll(ProfileRepository.activeProfileId)
    }
}

internal fun normalizeLanguage(value: String?): String =
    value?.trim()?.replace('_', '-').orEmpty()
