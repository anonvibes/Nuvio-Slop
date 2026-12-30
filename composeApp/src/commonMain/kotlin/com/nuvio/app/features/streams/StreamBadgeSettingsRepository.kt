package com.nuvio.app.features.streams

import com.nuvio.app.core.i18n.localizedBadgeEnterUrl
import com.nuvio.app.core.i18n.localizedBadgeImportFailed
import com.nuvio.app.core.i18n.localizedBadgeImportLimit
import com.nuvio.app.core.i18n.localizedBadgeUrlSchemeInvalid
import com.nuvio.app.features.addons.httpGetText
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.Serializable
import kotlinx.serialization.decodeFromString
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

data class StreamBadgeSettingsUiState(
    val rules: StreamBadgeRules = StreamBadgeRules(),
    val showFileSizeBadges: Boolean = true,
    val showAddonLogo: Boolean = false,
    val showInPlayer: Boolean = false,
    val playerBadgeSource: String = "",
    val badgePlacement: StreamBadgePlacement = StreamBadgePlacement.BOTTOM,
    val backgroundMode: StreamBackgroundMode = StreamBackgroundMode.Normal,
)

enum class StreamBackgroundMode {
    Normal,
    Cinematic,
}

enum class StreamBadgePlacement {
    TOP,
    BOTTOM,
}

object StreamBadgeSettingsRepository {
    private val _uiState = MutableStateFlow(StreamBadgeSettingsUiState())
    val uiState: StateFlow<StreamBadgeSettingsUiState> = _uiState.asStateFlow()

