package com.nuvio.app.core.sync

import co.touchlab.kermit.Logger
import com.nuvio.app.isDesktop
import com.nuvio.app.core.auth.AuthRepository
import com.nuvio.app.core.auth.AuthState
import com.nuvio.app.core.network.OFFICIAL_NUVIO_SERVER
import com.nuvio.app.core.network.SupabaseProvider
import com.nuvio.app.features.collection.CollectionMobileSettingsRepository
import com.nuvio.app.features.collection.CollectionMobileSettingsStorage
import com.nuvio.app.features.debrid.DebridSettingsRepository
import com.nuvio.app.features.debrid.DebridSettingsStorage
import com.nuvio.app.features.details.MetaScreenSettingsStorage
import com.nuvio.app.features.details.MetaScreenSettingsRepository
import com.nuvio.app.features.mdblist.MdbListMetadataService
import com.nuvio.app.features.mdblist.MdbListSettingsStorage
import com.nuvio.app.features.mdblist.MdbListSettingsRepository
import com.nuvio.app.features.notifications.EpisodeReleaseNotificationsRepository
import com.nuvio.app.features.p2p.P2pSettingsRepository
import com.nuvio.app.features.player.PlayerSettingsStorage
import com.nuvio.app.features.player.PlayerSettingsRepository
import com.nuvio.app.features.profiles.ProfileRepository
import com.nuvio.app.core.ui.CardDepthStyleRepository
import com.nuvio.app.core.ui.CardDepthStyleStorage
import com.nuvio.app.core.ui.PosterCardStyleRepository
import com.nuvio.app.core.poster.CustomPosterUrlRepository
import com.nuvio.app.core.poster.CustomPosterUrlStorage
import com.nuvio.app.core.ui.PosterCardStyleStorage
import com.nuvio.app.features.settings.ThemeSettingsStorage
import com.nuvio.app.features.settings.ThemeSettingsRepository
import com.nuvio.app.features.streams.StreamBadgeSettingsRepository
import com.nuvio.app.features.streams.StreamBadgeSettingsStorage
import com.nuvio.app.features.tmdb.TmdbSettingsStorage
import com.nuvio.app.features.tmdb.TmdbSettingsRepository
import com.nuvio.app.features.trakt.TraktCommentsStorage
import com.nuvio.app.features.trakt.TraktCommentsSettings
import com.nuvio.app.features.trakt.TraktSettingsStorage
import com.nuvio.app.features.tracking.TrackingSettingsRepository
import com.nuvio.app.features.watchprogress.ContinueWatchingPreferencesStorage
import com.nuvio.app.features.watchprogress.ContinueWatchingPreferencesRepository
import io.github.jan.supabase.postgrest.postgrest
import io.github.jan.supabase.postgrest.rpc
import kotlin.concurrent.Volatile
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.encodeToJsonElement
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put

private const val PUSH_DEBOUNCE_MS = 500L
private const val PRIMARY_PROFILE_ID = 1

