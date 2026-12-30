package com.nuvio.app.features.player.skip

import kotlinx.coroutines.test.runTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotEquals

class SkipIntervalCacheTest {
    private val outro = listOf(SkipInterval(1300.0, 1390.0, "ed", "aniskip"))

    private suspend fun SkipIntervalCache.lookUps(result: List<SkipInterval>, fails: Boolean): Int {
        var count = 0
        repeat(2) {
            assertEquals(
                result,
                getOrLookUp("key") { onFailure ->
                    count++
                    if (fails) onFailure()
                    result
                },
            )
        }
        return count
    }

    @Test
    fun aCompleteResultIsRemembered() = runTest {
        assertEquals(1, SkipIntervalCache().lookUps(outro, fails = false))
    }

    @Test
    fun aPartialResultIsAskedForAgain() = runTest {
        assertEquals(2, SkipIntervalCache().lookUps(outro, fails = true))
    }

    @Test
    fun anEmptyResultIsAskedForAgain() = runTest {
        assertEquals(2, SkipIntervalCache().lookUps(emptyList(), fails = false))
    }

    @Test
    fun switchingAnimeSkipOnChangesTheKey() {
        assertNotEquals(skipCacheKey("tt1:1:1", ""), skipCacheKey("tt1:1:1", "client"))
    }
}
