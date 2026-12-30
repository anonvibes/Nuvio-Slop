package com.nuvio.desktop.bridge.features

import com.nuvio.app.core.build.AppFeaturePolicy
import com.nuvio.app.core.auth.AuthRepository
import com.nuvio.app.core.auth.AuthState
import com.nuvio.app.core.auth.isAnonymous
import com.nuvio.app.features.membership.ProfileBackgroundRepository
import com.nuvio.app.features.membership.CosmeticEntitlement
import com.nuvio.app.features.membership.MemberAccessRepository
import com.nuvio.app.features.profiles.AvatarRepository
import com.nuvio.app.features.profiles.avatarImageUrl
import com.nuvio.app.features.profiles.MAX_PROFILES
import com.nuvio.app.features.profiles.NuvioProfile
import com.nuvio.app.features.profiles.ProfileCreationResult
import com.nuvio.app.features.profiles.ProfilePushPayload
import com.nuvio.app.features.profiles.ProfileRepository
import com.nuvio.app.features.profiles.normalizedAvatarUrl
import com.nuvio.app.features.addons.AddonRepository
import com.nuvio.app.features.addons.AddonRow
import com.nuvio.app.features.addons.withRecommendedSubtitles
import com.nuvio.app.features.addons.isManagedSubtitlesUrl
import com.nuvio.app.features.addons.isKidsConflictingAddon
import com.nuvio.app.features.profiles.addonGroupRoot
import com.nuvio.app.core.sync.ProfileSettingsSync
import com.nuvio.app.features.home.HomeCatalogSettingsSyncService
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put

/** A feature-level failure which the runtime can preserve as a stable RPC error code. */
class BridgeFeatureException(val code: String, message: String) : IllegalStateException(message)

object ProfilesBridge {
    suspend fun dispatch(method: String, params: JsonObject): JsonElement? = when (method) {
        "profiles.snapshot" -> {
            MemberAccessRepository.ensureStarted()
            AvatarRepository.ensureLoaded()
            ProfileBackgroundRepository.ensureLoaded()
            snapshot()
        }
        "profiles.kids.configure" -> KidsBridge.configure(params)
        "profiles.create" -> create(params)
        "profiles.update" -> update(params)
        "profiles.addons.snapshot" -> {
            val profile = requireProfile(params.int("id"))
            AddonRepository.flushPendingPushes()
            JsonArray(withRecommendedSubtitles(AddonRepository.readProfileAddonSnapshot(profile.profileIndex)).map { row -> buildJsonObject {
                put("url", row.url); put("name", row.name?.takeIf { it.isNotBlank() } ?: row.url)
                put("enabled", row.enabled); put("kidsConflicting", isKidsConflictingAddon(row)); put("recommended", isManagedSubtitlesUrl(row.url))
            } })
        }
        "profiles.delete" -> delete(params)
        "profiles.pin.verify" -> pin(params, "verify")
        "profiles.pin.set" -> pin(params, "set")
        "profiles.pin.clear" -> pin(params, "clear")
        "profiles.pin.clearWithPassword" -> pin(params, "clearWithPassword")
        "profiles.rememberLast.set" -> {
            ProfileRepository.setRememberLastProfileEnabled(params.bool("enabled"))
            snapshot()
        }
        "profiles.avatars.refresh" -> {
            AvatarRepository.refreshAvatars(force = true)
            snapshot()
        }
        else -> null
    }

    /**
     * Stands for a catalog background's picture, which only the backend can download. The runtime
     * turns it into an address on this backend (see PlexArtProxy) before the screens get it.
     */
    internal const val PROFILE_BACKGROUND_LINK = "nuvio-profile-background:"

    fun snapshot(): JsonObject {
        val state = ProfileRepository.state.value
        return buildJsonObject {
            put("items", JsonArray(state.profiles.map(::profileJson)))
            put("activeProfile", state.activeProfile?.profileIndex?.let(::JsonPrimitive) ?: JsonNull)
            put("rememberLastProfileEnabled", state.rememberLastProfileEnabled)
            put("maxProfiles", MAX_PROFILES)
            put("avatars", JsonArray(AvatarRepository.avatars.value.map { avatar -> buildJsonObject {
                put("id", avatar.id); put("name", avatar.displayName); put("category", avatar.category)
                putNullable("color", avatar.bgColor); putNullable("url", avatarImageUrl(avatar))
                put("memberOnly", avatar.memberOnly)
            } }))
            put("backgrounds", JsonArray(ProfileBackgroundRepository.catalog.value.map { background -> buildJsonObject {
                put("id", background.id); put("name", background.displayName)
                put("url", "$PROFILE_BACKGROUND_LINK${background.assetVersion}:${background.id}")
            } }))
        }
    }

