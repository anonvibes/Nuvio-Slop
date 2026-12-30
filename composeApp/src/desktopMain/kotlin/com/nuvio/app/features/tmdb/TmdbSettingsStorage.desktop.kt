package com.nuvio.app.features.tmdb

import com.nuvio.app.core.storage.DesktopStorage
import com.nuvio.app.core.storage.ProfileScopedKey
import com.nuvio.app.core.storage.SyncedSettings
import kotlinx.serialization.json.JsonObject

internal actual object TmdbSettingsStorage {
    private const val enabledKey = "tmdb_enabled"
    private const val apiKeyKey = "tmdb_api_key"
    private const val languageKey = "tmdb_language"
    private const val useTrailersKey = "tmdb_use_trailers"
    private const val useArtworkKey = "tmdb_use_artwork"
    private const val useBasicInfoKey = "tmdb_use_basic_info"
    private const val useDetailsKey = "tmdb_use_details"
    private const val useCreditsKey = "tmdb_use_credits"
    private const val useProductionsKey = "tmdb_use_productions"
    private const val useNetworksKey = "tmdb_use_networks"
    private const val useEpisodesKey = "tmdb_use_episodes"
    private const val useSeasonPostersKey = "tmdb_use_season_posters"
    private const val useMoreLikeThisKey = "tmdb_use_more_like_this"
    private const val useCollectionsKey = "tmdb_use_collections"
    private val syncKeys = listOf(
        enabledKey,
        languageKey,
        useTrailersKey,
        useArtworkKey,
        useBasicInfoKey,
        useDetailsKey,
        useCreditsKey,
        useProductionsKey,
        useNetworksKey,
        useEpisodesKey,
        useSeasonPostersKey,
        useMoreLikeThisKey,
        useCollectionsKey,
    )
    private val store = DesktopStorage.store("nuvio_tmdb_settings")
    private val synced = SyncedSettings(store, syncKeys, textKeys = setOf(languageKey))
    actual fun loadPendingPreferences(profileId: Int): String? = store.getString(ProfileScopedKey.of("tmdb_pending_preferences", profileId))
    actual fun savePendingPreferences(profileId: Int, value: String?) = store.putString(ProfileScopedKey.of("tmdb_pending_preferences", profileId), value)
    actual fun loadSyncedSettings(profileId: Int): String? = store.getString(ProfileScopedKey.of("synced_profile_settings", profileId))
    actual fun saveSyncedSettings(profileId: Int, value: String?) = store.putString(ProfileScopedKey.of("synced_profile_settings", profileId), value)

    actual fun loadEnabledForProfile(profileId: Int): Boolean? = store.getBoolean(ProfileScopedKey.of(enabledKey, profileId))
    actual fun loadUseCreditsForProfile(profileId: Int): Boolean? = store.getBoolean(ProfileScopedKey.of(useCreditsKey, profileId))
    actual fun loadUseProductionsForProfile(profileId: Int): Boolean? = store.getBoolean(ProfileScopedKey.of(useProductionsKey, profileId))
    actual fun loadUseNetworksForProfile(profileId: Int): Boolean? = store.getBoolean(ProfileScopedKey.of(useNetworksKey, profileId))
    actual fun saveKidsProfileSettings(profileId: Int, apiKey: String?, enabled: Boolean?, useCredits: Boolean?, useProductions: Boolean?, useNetworks: Boolean?) {
        apiKey?.let { store.putString(ProfileScopedKey.of(apiKeyKey, profileId), it) }
        enabled?.let { store.putBoolean(ProfileScopedKey.of(enabledKey, profileId), it) }
        useCredits?.let { store.putBoolean(ProfileScopedKey.of(useCreditsKey, profileId), it) }
        useProductions?.let { store.putBoolean(ProfileScopedKey.of(useProductionsKey, profileId), it) }
        useNetworks?.let { store.putBoolean(ProfileScopedKey.of(useNetworksKey, profileId), it) }
    }

    actual fun loadEnabled(): Boolean? = loadBoolean(enabledKey)
    actual fun saveEnabled(enabled: Boolean) = saveBoolean(enabledKey, enabled)
    actual fun loadApiKey(): String? = loadString(apiKeyKey)
    actual fun saveApiKey(apiKey: String) = saveString(apiKeyKey, apiKey)
    actual fun savePendingApiKey(apiKey: String) = store.update {
        saveString(apiKeyKey, apiKey)
        store.putString(ProfileScopedKey.of("tmdb_pending_api_key"), apiKey)
    }
    actual fun loadPendingApiKey(profileId: Int): String? = store.getString(ProfileScopedKey.of("tmdb_pending_api_key", profileId))
    actual fun clearPendingApiKey(profileId: Int, expected: String) = store.update {
        val key = ProfileScopedKey.of("tmdb_pending_api_key", profileId)
        if (store.getString(key) == expected) store.remove(key)
    }
    actual fun loadLanguage(): String? = loadString(languageKey)
    actual fun saveLanguage(language: String) = saveString(languageKey, language)
    actual fun loadUseTrailers(): Boolean? = loadBoolean(useTrailersKey)
    actual fun saveUseTrailers(enabled: Boolean) = saveBoolean(useTrailersKey, enabled)
    actual fun loadUseArtwork(): Boolean? = loadBoolean(useArtworkKey)
    actual fun saveUseArtwork(enabled: Boolean) = saveBoolean(useArtworkKey, enabled)
    actual fun loadUseBasicInfo(): Boolean? = loadBoolean(useBasicInfoKey)
    actual fun saveUseBasicInfo(enabled: Boolean) = saveBoolean(useBasicInfoKey, enabled)
    actual fun loadUseDetails(): Boolean? = loadBoolean(useDetailsKey)
    actual fun saveUseDetails(enabled: Boolean) = saveBoolean(useDetailsKey, enabled)
    actual fun loadUseCredits(): Boolean? = loadBoolean(useCreditsKey)
    actual fun saveUseCredits(enabled: Boolean) = saveBoolean(useCreditsKey, enabled)
    actual fun loadUseProductions(): Boolean? = loadBoolean(useProductionsKey)
    actual fun saveUseProductions(enabled: Boolean) = saveBoolean(useProductionsKey, enabled)
    actual fun loadUseNetworks(): Boolean? = loadBoolean(useNetworksKey)
    actual fun saveUseNetworks(enabled: Boolean) = saveBoolean(useNetworksKey, enabled)
    actual fun loadUseEpisodes(): Boolean? = loadBoolean(useEpisodesKey)
    actual fun saveUseEpisodes(enabled: Boolean) = saveBoolean(useEpisodesKey, enabled)
    actual fun loadUseSeasonPosters(): Boolean? = loadBoolean(useSeasonPostersKey)
    actual fun saveUseSeasonPosters(enabled: Boolean) = saveBoolean(useSeasonPostersKey, enabled)
    actual fun loadUseMoreLikeThis(): Boolean? = loadBoolean(useMoreLikeThisKey)
    actual fun saveUseMoreLikeThis(enabled: Boolean) = saveBoolean(useMoreLikeThisKey, enabled)
    actual fun loadUseCollections(): Boolean? = loadBoolean(useCollectionsKey)
    actual fun saveUseCollections(enabled: Boolean) = saveBoolean(useCollectionsKey, enabled)

    private fun loadString(key: String): String? = store.getString(ProfileScopedKey.of(key))
    private fun saveString(key: String, value: String) = store.putString(ProfileScopedKey.of(key), value)
    private fun loadBoolean(key: String): Boolean? = store.getBoolean(ProfileScopedKey.of(key))
    private fun saveBoolean(key: String, value: Boolean) = store.putBoolean(ProfileScopedKey.of(key), value)

    actual fun exportToSyncPayload(): JsonObject = synced.export()

    actual fun replaceFromSyncPayload(payload: JsonObject) = store.update {
        synced.replaceFrom(payload)
    }
}
