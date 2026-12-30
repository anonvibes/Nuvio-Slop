package com.nuvio.app.core.sync

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue
import kotlin.time.Instant
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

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
        assertTrue(keepUnsentSettings(null, null, cloudChangedSinceSync = true))
    }

    @Test
    fun aChangeWithNoTimeLosesToANewerCloudCopy() {
        assertFalse(keepUnsentSettings(null, "2026-01-02T13:00:00Z", cloudChangedSinceSync = true))
        assertTrue(keepUnsentSettings(null, "2026-01-02T13:00:00Z", cloudChangedSinceSync = false))
    }

    @Test
    fun eachSettingKeepsTheSideThatChangedIt() {
        val base = json("""{"theme":{"name":"a","amoled":false},"layout":"x","old":1}""")
        val local = json("""{"theme":{"name":"b","amoled":false},"layout":"x","old":1}""")
        val remote = json("""{"theme":{"name":"a","amoled":true},"layout":"y","new":2}""")

        assertEquals(
            json("""{"theme":{"name":"b","amoled":true},"layout":"y","new":2}"""),
            mergeSettings(base, local, remote, localWinsConflicts = false),
        )
    }

    @Test
    fun aSettingChangedOnBothSidesGoesToTheWinner() {
        val base = json("""{"layout":"x"}""")
        val local = json("""{"layout":"mine"}""")
        val remote = json("""{"layout":"theirs"}""")

        assertEquals(local, mergeSettings(base, local, remote, localWinsConflicts = true))
        assertEquals(remote, mergeSettings(base, local, remote, localWinsConflicts = false))
    }

    @Test
    fun withNoSyncedRecordTheCloudCopyWins() {
        val local = json("""{"layout":"default"}""")
        val remote = json("""{"layout":"theirs"}""")

        assertEquals(remote, reconcileSettings(null, local, remote, localWinsConflicts = true))
    }

    @Test
    fun optionsSavedTogetherAsTextAreMergedOneByOne() {
        val base = group("""{"visible":true,"style":"wide","sort":"a"}""")
        val local = group("""{"visible":false,"style":"wide","sort":"mine"}""")
        val remote = group("""{"visible":true,"style":"poster","sort":"theirs"}""")

        assertEquals(
            group("""{"visible":false,"style":"poster","sort":"mine"}"""),
            mergeSettings(base, local, remote, localWinsConflicts = true),
        )
        assertEquals(
            group("""{"visible":false,"style":"poster","sort":"theirs"}"""),
            mergeSettings(base, local, remote, localWinsConflicts = false),
        )
    }

    @Test
    fun textThatIsNotAGroupOfOptionsIsOneSetting() {
        val base = group("")
        val local = group("""{"sort":"mine"}""")
        val remote = group("""{"sort":"theirs"}""")

        assertEquals(local, mergeSettings(base, local, remote, localWinsConflicts = true))
        assertEquals(remote, mergeSettings(base, local, remote, localWinsConflicts = false))
    }

    private fun group(text: String) = JsonObject(mapOf("payload" to JsonPrimitive(text)))

    private fun json(text: String) = Json.parseToJsonElement(text)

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
