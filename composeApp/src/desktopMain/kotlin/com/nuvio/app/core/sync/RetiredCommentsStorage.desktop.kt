package com.nuvio.app.core.sync

import com.nuvio.app.core.storage.DesktopStorage
import com.nuvio.app.core.storage.ProfileScopedKey
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

internal actual object RetiredCommentsStorage {
    private const val enabledKey = "trakt_comments_enabled"
    private val store = DesktopStorage.store("nuvio_trakt_comments")

    actual fun exportToSyncPayload(): JsonObject = buildJsonObject {
        store.getBoolean(ProfileScopedKey.of(enabledKey))?.let { put(enabledKey, encodeSyncBoolean(it)) }
    }

    actual fun replaceFromSyncPayload(payload: JsonObject) {
        store.remove(ProfileScopedKey.of(enabledKey))
        payload.decodeSyncBoolean(enabledKey)?.let { store.putBoolean(ProfileScopedKey.of(enabledKey), it) }
    }
}
