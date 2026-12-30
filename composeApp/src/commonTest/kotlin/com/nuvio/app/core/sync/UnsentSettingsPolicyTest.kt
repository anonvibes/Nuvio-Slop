package com.nuvio.app.core.sync

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue
import kotlin.time.Instant

class UnsentSettingsPolicyTest {
    private val editedAt = Instant.parse("2026-01-02T12:00:00Z").toEpochMilliseconds()

    @Test
    fun theNewerChangeWins() {
        assertTrue(keepUnsentSettings(editedAt, "2026-01-02T11:00:00.123456+00:00", cloudChangedSinceSync = true))
        assertFalse(keepUnsentSettings(editedAt, "2026-01-02T13:00:00.123456+00:00", cloudChangedSinceSync = true))
    }

    @Test
    fun anUnsentChangeWinsWhenTheTimesCannotBeCompared() {
        assertTrue(keepUnsentSettings(editedAt, null, cloudChangedSinceSync = true))
        assertTrue(keepUnsentSettings(editedAt, "not a time", cloudChangedSinceSync = true))
        assertTrue(keepUnsentSettings(null, "2026-01-02T13:00:00Z", cloudChangedSinceSync = true))
    }

    @Test
    fun anUnsentChangeWinsWhenTheCloudCopyIsStillTheOneLastSynced() {
        assertTrue(keepUnsentSettings(editedAt, "2026-01-02T13:00:00Z", cloudChangedSinceSync = false))
    }

    @Test
    fun readsTheEditTimeFromAMarker() {
        assertEquals(1234L, pendingSettingsEditedAt("1234:-99"))
        assertNull(pendingSettingsEditedAt(null))
    }
}