    /**
     * The PIN screen asks the server first and then selects the profile with the same PIN.
     * That pass is remembered once, for a short time, so the selection does not repeat the
     * server check and its profile reload. Anything else falls back to a fresh check.
     */
    private data class VerifiedPin(val userId: String?, val profileIndex: Int, val pin: String, val atMillis: Long)
    @Volatile private var lastVerifiedPin: VerifiedPin? = null
    private const val VERIFIED_PIN_REUSE_MS = 60_000L

    private fun currentUserId(): String? = (AuthRepository.state.value as? AuthState.Authenticated)?.userId

    internal fun rememberVerified(profileIndex: Int, pin: String, nowMillis: Long = System.currentTimeMillis()) {
        lastVerifiedPin = VerifiedPin(currentUserId(), profileIndex, pin, nowMillis)
    }

    internal fun forgetVerified() { lastVerifiedPin = null }

    /** True once for the PIN that was just verified for this profile and account. */
    internal fun consumeVerified(profileIndex: Int, pin: String, nowMillis: Long = System.currentTimeMillis()): Boolean {
        val verified = lastVerifiedPin ?: return false
        lastVerifiedPin = null
        return verified.profileIndex == profileIndex && verified.pin == pin &&
            verified.userId == currentUserId() &&
            nowMillis - verified.atMillis in 0..VERIFIED_PIN_REUSE_MS
    }

    suspend fun authorizeSelection(profileIndex: Int, pin: String?) {
        val profile = requireProfile(profileIndex)
        if (!profile.pinEnabled) return
        if (pin.isNullOrBlank()) throw BridgeFeatureException("PROFILE_PIN_REQUIRED", "This profile requires a PIN")
        requireFourDigitPin(pin)
        if (consumeVerified(profileIndex, pin)) return
        val result = ProfileRepository.verifyPin(profileIndex, pin)
        if (!result.unlocked) {
            throw BridgeFeatureException("PROFILE_PIN_REJECTED", result.message ?: "The profile PIN is incorrect")
        }
    }

