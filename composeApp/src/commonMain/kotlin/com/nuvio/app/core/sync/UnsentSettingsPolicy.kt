package com.nuvio.app.core.sync

import kotlin.time.Instant
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject

/** The edit time held in a pending-settings marker ("milliseconds:random"). */
internal fun pendingSettingsEditedAt(marker: String?): Long? = marker?.substringBefore(':')?.toLongOrNull()

/**
 * Whether a settings change that never reached the cloud beats the cloud copy. The newest change
 * wins. A change with no recorded time loses to a cloud copy that another device changed since the
 * last sync.
 */
internal fun keepUnsentSettings(editedAtMs: Long?, cloudUpdatedAt: String?, cloudChangedSinceSync: Boolean): Boolean {
    if (!cloudChangedSinceSync) return true
    val cloudAtMs = cloudUpdatedAt?.let { runCatching { Instant.parse(it).toEpochMilliseconds() }.getOrNull() }
        ?: return true
    return editedAtMs != null && cloudAtMs <= editedAtMs
}

/**
 * Three-way merge of two settings copies that both started from [base]: each setting takes the side
 * that changed it, and [localWinsConflicts] decides one changed differently on both.
 */
internal fun mergeSettings(base: JsonElement, local: JsonElement, remote: JsonElement, localWinsConflicts: Boolean): JsonElement =
    mergeSetting(base, local, remote, localWinsConflicts) ?: local

/** A null value is a setting that the copy does not hold. */
private fun mergeSetting(base: JsonElement?, local: JsonElement?, remote: JsonElement?, localWins: Boolean): JsonElement? = when {
    local == remote || remote == base -> local
    local == base -> remote
    local is JsonObject && remote is JsonObject -> JsonObject(
        (local.keys + remote.keys).mapNotNull { key ->
            mergeSetting((base as? JsonObject)?.get(key), local[key], remote[key], localWins)?.let { key to it }
        }.toMap(),
    )
    localWins -> local
    else -> remote
}
