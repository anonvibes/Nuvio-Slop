package com.nuvio.app.core.storage

import com.nuvio.app.core.sync.decodeSyncBoolean
import com.nuvio.app.core.sync.decodeSyncString
import com.nuvio.app.core.sync.encodeSyncBoolean
import com.nuvio.app.core.sync.encodeSyncString
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/**
 * The yes/no and text settings of one store that are synced for the current profile.
 * The order of [keys] is the order of the exported payload, which sync compares as text.
 */
internal class SyncedSettings(
    private val store: DesktopStorage.Store,
    private val keys: List<String>,
    private val textKeys: Set<String>,
) {
    fun export(): JsonObject = buildJsonObject {
        keys.forEach { key ->
            val scoped = ProfileScopedKey.of(key)
            if (key in textKeys) {
                store.getString(scoped)?.let { put(key, encodeSyncString(it)) }
            } else {
                store.getBoolean(scoped)?.let { put(key, encodeSyncBoolean(it)) }
            }
        }
    }

    /** Call inside `store.update`: every synced key is cleared, then set from [payload] when present. */
    fun replaceFrom(payload: JsonObject) {
        store.removeAll(keys.map(ProfileScopedKey::of))
        keys.forEach { key ->
            val scoped = ProfileScopedKey.of(key)
            if (key in textKeys) {
                payload.decodeSyncString(key)?.let { store.putString(scoped, it) }
            } else {
                payload.decodeSyncBoolean(key)?.let { store.putBoolean(scoped, it) }
            }
        }
    }
}