    private suspend fun create(params: JsonObject): JsonElement {
        val name = params.str("name").trim().requireValidName()
        val color = params.optionalStr("avatarColorHex") ?: "#1E88E5"
        validateCosmetics(params.optionalStr("avatarId"), params.optionalStr("avatarUrl"), params.optionalStr("backgroundId"), params.optionalStr("backgroundUrl"))
        val primaryAddons = params.optionalBool("usesPrimaryAddons") ?: false
        val allowlist = params.optionalStringList("primaryAddonsAllowlist")
        val addonSource = params.optionalProfileIndex("addonSyncProfileId")
        val copiedAddons = prepareAddonCopy(params, null, addonSource)
        val settingsSource = params.optionalProfileIndex("settingsCopyProfileId")
        settingsSource?.let(::requireProfile)
        ProfileRepository.checkAddonLinkAvailable(null, addonSource)
        var createdIndex: Int? = null
        val result = ProfileRepository.createProfile(
            name = name,
            avatarColorHex = color,
            avatarId = params.optionalStr("avatarId"),
            avatarUrl = params.optionalStr("avatarUrl"),
            usesPrimaryAddons = primaryAddons,
            primaryAddonsAllowlist = allowlist,
            onCreated = { createdIndex = it },
        )
        when (result) {
            ProfileCreationResult.Created -> Unit
            ProfileCreationResult.LimitReached ->
                throw BridgeFeatureException("PROFILE_CREATE_FAILED", "You already have the maximum number of profiles")
            ProfileCreationResult.SignInRequired ->
                throw BridgeFeatureException("PROFILE_CREATE_FAILED", "Sign in again to create a profile")
            ProfileCreationResult.Failed ->
                throw BridgeFeatureException("PROFILE_CREATE_FAILED", "Profile could not be created. Check your connection and try again")
        }
        val created = ProfileRepository.state.value.profiles.firstOrNull { it.profileIndex == createdIndex }
            ?: throw BridgeFeatureException("PROFILE_CREATE_FAILED", "Profile was created, but the profile list could not be refreshed")
        val needsFollowup = params.optionalBool("usesPrimaryPlugins") == true || params.has("backgroundId") || params.has("backgroundUrl")
        if (needsFollowup) {
            ensurePluginsAllowed(params.optionalBool("usesPrimaryPlugins") ?: false)
            ProfileRepository.updateProfile(
                profileIndex = created.profileIndex,
                name = created.name,
                avatarColorHex = created.avatarColorHex,
                avatarId = created.avatarId,
                avatarUrl = created.avatarUrl,
                profileBackgroundId = params.optionalStr("backgroundId"),
                profileBackgroundUrl = params.optionalStr("backgroundUrl"),
                usesPrimaryAddons = created.usesPrimaryAddons,
                usesPrimaryPlugins = params.optionalBool("usesPrimaryPlugins") ?: false,
                primaryAddonsAllowlist = created.primaryAddonsAllowlist,
            )
            val updatedCreated = ProfileRepository.state.value.profiles.firstOrNull { it.profileIndex == created.profileIndex }
            if (updatedCreated == null || updatedCreated.profileBackgroundId != params.optionalStr("backgroundId") ||
                updatedCreated.profileBackgroundUrl != params.optionalStr("backgroundUrl") ||
                updatedCreated.usesPrimaryPlugins != (params.optionalBool("usesPrimaryPlugins") ?: false)
            ) {
                throw BridgeFeatureException("PROFILE_UPDATE_FAILED", "Profile was created, but some requested settings were not saved")
            }
        }
        if (addonSource != null) ProfileRepository.setAddonProfileLink(created.profileIndex, addonSource)
        if (copiedAddons != null) {
            try {
                AddonRepository.saveIndependentProfileAddons(created.profileIndex, copiedAddons)
            } catch (error: kotlinx.coroutines.CancellationException) {
                throw error
            } catch (error: Exception) {
                throw BridgeFeatureException("PROFILE_CREATED_ADDON_COPY_FAILED", "Profile was created, but add-ons could not be copied. Open All profiles and edit ${created.name} to retry")
            }
        }
        if (settingsSource != null && settingsSource != ProfileRepository.activeProfileId &&
            settingsSource != created.profileIndex &&
            AuthRepository.state.value.let { it is AuthState.Authenticated && !it.isAnonymous }
        ) {
            val settingsCopied = ProfileSettingsSync.seedProfileFrom(settingsSource, created.profileIndex)
            val homeLayoutCopied = HomeCatalogSettingsSyncService.seedProfileFrom(settingsSource, created.profileIndex)
            if (!settingsCopied && !homeLayoutCopied) {
                throw BridgeFeatureException(
                    "PROFILE_CREATED_SETTINGS_COPY_FAILED",
                    "Profile was created, but settings could not be copied. Open All profiles and edit ${created.name} to adjust them",
                )
            }
        }
        return snapshot()
    }

