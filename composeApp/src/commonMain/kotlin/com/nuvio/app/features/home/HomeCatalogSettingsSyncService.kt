package com.nuvio.app.features.home

import co.touchlab.kermit.Logger
import com.nuvio.app.core.auth.AuthRepository
import com.nuvio.app.core.auth.AuthState
import com.nuvio.app.core.network.SupabaseProvider
import com.nuvio.app.core.sync.HOME_CATALOG_SHARED_SYNC_PLATFORM
import com.nuvio.app.features.profiles.ProfileRepository
import io.github.jan.supabase.postgrest.postgrest
import io.github.jan.supabase.postgrest.rpc
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

@Serializable
data class SyncCatalogItem(
    @SerialName("addon_id") val addonId: String,
    val type: String,
    @SerialName("catalog_id") val catalogId: String,
    val enabled: Boolean = true,
    val order: Int = 0,
    @SerialName("custom_title") val customTitle: String = "",
    @SerialName("is_collection") val isCollection: Boolean = false,
    @SerialName("collection_id") val collectionId: String = "",
    val key: String = "",
)

@Serializable
data class SyncHomeCatalogPayload(
    @SerialName("show_catalog_type") val showCatalogType: Boolean = true,
    @SerialName("hide_unreleased_content") val hideUnreleasedContent: Boolean = false,
    val items: List<SyncCatalogItem> = emptyList(),
)

@Serializable
private data class SupabaseHomeCatalogSettingsBlob(
    @SerialName("profile_id") val profileId: Int = 1,
    @SerialName("settings_json") val settingsJson: JsonObject = buildJsonObject { },
)

object HomeCatalogSettingsSyncService {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val log = Logger.withTag("HomeCatalogSettingsSyncService")
    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
    }

    private const val HIDE_UNRELEASED_CONTENT_KEY = "hide_unreleased_content"
    private const val SHOW_CATALOG_TYPE_KEY = "show_catalog_type"

    suspend fun pullFromServer(profileId: Int) {
        runCatching {
            val authState = AuthRepository.state.value
            if (authState !is AuthState.Authenticated || authState.isAnonymous) return
            val localPayload = HomeCatalogSettingsRepository.exportToSyncPayload()
            val remoteBlob = fetchRemoteBlob(profileId)
            val remotePayload = remoteBlob?.let { blob ->
                decodePayloadPreservingLocalDefaults(blob.settingsJson, localPayload)
            }

            if (remoteBlob == null) {
                log.i { "pullFromServer — no remote home catalog settings found; preserving local" }
                return
            }

            if (remotePayload == null) {
                log.w { "pullFromServer — failed to parse remote home catalog settings" }
                return
            }

            // Empty remote items leave the local catalog order alone; applyFromRemote handles that.
            HomeCatalogSettingsRepository.applyFromRemote(remotePayload)
            log.i { "pullFromServer — applied ${remotePayload.items.size} items from remote" }
        }.onFailure { e ->
            log.e(e) { "pullFromServer — FAILED" }
        }
    }

    // The home layout must never be pushed to the official server, so nothing here uploads it and
    // new profiles are not seeded with it.
    suspend fun seedProfileFromCurrent(profileId: Int): Boolean =
        seedProfileFrom(ProfileRepository.activeProfileId, profileId)

    @Suppress("UNUSED_PARAMETER", "RedundantSuspendModifier")
    suspend fun seedProfileFrom(sourceProfileId: Int, profileId: Int): Boolean = false

    private suspend fun fetchRemoteBlob(
        profileId: Int,
    ): SupabaseHomeCatalogSettingsBlob? {
        val params = buildJsonObject {
            put("p_profile_id", profileId)
            put("p_platform", HOME_CATALOG_SHARED_SYNC_PLATFORM)
        }
        val result = SupabaseProvider.client.postgrest.rpc("sync_pull_home_catalog_settings", params)
        return result.decodeList<SupabaseHomeCatalogSettingsBlob>().firstOrNull()
    }

    private fun decodePayloadPreservingLocalDefaults(
        settingsJson: JsonObject,
        localPayload: SyncHomeCatalogPayload,
    ): SyncHomeCatalogPayload? = runCatching {
        val decoded = json.decodeFromJsonElement(SyncHomeCatalogPayload.serializer(), settingsJson)
        decoded.copy(
            showCatalogType = if (settingsJson.containsKey(SHOW_CATALOG_TYPE_KEY)) {
                decoded.showCatalogType
            } else {
                localPayload.showCatalogType
            },
            hideUnreleasedContent = if (settingsJson.containsKey(HIDE_UNRELEASED_CONTENT_KEY)) {
                decoded.hideUnreleasedContent
            } else {
                localPayload.hideUnreleasedContent
            },
        )
    }.getOrNull()
}
