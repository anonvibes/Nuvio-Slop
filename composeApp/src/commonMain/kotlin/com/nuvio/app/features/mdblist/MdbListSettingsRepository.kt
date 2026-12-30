package com.nuvio.app.features.mdblist

import com.nuvio.app.features.profiles.ProfileRepository
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.stateIn

object MdbListSettingsRepository {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val _uiState = MutableStateFlow(MdbListSettings())
    val uiState: StateFlow<MdbListSettings> = combine(_uiState, MdbListTracker.auth.state) { settings, auth ->
        settings.withAccount(auth, ProfileRepository.activeProfileId)
    }.stateIn(scope, SharingStarted.Eagerly, MdbListSettings())

    private var hasLoaded = false
    private var loadedProfileId: Int? = null

    fun ensureLoaded() {
        MdbListTracker.ensureLoaded()
        if (hasLoaded && loadedProfileId == com.nuvio.app.features.profiles.ProfileRepository.activeProfileId) return
        loadFromDisk()
    }

    fun onProfileChanged() {
        loadFromDisk()
    }

    fun clearLocalState() {
        hasLoaded = false
        loadedProfileId = null
        _uiState.value = MdbListSettings()
    }

    fun snapshot(): MdbListSettings {
        ensureLoaded()
        return _uiState.value.withAccount(MdbListTracker.auth.state.value, ProfileRepository.activeProfileId)
    }

    fun setEnabled(value: Boolean) = com.nuvio.app.features.profiles.ProfileRepository.settingsGuard.withLock { setEnabledLocked(value) }
    private fun setEnabledLocked(value: Boolean) {
        ensureLoaded()
        val current = _uiState.value
        if (current.enabled == value) return
        MdbListSettingsStorage.saveEnabled(value)
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        _uiState.value = current.copy(enabled = value)
    }

    fun setApiKey(value: String) = com.nuvio.app.features.profiles.ProfileRepository.settingsGuard.withLock { setApiKeyLocked(value) }
    private fun setApiKeyLocked(value: String) {
        ensureLoaded()
        val normalized = value.trim()
        val current = _uiState.value
        if (current.apiKey == normalized) return
        com.nuvio.app.core.sync.ProviderCredentialSync.recordLocalEdit(com.nuvio.app.core.sync.ProviderCredentialIds.MDBLIST, normalized)
        MdbListSettingsStorage.saveApiKey(normalized)
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        _uiState.value = current.copy(apiKey = normalized)
        MdbListMetadataService.clearCache()
    }

    fun setShowOnHero(value: Boolean) = com.nuvio.app.features.profiles.ProfileRepository.settingsGuard.withLock { setShowOnHeroLocked(value) }
    private fun setShowOnHeroLocked(value: Boolean) {
        ensureLoaded()
        val current = _uiState.value
        if (current.showOnHero == value) return
        MdbListSettingsStorage.saveShowOnHero(value)
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        _uiState.value = current.copy(showOnHero = value)
    }

    fun setProviderEnabled(providerId: String, value: Boolean) = com.nuvio.app.features.profiles.ProfileRepository.settingsGuard.withLock { setProviderEnabledLocked(providerId, value) }
    private fun setProviderEnabledLocked(providerId: String, value: Boolean) {
        ensureLoaded()
        val current = _uiState.value
        val (updated, save) = when (providerId) {
            MdbListMetadataService.PROVIDER_IMDB -> current.copy(useImdb = value) to MdbListSettingsStorage::saveUseImdb
            MdbListMetadataService.PROVIDER_TMDB -> current.copy(useTmdb = value) to MdbListSettingsStorage::saveUseTmdb
            MdbListMetadataService.PROVIDER_TOMATOES -> current.copy(useTomatoes = value) to MdbListSettingsStorage::saveUseTomatoes
            MdbListMetadataService.PROVIDER_METACRITIC -> current.copy(useMetacritic = value) to MdbListSettingsStorage::saveUseMetacritic
            MdbListMetadataService.PROVIDER_TRAKT -> current.copy(useTrakt = value) to MdbListSettingsStorage::saveUseTrakt
            MdbListMetadataService.PROVIDER_LETTERBOXD -> current.copy(useLetterboxd = value) to MdbListSettingsStorage::saveUseLetterboxd
            MdbListMetadataService.PROVIDER_AUDIENCE -> current.copy(useAudience = value) to MdbListSettingsStorage::saveUseAudience
            MdbListMetadataService.PROVIDER_MAL -> current.copy(useMal = value) to MdbListSettingsStorage::saveUseMal
            else -> return
        }
        if (updated == current) return
        save(value)
        com.nuvio.app.core.sync.ProfileSettingsSync.markIntegrationPreferencesChanged()
        _uiState.value = updated
    }

    private fun loadFromDisk() {
        hasLoaded = true
        loadedProfileId = com.nuvio.app.features.profiles.ProfileRepository.activeProfileId
        _uiState.value = MdbListSettings(
            enabled = MdbListSettingsStorage.loadEnabled() ?: false,
            apiKey = MdbListSettingsStorage.loadApiKey().orEmpty().trim(),
            useImdb = MdbListSettingsStorage.loadUseImdb() ?: true,
            useTmdb = MdbListSettingsStorage.loadUseTmdb() ?: true,
            useTomatoes = MdbListSettingsStorage.loadUseTomatoes() ?: true,
            useMetacritic = MdbListSettingsStorage.loadUseMetacritic() ?: true,
            useTrakt = MdbListSettingsStorage.loadUseTrakt() ?: true,
            useLetterboxd = MdbListSettingsStorage.loadUseLetterboxd() ?: true,
            useAudience = MdbListSettingsStorage.loadUseAudience() ?: true,
            useMal = MdbListSettingsStorage.loadUseMal() ?: true,
            showOnHero = MdbListSettingsStorage.loadShowOnHero() ?: false,
        )
    }
}