    @OptIn(ExperimentalSerializationApi::class)
    private val json = Json {
        ignoreUnknownKeys = true
        explicitNulls = false
    }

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
        _uiState.value = StreamBadgeSettingsUiState()
    }

    fun snapshot(): StreamBadgeRules {
        ensureLoaded()
        return _uiState.value.rules
    }

    suspend fun importStreamBadgeRulesFromUrl(url: String): StreamBadgeImportResult {
        ensureLoaded()
        val normalizedUrl = url.trim()
        if (normalizedUrl.isBlank()) {
            return StreamBadgeImportResult.Error(localizedBadgeEnterUrl())
        }
        if (!normalizedUrl.startsWith("https://", ignoreCase = true) &&
            !normalizedUrl.startsWith("http://", ignoreCase = true)
        ) {
            return StreamBadgeImportResult.Error(localizedBadgeUrlSchemeInvalid())
        }

        return try {
            val currentRules = _uiState.value.rules.normalized()
            val isExistingImport = currentRules.imports.any { import ->
                import.sourceUrl.equals(normalizedUrl, ignoreCase = true)
            }
            if (!isExistingImport && currentRules.imports.size >= STREAM_BADGE_IMPORT_LIMIT) {
                return StreamBadgeImportResult.Error(localizedBadgeImportLimit(STREAM_BADGE_IMPORT_LIMIT))
            }
            val payload = httpGetText(normalizedUrl)
            val parsedImport = StreamBadgeRulesParser.parse(
                sourceUrl = normalizedUrl,
                payload = payload,
            )
            val nextRules = currentRules.upsert(parsedImport, activate = true)
            saveAndPublishRules(nextRules)
            StreamBadgeImportResult.Success(nextRules)
        } catch (error: Exception) {
            if (error is CancellationException) throw error
            StreamBadgeImportResult.Error(error.message ?: localizedBadgeImportFailed())
        }
    }

    fun setActiveStreamBadgeRulesSource(sourceUrl: String) {
        ensureLoaded()
        val currentRules = _uiState.value.rules.normalized()
        val nextRules = currentRules.setActiveSource(sourceUrl)
        if (nextRules == currentRules) return
        saveAndPublishRules(nextRules)
    }

    fun deleteStreamBadgeRulesSource(sourceUrl: String) {
        ensureLoaded()
        val currentRules = _uiState.value.rules.normalized()
        val nextRules = currentRules.removeSource(sourceUrl)
        if (nextRules == currentRules) return
        saveAndPublishRules(nextRules)
    }

    fun setShowFileSizeBadges(enabled: Boolean) {
        ensureLoaded()
        if (_uiState.value.showFileSizeBadges == enabled) return
        StreamBadgeSettingsStorage.saveShowFileSizeBadges(enabled)
        _uiState.value = _uiState.value.copy(showFileSizeBadges = enabled)
    }

    fun setShowAddonLogo(enabled: Boolean) {
        ensureLoaded()
        if (_uiState.value.showAddonLogo == enabled) return
        StreamBadgeSettingsStorage.saveShowAddonLogo(enabled)
        _uiState.value = _uiState.value.copy(showAddonLogo = enabled)
    }

    fun setShowInPlayer(enabled: Boolean) {
        ensureLoaded()
        if (_uiState.value.showInPlayer == enabled) return
        StreamBadgeSettingsStorage.saveShowInPlayer(enabled)
        _uiState.value = _uiState.value.copy(showInPlayer = enabled)
    }

    fun setPlayerBadgeSource(source: String) {
        ensureLoaded()
        if (_uiState.value.playerBadgeSource == source) return
        StreamBadgeSettingsStorage.savePlayerBadgeSource(source)
        _uiState.value = _uiState.value.copy(playerBadgeSource = source)
    }

    fun setBadgePlacement(placement: StreamBadgePlacement) {
        ensureLoaded()
        if (_uiState.value.badgePlacement == placement) return
        StreamBadgeSettingsStorage.saveStreamBadgePlacement(placement.name)
        _uiState.value = _uiState.value.copy(badgePlacement = placement)
    }

    fun setBackgroundMode(mode: StreamBackgroundMode) {
        ensureLoaded()
        if (_uiState.value.backgroundMode == mode) return
        StreamBadgeSettingsStorage.saveStreamBackgroundMode(mode.name.lowercase())
        _uiState.value = _uiState.value.copy(backgroundMode = mode)
    }

    private fun loadFromDisk() {
        hasLoaded = true
        val storedRules = parseStreamBadgeRules(StreamBadgeSettingsStorage.loadStreamBadgeRules())
        val legacyRules = if (storedRules == null) {
            parseStreamBadgeRules(StreamBadgeSettingsStorage.loadLegacyDebridStreamBadgeRules())
        } else {
            null
        }
        val loaded = StreamBadgeSettingsUiState(
            rules = storedRules ?: legacyRules ?: StreamBadgeRules(),
            showFileSizeBadges = StreamBadgeSettingsStorage.loadShowFileSizeBadges() ?: true,
            showAddonLogo = StreamBadgeSettingsStorage.loadShowAddonLogo() ?: false,
            showInPlayer = StreamBadgeSettingsStorage.loadShowInPlayer() ?: false,
            playerBadgeSource = StreamBadgeSettingsStorage.loadPlayerBadgeSource().orEmpty(),
            backgroundMode = StreamBadgeSettingsStorage.loadStreamBackgroundMode()
                ?.let { storedMode -> StreamBackgroundMode.entries.firstOrNull { it.name.equals(storedMode, ignoreCase = true) } }
                ?: StreamBackgroundMode.Normal,
            badgePlacement = StreamBadgeSettingsStorage.loadStreamBadgePlacement()
                ?.let { storedPlacement ->
                    StreamBadgePlacement.entries.firstOrNull { placement ->
                        placement.name.equals(storedPlacement, ignoreCase = true)
                    }
                }
                ?: StreamBadgePlacement.BOTTOM,
        )
        if (legacyRules != null) {
            saveStreamBadgeRules(loaded.rules)
            StreamBadgeSettingsStorage.clearLegacyDebridStreamBadgeRules()
        }
        _uiState.value = loaded
    }

    private fun saveAndPublishRules(rules: StreamBadgeRules) {
        saveStreamBadgeRules(rules)
        _uiState.value = _uiState.value.copy(rules = rules)
    }

    private fun saveStreamBadgeRules(rules: StreamBadgeRules) {
        val normalizedRules = rules.normalized()
        val payload = if (normalizedRules.hasImport) {
            json.encodeToString(normalizedRules)
        } else {
            ""
        }
        StreamBadgeSettingsStorage.saveStreamBadgeRules(payload)
    }

    private fun parseStreamBadgeRules(value: String?): StreamBadgeRules? {
        if (value.isNullOrBlank()) return null
        val decodedRules = try {
            json.decodeFromString<StreamBadgeRules>(value).normalized()
        } catch (_: IllegalArgumentException) {
            null
        }
        if (decodedRules?.hasImport == true) return decodedRules

        val legacyRules = try {
            json.decodeFromString<LegacyStreamBadgeRules>(value)
                .toBadgeRules()
                .normalized()
        } catch (_: IllegalArgumentException) {
            null
        }
        return legacyRules?.takeIf { it.hasImport } ?: decodedRules
    }
}

@Serializable
private data class LegacyStreamBadgeRules(
    val sourceUrl: String = "",
    val filters: List<StreamBadgeFilter> = emptyList(),
    val groups: List<StreamBadgeGroup> = emptyList(),
) {
    fun toBadgeRules(): StreamBadgeRules =
        StreamBadgeRules(
            imports = listOf(
                StreamBadgeImport(
                    sourceUrl = sourceUrl,
                    filters = filters,
                    groups = groups,
                ),
            ),
        )
}