    private suspend fun update(params: JsonObject): JsonElement {
        val index = params.int("id")
        val profile = requireProfile(index)
        val addonSource = if (params.has("addonSyncProfileId")) params.optionalProfileIndex("addonSyncProfileId") else profile.addonSyncProfileId
        val copiedAddons = prepareAddonCopy(params, index, addonSource)
        if (addonSource != profile.addonSyncProfileId) ProfileRepository.checkAddonLinkAvailable(index, addonSource)
        val name = params.optionalStr("name")?.trim()?.requireValidName() ?: profile.name
        val addons = params.optionalBool("usesPrimaryAddons") ?: profile.usesPrimaryAddons
        val plugins = params.optionalBool("usesPrimaryPlugins") ?: profile.usesPrimaryPlugins
        if (plugins != profile.usesPrimaryPlugins) ensurePluginsAllowed(plugins)
        // Only what changes is checked: a saved member picture must not block other edits once access ends.
        validateCosmetics(
            params.optionalStr("avatarId")?.takeIf { it != profile.avatarId },
            params.optionalStr("avatarUrl")?.takeIf { it != profile.avatarUrl },
            params.optionalStr("backgroundId")?.takeIf { it != profile.profileBackgroundId },
            params.optionalStr("backgroundUrl")?.takeIf { it != profile.profileBackgroundUrl },
        )
        val saved = ProfileRepository.updateProfile(
            profileIndex = index,
            name = name,
            avatarColorHex = params.optionalStr("avatarColorHex") ?: profile.avatarColorHex,
            avatarId = if (params.has("avatarId")) params.optionalStr("avatarId") else profile.avatarId,
            avatarUrl = if (params.has("avatarUrl")) params.optionalStr("avatarUrl") else profile.avatarUrl,
            profileBackgroundId = if (params.has("backgroundId")) params.optionalStr("backgroundId") else profile.profileBackgroundId,
            profileBackgroundUrl = if (params.has("backgroundUrl")) params.optionalStr("backgroundUrl") else profile.profileBackgroundUrl,
            usesPrimaryAddons = addons,
            usesPrimaryPlugins = plugins,
            primaryAddonsAllowlist = if (params.has("primaryAddonsAllowlist")) params.optionalStringList("primaryAddonsAllowlist") else profile.primaryAddonsAllowlist,
        )
        val updated = ProfileRepository.state.value.profiles.firstOrNull { it.profileIndex == index }
        if (
            !saved || updated == null || updated.name != name ||
            updated.avatarColorHex != (params.optionalStr("avatarColorHex") ?: profile.avatarColorHex) ||
            updated.avatarId != (if (params.has("avatarId")) params.optionalStr("avatarId") else profile.avatarId) ||
            updated.avatarUrl != (if (params.has("avatarUrl")) params.optionalStr("avatarUrl") else profile.avatarUrl) ||
            updated.profileBackgroundId != (if (params.has("backgroundId")) params.optionalStr("backgroundId") else profile.profileBackgroundId) ||
            updated.profileBackgroundUrl != (if (params.has("backgroundUrl")) params.optionalStr("backgroundUrl") else profile.profileBackgroundUrl) ||
            updated.usesPrimaryAddons != addons || updated.usesPrimaryPlugins != plugins ||
            updated.primaryAddonsAllowlist != (if (params.has("primaryAddonsAllowlist")) params.optionalStringList("primaryAddonsAllowlist") else profile.primaryAddonsAllowlist)
        ) {
            throw BridgeFeatureException("PROFILE_UPDATE_FAILED", "Profile changes were not saved")
        }
        if (params.has("addonSyncProfileId")) ProfileRepository.setAddonProfileLink(index, addonSource)
        if (copiedAddons != null) AddonRepository.importProfileAddons(index, copiedAddons)
        return snapshot()
    }

    private suspend fun prepareAddonCopy(params: JsonObject, target: Int?, liveSource: Int?): List<AddonRow>? {
        val source = params.optionalProfileIndex("addonCopyProfileId") ?: return null
        requireProfile(source)
        if (source == target || liveSource != null) throw BridgeFeatureException("INVALID_ARGUMENT", "Choose a different profile and turn off Sync all add-ons to copy")
        val urls = params.optionalStringList("addonCopyUrls")
            ?: throw BridgeFeatureException("INVALID_ARGUMENT", "Select the add-ons to copy")
        if (target != null && urls.isEmpty()) throw BridgeFeatureException("INVALID_ARGUMENT", "Select at least one add-on to import")
        AddonRepository.flushPendingPushes()
        val rows = withRecommendedSubtitles(AddonRepository.readProfileAddonSnapshot(source))
        val kids = params.optionalBool("kidsEnabled") == true || target?.let { requireProfile(it).kidsEnabled } == true
        return selectCopiedAddons(rows, urls, kids)
    }

    internal fun selectCopiedAddons(rows: List<AddonRow>, urls: List<String>, kidsEnabled: Boolean = false): List<AddonRow> {
        if (urls.any { url -> rows.none { it.url == url } }) throw BridgeFeatureException("INVALID_ARGUMENT", "Source add-ons changed. Reload the selection and try again")
        return rows.sortedBy { it.sortOrder }.filter { it.url in urls && (!kidsEnabled || !isKidsConflictingAddon(it)) }.distinctBy { it.url }
    }

