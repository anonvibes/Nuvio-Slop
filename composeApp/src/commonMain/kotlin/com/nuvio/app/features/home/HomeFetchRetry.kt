package com.nuvio.app.features.home

import com.nuvio.app.features.addons.HttpStatusException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlin.time.Duration.Companion.seconds
import kotlin.time.TimeSource

private val HOME_FETCH_RETRY_DELAYS_MS = listOf(500L, 1_000L)
private val HOME_FETCH_RETRY_WINDOW = 10.seconds

/**
 * Tries a failed fetch twice more, so a cut connection does not leave a row short or missing.
 * A server that took a long time to fail, or refused the request, is not asked again.
 */
internal suspend fun <T> retryQuickFailures(block: suspend () -> T): T {
    for (wait in HOME_FETCH_RETRY_DELAYS_MS) {
        val started = TimeSource.Monotonic.markNow()
        try {
            return block()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            val refused = error is HttpStatusException && error.status in 400..499 &&
                error.status != 408 && error.status != 429
            if (refused || started.elapsedNow() > HOME_FETCH_RETRY_WINDOW) throw error
        }
        delay(wait)
    }
    return block()
}