object ProfileSettingsSync {
    /** Records when an edit was made, so it can be weighed against the cloud copy, including after restart. */
    internal fun markIntegrationPreferencesChanged() {
        val profileId = ProfileRepository.activeProfileId
        TmdbSettingsStorage.savePendingPreferences(profileId, "${kotlin.time.Clock.System.now().toEpochMilliseconds()}:${kotlin.random.Random.nextLong()}")
    }
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val log = Logger.withTag("ProfileSettingsSync")
    private val syncMutex = Mutex()
    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
    }

    @Volatile
    private var isApplyingRemoteBlob: Boolean = false

    @Volatile
    private var isServerSyncInFlight: Boolean = false

    @Volatile
    private var skipNextPushSignature: String? = null

    /** Stops a request that outlives a sign-out from writing its record into the wiped storage. */
    @Volatile
    private var accountEpoch: Int = 0

    private var observeJob: Job? = null

    /** Whose settings the observer last looked at. */
    @Volatile
    private var seenProfileId: Int = PRIMARY_PROFILE_ID

    private val profileSettingsPlatform: String
        get() = if (isDesktop) DESKTOP_SYNC_PLATFORM else MOBILE_SYNC_PLATFORM

    fun startObserving() {
        ensureRepositoriesLoaded()
        ProviderCredentialSync.startObserving()
        MediaServerSync.startObserving()
        startRecordingEdits()
    }

    /** For a login that cannot be renewed yet: edits get a time now and are uploaded later. */
    fun startRecordingEdits() {
        if (observeJob?.isActive == true) return
        ensureRepositoriesLoaded()
        observeLocalChangesAndPush()
    }

    fun clearAccountState() {
        accountEpoch++
        observeJob?.cancel()
        observeJob = null
        skipNextPushSignature = null
        ProviderCredentialSync.clearAccountState()
        MediaServerSync.clearAccountState()
    }

    fun onProfileChanged() {
        if (observeJob?.isActive != true) return
        skipNextPushSignature = currentObservedStateSignature()
        seenProfileId = ProfileRepository.activeProfileId
        ProviderCredentialSync.onProfileChanged()
    }

    suspend fun pull(profileId: Int): Boolean {
        ensureRepositoriesLoaded()
        return syncMutex.withLock {
            if (ProfileRepository.activeProfileId != profileId) {
                log.d { "pull(profileId=$profileId) — skipped because profile is no longer active" }
                return@withLock false
            }
            isServerSyncInFlight = true
            try {
                val userId = syncUserId()
                val epoch = accountEpoch
                val pending = TmdbSettingsStorage.loadPendingPreferences(profileId)
                val synced = loadSyncedSignature(profileId, userId)
                val captured = ProfileRepository.settingsGuard.capture { exportSettingsBlob() }
                if (captured.token.profileId != profileId) return@withLock false
                val localBlob = captured.value
                val localSignature = buildSignature(localBlob)

                // The settings as last synced differ from what is stored now: a change never reached the cloud.
                val unsent = pending != null || (synced != null && synced != localSignature)

                val remoteRow = fetchPlatformSettingsRow(profileId)
                val remoteJson = remoteRow?.settingsJson
                if (ProfileRepository.activeProfileId != profileId) return@withLock false

                // A new platform may have no settings blob yet, while the profile's
                // shared TMDB preferences already exist. Still pull those, preserving
                // this device's other settings when there is no platform blob.
                if (remoteJson == null && unsent) return@withLock pushCurrentProfileToRemoteLocked(profileId)
                val baseJson = remoteJson ?: json.encodeToJsonElement(MobileProfileSettingsBlob.serializer(), localBlob).jsonObject

                var applied = false
                var uploaded = false
                isApplyingRemoteBlob = true
                try {
                    val remoteBlob = runCatching {
                        json.decodeFromJsonElement(MobileProfileSettingsBlob.serializer(), baseJson)
                    }.getOrElse { error ->
                        log.e(error) { "pull(profileId=$profileId) — failed to decode remote settings blob" }
                        return@withLock unsent && pushCurrentProfileToRemoteLocked(profileId)
                    }
                    val remoteSignature = buildSignature(remoteBlob)
                    if (remoteSignature == localSignature) {
                        log.d { "pull(profileId=$profileId) — remote matches local" }
                        ProfileRepository.settingsGuard.withLock {
                            clearPendingIfUnchanged(profileId, pending)
                            saveSyncedSignature(profileId, userId, epoch, localSignature)
                        }
                        return@withLock false
                    }

                    val localWins = keepUnsentSettings(
                        editedAtMs = pendingSettingsEditedAt(pending),
                        cloudUpdatedAt = remoteRow?.updatedAt,
                        cloudChangedSinceSync = remoteSignature != synced,
                    )
                    // Setting by setting, so an unsent change does not undo what another device changed.
                    val reconciled = when {
                        synced != null -> mergeSettings(synced, localSignature, remoteSignature, localWins)
                        // Nothing to compare with: one copy wins whole.
                        unsent && localWins -> localSignature
                        else -> remoteSignature
                    }

                    if (ProfileRepository.activeProfileId != profileId) return@withLock false
                    var upload = false
                    val current = ProfileRepository.settingsGuard.runIfCurrent(captured.token) {
                        val now = buildSignature(exportSettingsBlob())
                        // What was changed here while the cloud copy was being fetched stays.
                        val merged = mergeSettings(localSignature, now, reconciled, localWinsConflicts = true)
                        if (merged != now) {
                            applyRemoteBlob(json.decodeFromJsonElement(MobileProfileSettingsBlob.serializer(), merged))
                            skipNextPushSignature = currentObservedStateSignature()
                            applied = true
                        }
                        if (merged == remoteSignature) {
                            clearPendingIfUnchanged(profileId, pending)
                            // What this device now holds, not what was sent: applying can keep local values.
                            saveSyncedSignature(profileId, userId, epoch, buildSignature(exportSettingsBlob()))
                        } else {
                            // What the cloud holds, so a failed upload is still seen as unsent.
                            saveSyncedSignature(profileId, userId, epoch, remoteSignature)
                            upload = true
                        }
                    }
                    if (!current) return@withLock false
                    if (upload) uploaded = pushCurrentProfileToRemoteLocked(profileId)
                } finally {
                    isApplyingRemoteBlob = false
                }

                if (applied) log.i { "pull(profileId=$profileId) — applied remote settings blob" }
                applied || uploaded
            } catch (error: Exception) {
                log.e(error) { "pull(profileId=$profileId) — FAILED" }
                false
            } finally {
                isServerSyncInFlight = false
            }
        }
    }

    suspend fun pushCurrentProfileToRemote(): Boolean {
        ensureRepositoriesLoaded()
        return syncMutex.withLock {
            pushCurrentProfileToRemoteLocked()
        }
    }

    private suspend fun pushCurrentProfileToRemoteLocked(expectedProfileId: Int? = null): Boolean {
        return runCatching {
            val captured = ProfileRepository.settingsGuard.capture {
                exportSettingsBlob() to TmdbSettingsStorage.loadPendingPreferences(ProfileRepository.activeProfileId)
            }
            val profileId = captured.token.profileId
            if (expectedProfileId != null && profileId != expectedProfileId) return@runCatching false
            // Blob and profile id were captured together, so a profile switch during the
            // upload cannot publish the next profile's preferences under this one.
            val (blob, pending) = captured.value
            val userId = syncUserId()
            val epoch = accountEpoch
            pushToRemoteLocked(profileId, blob)
            ProfileRepository.settingsGuard.withLock {
                clearPendingIfUnchanged(profileId, pending)
                saveSyncedSignature(profileId, userId, epoch, buildSignature(blob))
            }
            true
        }.onFailure { error ->
            log.e(error) { "pushCurrentProfileToRemote() — FAILED" }
        }.getOrDefault(false)
    }

    /**
     * Seeds a newly-created profile with the complete settings snapshot of the
     * profile that is currently active. The destination profile does not need
     * to be selected, which prevents its default values from being observed and
     * pushed before inheritance has completed.
     */
    suspend fun seedProfileFromCurrent(profileId: Int): Boolean =
        seedProfileFrom(ProfileRepository.activeProfileId, profileId)

    /**
     * Copies the complete settings snapshot of [sourceProfileId] onto [profileId]
     * without selecting either profile. This is a one-time copy, not an ongoing
     * link: later changes stay independent.
     *
     * The active profile is exported from local state (including edits not pushed
     * yet). Any other source is read from its last cloud blob, falling back to the
     * primary profile's blob just like [pull] does when a profile has no row.
     */
    suspend fun seedProfileFrom(sourceProfileId: Int, profileId: Int): Boolean {
        ensureRepositoriesLoaded()
        return syncMutex.withLock {
            runCatching {
                if (sourceProfileId == profileId) return@runCatching false
                val blob = loadSourceSettingsBlob(sourceProfileId) ?: return@runCatching false
                pushToRemoteLocked(profileId, blob)
                log.i { "seedProfileFrom(source=$sourceProfileId, target=$profileId) — success" }
                true
            }.onFailure { error ->
                log.e(error) { "seedProfileFrom(source=$sourceProfileId, target=$profileId) — FAILED" }
            }.getOrDefault(false)
        }
    }

    private suspend fun loadSourceSettingsBlob(sourceProfileId: Int): MobileProfileSettingsBlob? {
        if (ProfileRepository.activeProfileId == sourceProfileId) {
            val blob = exportSettingsBlob()
            return blob.takeIf { ProfileRepository.activeProfileId == sourceProfileId }
        }
        val direct = fetchPlatformSettingsJson(sourceProfileId)
        val sourceJson = direct
            ?: if (sourceProfileId != PRIMARY_PROFILE_ID) fetchPlatformSettingsJson(PRIMARY_PROFILE_ID) else null
        if (sourceJson == null) {
            log.i { "seedProfileFrom(source=$sourceProfileId) — no settings blob found" }
            return null
        }
        return runCatching {
            json.decodeFromJsonElement(MobileProfileSettingsBlob.serializer(), sourceJson)
        }.getOrElse { error ->
            log.e(error) { "seedProfileFrom(source=$sourceProfileId) — failed to decode source settings" }
            null
        }
    }

    /**
     * Save the kids setup defaults to a platform-neutral TMDB bucket and to both platform blobs,
     * so desktop and mobile agree without copying either platform's unrelated UI settings.
     * Keys remain device-local or server-side; this bucket contains preferences only.
     */
    suspend fun syncKidsTmdbSettings(profileId: Int) {
        syncMutex.withLock {
            if (!isKidsProfile(profileId)) return@withLock
            val ownPlatform = profileSettingsPlatform
            val otherPlatform = if (ownPlatform == DESKTOP_SYNC_PLATFORM) MOBILE_SYNC_PLATFORM else DESKTOP_SYNC_PLATFORM
            val active = ProfileRepository.activeProfileId == profileId
            val ownBlob = if (active) {
                json.encodeToJsonElement(MobileProfileSettingsBlob.serializer(), exportSettingsBlob()) as JsonObject
            } else {
                fetchPlatformSettingsJson(profileId, ownPlatform)
            }
            val original = ownBlob ?: JsonObject(emptyMap())
            val enabled = kidsTmdbEnabledPreference(TmdbSettingsStorage.loadEnabledForProfile(profileId), original)
            val useCredits = kidsTmdbCreditsPreference(TmdbSettingsStorage.loadUseCreditsForProfile(profileId), original)
            val useProductions = kidsTmdbProductionPreference(TmdbSettingsStorage.loadUseProductionsForProfile(profileId), original, "tmdb_use_productions")
            val useNetworks = kidsTmdbProductionPreference(TmdbSettingsStorage.loadUseNetworksForProfile(profileId), original, "tmdb_use_networks")
            val shared = tmdbSettingsWithPreferences(tmdbSettingsFromProfileBlob(original), enabled, useCredits, useProductions, useNetworks)
            writeSharedKidsTmdb(profileId, shared)
            if (ownBlob != null) pushSettingsBlob(profileId, withSharedTmdbSettings(ownBlob, shared), ownPlatform)
            fetchPlatformSettingsJson(profileId, otherPlatform)?.let { otherBlob ->
                pushSettingsBlob(profileId, withSharedTmdbSettings(otherBlob, shared), otherPlatform)
            }
            TmdbSettingsStorage.saveKidsProfileSettings(profileId, null, enabled, useCredits, useProductions, useNetworks)
            if (active) TmdbSettingsRepository.onProfileChanged()
            // These four were set by the app and already uploaded, so they are not an unsent change.
            val userId = syncUserId()
            loadSyncedSignature(profileId, userId)?.let { synced ->
                val record = synced as JsonObject
                val tmdb = tmdbSettingsWithPreferences(tmdbSettingsFromProfileBlob(record), enabled, useCredits, useProductions, useNetworks)
                saveSyncedSignature(profileId, userId, accountEpoch, withSharedTmdbSettings(record, tmdb))
            }
        }
    }

    @OptIn(FlowPreview::class)
    private fun observeLocalChangesAndPush() {
        val signatureFlows = listOf(
            ThemeSettingsRepository.selectedThemePreference.map { "theme" },
            ThemeSettingsRepository.customThemePreference.map { "custom_theme_colors" },
            ThemeSettingsRepository.amoledEnabled.map { "amoled" },
            ThemeSettingsRepository.liquidGlassNativeTabBarEnabled.map { "liquid_glass_tab_bar" },
            ThemeSettingsRepository.desktopNavigationLayout.map { "desktop_navigation_layout" },
            ThemeSettingsRepository.navBarGlowEnabled.map { "nav_bar_glow_enabled" },
            ThemeSettingsRepository.navBarStyle.map { "nav_bar_style" },
            PosterCardStyleRepository.uiState.map { "poster_card_style" },
            CustomPosterUrlRepository.pattern.map { "custom_poster_url" },
            CustomPosterUrlRepository.enabledScreens.map { "custom_poster_screens" },
            CardDepthStyleRepository.uiState.map { "card_depth_style" },
            PlayerSettingsRepository.uiState.map { "player" },
            StreamBadgeSettingsRepository.uiState.map { "stream_badges" },
            P2pSettingsRepository.uiState.map { "p2p" },
            DebridSettingsRepository.uiState.map { "debrid" },
            TmdbSettingsRepository.uiState.map { "tmdb" },
            MdbListSettingsRepository.uiState.map { "mdblist" },
            MetaScreenSettingsRepository.uiState.map { "meta" },
            CollectionMobileSettingsRepository.uiState.map { "collection_mobile_settings" },
            ContinueWatchingPreferencesRepository.uiState.map { "continue_watching" },
            TrackingSettingsRepository.uiState.map { "trakt_settings" },
            TraktCommentsSettings.enabled.map { "trakt_comments" },
            EpisodeReleaseNotificationsRepository.uiState.map { "episode_release_alerts" },
        )

        observeJob = scope.launch {
            var seenSignature = currentObservedStateSignature()
            seenProfileId = ProfileRepository.activeProfileId
            // Repositories publish before writing to storage, so read the signature after the debounce.
            combine(signatureFlows) { }
                .drop(1)
                .debounce(PUSH_DEBOUNCE_MS)
                .collect {
                    val signature = currentObservedStateSignature()
                    val profileId = ProfileRepository.activeProfileId
                    // Not a user's change: a repeat, another profile's settings, or an applied cloud copy.
                    // Anything still unsent from those is left to pull(), which compares it with the cloud first.
                    val changed = signature != seenSignature && signature != skipNextPushSignature && profileId == seenProfileId
                    seenSignature = signature
                    seenProfileId = profileId
                    skipNextPushSignature = null
                    if (!changed) return@collect
                    markIfUnsent(profileId)
                    val authState = AuthRepository.state.value
                    if (authState !is AuthState.Authenticated || authState.isAnonymous || authState.sessionPending) return@collect
                    if (isApplyingRemoteBlob || isServerSyncInFlight) return@collect
                    pushCurrentProfileToRemote()
                }
        }
    }

    private fun markIfUnsent(profileId: Int) {
        ProfileRepository.settingsGuard.withLock {
            if (ProfileRepository.activeProfileId != profileId) return@withLock
            // No record yet means these may be first-run defaults, which must never beat the cloud.
            val synced = loadSyncedSignature(profileId, syncUserId()) ?: return@withLock
            if (buildSignature(exportSettingsBlob()) != synced) markIntegrationPreferencesChanged()
        }
    }

    private fun syncUserId(): String? =
        (AuthRepository.state.value as? AuthState.Authenticated)?.takeUnless { it.isAnonymous }?.userId

    private fun loadSyncedSignature(profileId: Int, userId: String?): JsonElement? {
        if (userId == null) return null
        val stored = TmdbSettingsStorage.loadSyncedSettings(profileId) ?: return null
        if (stored.substringBefore('\n') != userId) return null
        // Read back through the current model, so a field added by an update is not seen as a change.
        return runCatching {
            buildSignature(json.decodeFromString(MobileProfileSettingsBlob.serializer(), stored.substringAfter('\n')))
        }.getOrNull()
    }

    private fun saveSyncedSignature(profileId: Int, userId: String?, epoch: Int, signature: JsonElement) {
        if (userId == null || epoch != accountEpoch) return
        TmdbSettingsStorage.saveSyncedSettings(profileId, "$userId\n$signature")
    }

    private fun clearPendingIfUnchanged(profileId: Int, pending: String?) {
        if (pending != null && TmdbSettingsStorage.loadPendingPreferences(profileId) == pending) {
            TmdbSettingsStorage.savePendingPreferences(profileId, null)
        }
    }

    private suspend fun pushToRemoteLocked(profileId: Int, blob: MobileProfileSettingsBlob) {
        pushSettingsBlob(profileId, json.encodeToJsonElement(MobileProfileSettingsBlob.serializer(), blob).jsonObject, profileSettingsPlatform)
    }

    private suspend fun fetchPlatformSettingsJson(profileId: Int, platform: String = profileSettingsPlatform): JsonObject? =
        fetchPlatformSettingsRow(profileId, platform)?.settingsJson

    private suspend fun fetchPlatformSettingsRow(profileId: Int, platform: String = profileSettingsPlatform): SettingsBlobResponse? {
        val params = buildJsonObject {
            put("p_profile_id", profileId)
            put("p_platform", platform)
        }
        val result = SupabaseProvider.client.postgrest.rpc("sync_pull_profile_settings_blob", params)
        return result.decodeList<SettingsBlobResponse>().firstOrNull()
    }

    private fun isKidsProfile(profileId: Int): Boolean =
        ProfileRepository.state.value.profiles.firstOrNull { it.profileIndex == profileId }?.kidsEnabled == true

    private suspend fun pushSettingsBlob(profileId: Int, blob: JsonObject, platform: String) {
        SupabaseProvider.client.postgrest.rpc("sync_push_profile_settings_blob", buildJsonObject {
            put("p_profile_id", profileId)
            put("p_platform", platform)
            put("p_settings_json", blob)
            putSyncOriginClientId()
        })
    }

    private suspend fun writeSharedKidsTmdb(profileId: Int, settings: JsonObject) {
        // The shared bucket belongs to the parent fork's own server.
        if (OFFICIAL_NUVIO_SERVER) return
        pushSettingsBlob(profileId, sharedTmdbRecord(settings), KIDS_TMDB_SHARED_SYNC_PLATFORM)
    }

    private fun exportSettingsBlob(): MobileProfileSettingsBlob = ProfileRepository.settingsGuard.withLock { exportSettingsBlobLocked() }
    private fun exportSettingsBlobLocked(): MobileProfileSettingsBlob {
        ensureRepositoriesLoaded()
        return MobileProfileSettingsBlob(
            features = MobileProfileSettingsFeatures(
                themeSettings = ThemeSettingsStorage.exportToSyncPayload(),
                posterCardStyleSettingsPayload = PosterCardStyleStorage.loadPayload().orEmpty().trim(),
                customPosterUrlPattern = CustomPosterUrlStorage.loadPattern().orEmpty().trim(),
                customPosterEnabledScreens = CustomPosterUrlStorage.loadEnabledScreens()
                    // Blank means never set, so every screen switched off needs a word of its own.
                    ?.sorted()?.joinToString(",")?.ifEmpty { "none" }.orEmpty(),
                cardDepthStyleSettingsPayload = CardDepthStyleStorage.loadPayload().orEmpty().trim(),
                playerSettings = withoutProfileCredentials(
                    PROFILE_PLAYER_SETTINGS_FEATURE,
                    PlayerSettingsStorage.exportToSyncPayload(),
                ),
                streamBadgeSettings = StreamBadgeSettingsStorage.exportToSyncPayload(),
                p2pSettings = P2pSettingsPayload.from(P2pSettingsRepository.uiState.value),
                debridSettings = withoutProfileCredentials(
                    PROFILE_DEBRID_SETTINGS_FEATURE,
                    DebridSettingsStorage.exportToSyncPayload(),
                ),
                tmdbSettings = withoutProfileCredentials(
                    PROFILE_TMDB_SETTINGS_FEATURE,
                    TmdbSettingsStorage.exportToSyncPayload(),
                ),
                mdbListSettings = withoutProfileCredentials(
                    PROFILE_MDBLIST_SETTINGS_FEATURE,
                    MdbListSettingsStorage.exportToSyncPayload(),
                ),
                metaScreenSettingsPayload = MetaScreenSettingsStorage.loadPayload().orEmpty().trim(),
                collectionMobileSettingsPayload = CollectionMobileSettingsStorage.loadPayload().orEmpty().trim(),
                continueWatchingSettingsPayload = ContinueWatchingPreferencesStorage.loadPayload().orEmpty().trim(),
                traktSettingsPayload = TraktSettingsStorage.loadPayload().orEmpty().trim(),
                traktCommentsSettings = TraktCommentsStorage.exportToSyncPayload(),
                notificationsSettings = NotificationsSettingsPayload(
                    episodeReleaseAlertsEnabled = EpisodeReleaseNotificationsRepository.uiState.value.isEnabled,
                ),
            ),
        )
    }

    private fun applyRemoteBlob(blob: MobileProfileSettingsBlob) {
        ThemeSettingsStorage.replaceFromSyncPayload(blob.features.themeSettings)
        ThemeSettingsRepository.onProfileChanged()

        PosterCardStyleStorage.savePayload(blob.features.posterCardStyleSettingsPayload)
        PosterCardStyleRepository.onProfileChanged()

        CustomPosterUrlStorage.savePattern(blob.features.customPosterUrlPattern.ifBlank { null })
        val remoteScreenKeys = blob.features.customPosterEnabledScreens
            .takeIf { it.isNotBlank() }
            ?.split(",")
            ?.toSet()
        CustomPosterUrlStorage.saveEnabledScreens(remoteScreenKeys)
        CustomPosterUrlRepository.onProfileChanged()
        com.nuvio.app.features.home.HomeRepository.applyCurrentSettings()

        CardDepthStyleStorage.savePayload(blob.features.cardDepthStyleSettingsPayload)
        CardDepthStyleRepository.onProfileChanged()

        val localPlayerSettings = PlayerSettingsStorage.exportToSyncPayload()
        val localIntroDbApiKey = PlayerSettingsStorage.loadIntroDbApiKey()
        PlayerSettingsStorage.replaceFromSyncPayload(
            preservingLocalProfileCredentials(
                PROFILE_PLAYER_SETTINGS_FEATURE,
                blob.features.playerSettings,
                localPlayerSettings,
            ),
        )
        localIntroDbApiKey?.let(PlayerSettingsStorage::saveIntroDbApiKey)
        PlayerSettingsRepository.onProfileChanged()

        StreamBadgeSettingsStorage.replaceFromSyncPayload(blob.features.streamBadgeSettings)
        StreamBadgeSettingsRepository.onProfileChanged()

        blob.features.p2pSettings?.let { settings ->
            P2pSettingsRepository.setP2pEnabled(settings.p2pEnabled)
            P2pSettingsRepository.setEnableUpload(settings.enableUpload)
            P2pSettingsRepository.setHideTorrentStats(settings.hideTorrentStats)
        }

        DebridSettingsStorage.replaceFromSyncPayload(
            preservingLocalProfileCredentials(
                PROFILE_DEBRID_SETTINGS_FEATURE,
                blob.features.debridSettings,
                DebridSettingsStorage.exportToSyncPayload(),
            ),
        )
        DebridSettingsRepository.onProfileChanged()

        TmdbSettingsStorage.replaceFromSyncPayload(
            preservingLocalProfileCredentials(
                PROFILE_TMDB_SETTINGS_FEATURE,
                blob.features.tmdbSettings,
                TmdbSettingsStorage.exportToSyncPayload(),
            ),
        )
        TmdbSettingsRepository.onProfileChanged()

        MdbListSettingsStorage.replaceFromSyncPayload(
            preservingLocalProfileCredentials(
                PROFILE_MDBLIST_SETTINGS_FEATURE,
                blob.features.mdbListSettings,
                MdbListSettingsStorage.exportToSyncPayload(),
            ),
        )
        MdbListMetadataService.clearCache()
        MdbListSettingsRepository.onProfileChanged()

        MetaScreenSettingsStorage.savePayload(blob.features.metaScreenSettingsPayload)
        MetaScreenSettingsRepository.onProfileChanged()

        CollectionMobileSettingsStorage.savePayload(blob.features.collectionMobileSettingsPayload)
        CollectionMobileSettingsRepository.onProfileChanged()

        ContinueWatchingPreferencesStorage.savePayload(blob.features.continueWatchingSettingsPayload)
        ContinueWatchingPreferencesRepository.onProfileChanged()

        TraktSettingsStorage.savePayload(blob.features.traktSettingsPayload)
        TrackingSettingsRepository.onProfileChanged()

        TraktCommentsStorage.replaceFromSyncPayload(blob.features.traktCommentsSettings)
        TraktCommentsSettings.onProfileChanged()

        EpisodeReleaseNotificationsRepository.applyFromSyncEnabled(blob.features.notificationsSettings.episodeReleaseAlertsEnabled)
    }

    private fun ensureRepositoriesLoaded() {
        ThemeSettingsRepository.ensureLoaded()
        PosterCardStyleRepository.ensureLoaded()
        CustomPosterUrlRepository.ensureLoaded()
        CardDepthStyleRepository.ensureLoaded()
        PlayerSettingsRepository.ensureLoaded()
        StreamBadgeSettingsRepository.ensureLoaded()
        P2pSettingsRepository.ensureLoaded()
        DebridSettingsRepository.ensureLoaded()
        TmdbSettingsRepository.ensureLoaded()
        MdbListSettingsRepository.ensureLoaded()
        MetaScreenSettingsRepository.ensureLoaded()
        CollectionMobileSettingsRepository.ensureLoaded()
        ContinueWatchingPreferencesRepository.ensureLoaded()
        TrackingSettingsRepository.ensureLoaded()
        TraktCommentsSettings.ensureLoaded()
        EpisodeReleaseNotificationsRepository.ensureLoaded()
    }

    // A JsonElement, not text: the server may return the same settings with their keys reordered.
    private fun buildSignature(blob: MobileProfileSettingsBlob): JsonElement =
        json.encodeToJsonElement(MobileProfileSettingsBlob.serializer(), blob)

    private fun currentObservedStateSignature(): String = listOf(
        "theme=${ThemeSettingsRepository.selectedThemePreference.value?.name}",
        "custom_theme_colors=${ThemeSettingsRepository.customThemePreference.value}",
        "amoled=${ThemeSettingsRepository.amoledEnabled.value}",
        "liquid_glass_tab_bar=${ThemeSettingsRepository.liquidGlassNativeTabBarEnabled.value}",
        "desktop_navigation_layout=${ThemeSettingsRepository.desktopNavigationLayout.value.name}",
        "nav_bar_glow_enabled=${ThemeSettingsRepository.navBarGlowEnabled.value}",
        "nav_bar_style=${ThemeSettingsRepository.navBarStyle.value.key}",
        "poster_card_style=${PosterCardStyleRepository.uiState.value}",
        "custom_poster_url=${CustomPosterUrlRepository.pattern.value}",
        "custom_poster_screens=${CustomPosterUrlRepository.enabledScreens.value}",
        "card_depth_style=${CardDepthStyleRepository.uiState.value}",
        "player=${PlayerSettingsRepository.uiState.value}",
        "stream_badges=${StreamBadgeSettingsRepository.uiState.value}",
        "p2p=${P2pSettingsRepository.uiState.value}",
        "debrid=${DebridSettingsRepository.uiState.value}",
        "tmdb=${TmdbSettingsRepository.uiState.value}",
        "mdblist=${MdbListSettingsRepository.uiState.value}",
        "meta=${MetaScreenSettingsRepository.uiState.value}",
        "collection_mobile_settings=${CollectionMobileSettingsRepository.uiState.value}",
        "continue=${ContinueWatchingPreferencesRepository.uiState.value}",
        "trakt_settings=${TrackingSettingsRepository.uiState.value}",
        "trakt_comments=${TraktCommentsSettings.enabled.value}",
        "episode_release_alerts=${EpisodeReleaseNotificationsRepository.uiState.value.isEnabled}",
    ).joinToString(separator = "||")

}