    private suspend fun delete(params: JsonObject): JsonElement {
        val index = params.int("id")
        requireProfile(index)
        val wasActive = ProfileRepository.activeProfileId == index
        ProfileRepository.deleteProfile(index)
        if (ProfileRepository.state.value.profiles.any { it.profileIndex == index }) {
            throw BridgeFeatureException("PROFILE_DELETE_FAILED", "Profile could not be deleted")
        }
        com.nuvio.app.core.storage.DesktopStorage.clearProfileData(index)
        if (wasActive) ProfileRepository.switchToProfile(ProfileRepository.activeProfileId)
        return snapshot()
    }

    private suspend fun pin(params: JsonObject, operation: String): JsonElement {
        val index = params.int("id")
        val profile = requireProfile(index)
        if (operation == "verify" || operation == "set") requireFourDigitPin(params.str("pin"))
        if ((operation == "set" || operation == "clear") && profile.pinEnabled) {
            val current = params.optionalStr("currentPin")
                ?: throw BridgeFeatureException("PROFILE_PIN_REQUIRED", "Enter the current four digit PIN")
            requireFourDigitPin(current)
            val verified = ProfileRepository.verifyPin(index, current)
            if (!verified.unlocked) throw BridgeFeatureException("PROFILE_PIN_REJECTED", verified.message ?: "The profile PIN is incorrect")
        }
        val result = when (operation) {
            "verify" -> ProfileRepository.verifyPin(index, params.str("pin"))
            "set" -> ProfileRepository.setPin(index, params.str("pin"), params.optionalStr("currentPin"))
            "clear" -> ProfileRepository.clearPin(index, params.optionalStr("currentPin"))
            else -> {
                val authenticated = AuthRepository.state.value
                if (authenticated !is com.nuvio.app.core.auth.AuthState.Authenticated || authenticated.isAnonymous) {
                    throw BridgeFeatureException("PROFILE_PIN_PASSWORD_UNAVAILABLE", "Account password verification requires a signed-in account")
                }
                val cleared = ProfileRepository.clearPinWithPassword(index, params.str("accountPassword"))
                if (!cleared.unlocked) throw BridgeFeatureException("PROFILE_PIN_CLEAR_FAILED", cleared.message ?: "The profile PIN could not be cleared")
                return snapshot()
            }
        }
        if (operation == "verify") com.nuvio.desktop.bridge.StartupMarks.mark("pin-checked")
        if (operation == "verify" && result.unlocked) rememberVerified(index, params.str("pin")) else forgetVerified()
        if (operation != "verify" && !result.unlocked) {
            throw BridgeFeatureException("PROFILE_PIN_UPDATE_FAILED", result.message ?: "The profile PIN could not be updated")
        }
        return buildJsonObject {
            put("unlocked", result.unlocked); put("retryAfterSeconds", result.retryAfterSeconds)
            putNullable("message", result.message)
            put("snapshot", snapshot())
        }
    }

    private fun requireProfile(index: Int): NuvioProfile = ProfileRepository.state.value.profiles
        .firstOrNull { it.profileIndex == index }
        ?: throw BridgeFeatureException("PROFILE_NOT_FOUND", "Profile does not exist")

    internal fun requireFourDigitPin(pin: String) {
        if (!pin.matches(Regex("[0-9]{4}"))) throw BridgeFeatureException("INVALID_PROFILE_PIN", "Enter a four digit PIN")
    }

    private fun ensurePluginsAllowed(enabled: Boolean) {
        if (enabled && !AppFeaturePolicy.pluginsEnabled) {
            throw BridgeFeatureException("CAPABILITY_UNAVAILABLE", "Plugins are unavailable in this app build")
        }
    }

