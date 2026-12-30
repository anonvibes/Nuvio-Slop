package com.nuvio.app.core.sync

import kotlin.time.Instant

/** The edit time held in a pending-settings marker ("milliseconds:random"). */
internal fun pendingSettingsEditedAt(marker: String?): Long? = marker?.substringBefore(':')?.toLongOrNull()

/**
 * Whether a settings change that never reached the cloud should be uploaded over the cloud copy.
 * The newest change wins. The cloud copy only wins when another device changed it since the last
 * sync and both times are known and the cloud's is later.
 */
internal fun keepUnsentSettings(editedAtMs: Long?, cloudUpdatedAt: String?, cloudChangedSinceSync: Boolean): Boolean {
    if (!cloudChangedSinceSync || editedAtMs == null) return true
    val cloudAtMs = cloudUpdatedAt?.let { runCatching { Instant.parse(it).toEpochMilliseconds() }.getOrNull() }
    return cloudAtMs == null || cloudAtMs <= editedAtMs
}