@Serializable
private data class MobileProfileSettingsBlob(
    val version: Int = 4,
    val features: MobileProfileSettingsFeatures = MobileProfileSettingsFeatures(),
)

@Serializable
private data class MobileProfileSettingsFeatures(
    @SerialName("theme_settings") val themeSettings: JsonObject = JsonObject(emptyMap()),
    @SerialName("poster_card_style_settings_payload") val posterCardStyleSettingsPayload: String = "",
    @SerialName("custom_poster_url_pattern") val customPosterUrlPattern: String = "",
    @SerialName("custom_poster_enabled_screens") val customPosterEnabledScreens: String = "",
    @SerialName("card_depth_style_settings_payload") val cardDepthStyleSettingsPayload: String = "",
    @SerialName("player_settings") val playerSettings: JsonObject = JsonObject(emptyMap()),
    @SerialName("stream_badge_settings") val streamBadgeSettings: JsonObject = JsonObject(emptyMap()),
    @SerialName("p2p_settings") val p2pSettings: P2pSettingsPayload? = null,
    @SerialName("debrid_settings") val debridSettings: JsonObject = JsonObject(emptyMap()),
    @SerialName("tmdb_settings") val tmdbSettings: JsonObject = JsonObject(emptyMap()),
    @SerialName("mdblist_settings") val mdbListSettings: JsonObject = JsonObject(emptyMap()),
    @SerialName("meta_screen_settings_payload") val metaScreenSettingsPayload: String = "",
    @SerialName("collection_mobile_settings_payload") val collectionMobileSettingsPayload: String = "",
    @SerialName("continue_watching_settings_payload") val continueWatchingSettingsPayload: String = "",
    @SerialName("trakt_settings_payload") val traktSettingsPayload: String = "",
    @SerialName("trakt_comments_settings") val traktCommentsSettings: JsonObject = JsonObject(emptyMap()),
    @SerialName("notifications_settings") val notificationsSettings: NotificationsSettingsPayload = NotificationsSettingsPayload(),
)

@Serializable
private data class P2pSettingsPayload(
    @SerialName("p2p_enabled") val p2pEnabled: Boolean = false,
    @SerialName("enable_upload") val enableUpload: Boolean = true,
    @SerialName("hide_torrent_stats") val hideTorrentStats: Boolean = true,
) {
    companion object {
        fun from(settings: com.nuvio.app.features.p2p.P2pSettingsUiState): P2pSettingsPayload =
            P2pSettingsPayload(
                p2pEnabled = settings.p2pEnabled,
                enableUpload = settings.enableUpload,
                hideTorrentStats = settings.hideTorrentStats,
            )
    }
}

@Serializable
private data class NotificationsSettingsPayload(
    @SerialName("episode_release_alerts_enabled") val episodeReleaseAlertsEnabled: Boolean = false,
)

@Serializable
private data class SettingsBlobResponse(
    @SerialName("profile_id") val profileId: Int = 0,
    @SerialName("settings_json") val settingsJson: JsonObject? = null,
    @SerialName("updated_at") val updatedAt: String? = null,
)