    private fun validateCosmetics(avatarId: String?, avatarUrl: String?, backgroundId: String?, backgroundUrl: String?) {
        val access = MemberAccessRepository.access.value
        if (!avatarUrl.isNullOrBlank() && normalizedAvatarUrl(avatarUrl) == null) {
            throw BridgeFeatureException("INVALID_AVATAR_URL", "Avatar URL must be a valid HTTP or HTTPS URL")
        }
        if (avatarId != null) {
            val avatar = AvatarRepository.avatars.value.firstOrNull { it.id == avatarId }
                ?: throw BridgeFeatureException("AVATAR_NOT_AVAILABLE", "Selected avatar is not available")
            if (avatar.memberOnly && !access.entitlements.includes(CosmeticEntitlement.PROFILE_AVATARS)) {
                throw BridgeFeatureException("CAPABILITY_UNAVAILABLE", "This avatar requires profile avatar access")
            }
        }
        if (backgroundId != null || !backgroundUrl.isNullOrBlank()) {
            if (!access.entitlements.includes(CosmeticEntitlement.PROFILE_BACKGROUNDS)) {
                throw BridgeFeatureException("CAPABILITY_UNAVAILABLE", "Profile backgrounds require profile background access")
            }
            if (backgroundId != null && ProfileBackgroundRepository.catalog.value.none { it.id == backgroundId }) {
                throw BridgeFeatureException("BACKGROUND_NOT_AVAILABLE", "Selected profile background is not available")
            }
            if (!backgroundUrl.isNullOrBlank() && normalizedAvatarUrl(backgroundUrl) == null) {
                throw BridgeFeatureException("INVALID_BACKGROUND_URL", "Background URL must be a valid HTTP or HTTPS URL")
            }
        }
    }

    private fun String.requireValidName(): String {
        if (isBlank()) throw BridgeFeatureException("INVALID_PROFILE_NAME", "Profile name cannot be empty")
        if (length > 40) throw BridgeFeatureException("INVALID_PROFILE_NAME", "Profile name is too long")
        return this
    }

    private fun profileJson(profile: NuvioProfile) = buildJsonObject {
        put("id", profile.profileIndex); put("name", profile.name); put("avatarColorHex", profile.avatarColorHex)
        putNullable("avatarId", profile.avatarId); putNullable("avatarUrl", profile.avatarUrl)
        putNullable("backgroundId", profile.profileBackgroundId); putNullable("backgroundUrl", profile.profileBackgroundUrl)
        put("kidsEnabled", profile.kidsEnabled); put("kidsMaxRating", profile.kidsMaxRating); putNullable("kidsServiceUrl", profile.kidsServiceUrl)
        put("locked", profile.pinEnabled); putNullable("pinLockedUntil", profile.pinLockedUntil)
        put("usesPrimaryAddons", profile.usesPrimaryAddons); put("usesPrimaryPlugins", profile.usesPrimaryPlugins)
        put("addonSyncProfileId", profile.addonSyncProfileId?.let(::JsonPrimitive) ?: JsonNull)
        put("primaryAddonsAllowlist", profile.primaryAddonsAllowlist?.let { JsonArray(it.map(::JsonPrimitive)) } ?: JsonNull)
    }

    private fun JsonObject.has(key: String) = containsKey(key)
    private fun JsonObject.optionalProfileIndex(key: String): Int? {
        val value = this[key] ?: return null
        if (value == JsonNull) return null
        return (value as? JsonPrimitive)?.intOrNull?.takeIf { it in 1..MAX_PROFILES }
            ?: throw BridgeFeatureException("INVALID_ARGUMENT", "$key must be an available profile")
    }
    private fun JsonObject.str(key: String): String = optionalStr(key) ?: throw BridgeFeatureException("INVALID_ARGUMENT", "$key is required")
    private fun JsonObject.int(key: String): Int = this[key]?.jsonPrimitive?.intOrNull ?: throw BridgeFeatureException("INVALID_ARGUMENT", "$key must be an integer")
    private fun JsonObject.bool(key: String): Boolean = optionalBool(key) ?: throw BridgeFeatureException("INVALID_ARGUMENT", "$key must be a boolean")
    private fun JsonObject.optionalBool(key: String): Boolean? = this[key]?.takeUnless { it == JsonNull }?.jsonPrimitive?.booleanOrNull
    private fun JsonObject.optionalStr(key: String): String? = this[key]?.takeUnless { it == JsonNull }?.jsonPrimitive?.contentOrNull
    private fun JsonObject.optionalStringList(key: String): List<String>? = when (val value = this[key]) {
        null, JsonNull -> null
        is JsonArray -> value.map { it.jsonPrimitive.content }
        else -> throw BridgeFeatureException("INVALID_ARGUMENT", "$key must be an array of strings")
    }
    private fun kotlinx.serialization.json.JsonObjectBuilder.putNullable(key: String, value: String?) { put(key, value?.let(::JsonPrimitive) ?: JsonNull) }
}
