package com.nuvio.app.core.sync

import kotlin.time.Instant
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/** The edit time held in a pending-settings marker ("milliseconds:random"). */
internal fun pendingSettingsEditedAt(marker: String?): Long? = marker?.substringBefore(':')?.toLongOrNull()

/**
 * Whether a settings change that never reached the cloud beats the cloud copy. The newest change
 * wins, judged by the last write to the whole record: times are not kept per setting. A change with
 * no recorded time loses to a cloud copy that another device changed since the last sync.
 */
internal fun keepUnsentSettings(editedAtMs: Long?, cloudUpdatedAt: String?, cloudChangedSinceSync: Boolean): Boolean {
    if (!cloudChangedSinceSync) return true
    val cloudAtMs = cloudUpdatedAt?.let { runCatching { Instant.parse(it).toEpochMilliseconds() }.getOrNull() }
        ?: return true
    return editedAtMs != null && cloudAtMs <= editedAtMs
}

/**
 * What both sides should hold. Setting by setting, so an unsent change does not undo what another
 * device changed. With no [synced] record a local copy may be little but first-run defaults, so the
 * cloud copy wins.
 */
internal fun reconcileSettings(synced: JsonElement?, local: JsonElement, remote: JsonElement, localWinsConflicts: Boolean): JsonElement =
    if (synced == null) remote else mergeSettings(synced, local, remote, localWinsConflicts)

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
    else -> mergeJsonText(base, local, remote, localWins) ?: if (localWins) local else remote
}

/** Several settings are a whole group saved as JSON text; merge the settings inside it. */
private fun mergeJsonText(base: JsonElement?, local: JsonElement?, remote: JsonElement?, localWins: Boolean): JsonElement? {
    val baseGroup = jsonGroup(base) ?: return null
    val localGroup = jsonGroup(local) ?: return null
    val remoteGroup = jsonGroup(remote) ?: return null
    return when (val merged = mergeSetting(baseGroup, localGroup, remoteGroup, localWins)) {
        localGroup -> local
        remoteGroup -> remote
        else -> JsonPrimitive(merged.toString())
    }
}

private fun jsonGroup(value: JsonElement?): JsonObject? {
    val text = (value as? JsonPrimitive)?.takeIf { it.isString }?.content ?: return null
    return runCatching { Json.parseToJsonElement(text) as? JsonObject }.getOrNull()
}
