package com.nuvio.app.features.home

import com.nuvio.app.core.network.NetworkCondition
import com.nuvio.app.core.network.NetworkStatusRepository
import com.nuvio.app.features.addons.HttpStatusException
import io.ktor.utils.io.errors.IOException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.flow.updateAndGet
import kotlin.time.Duration.Companion.seconds
import kotlin.time.TimeSource

private val HOME_FETCH_RETRY_DELAYS_MS = listOf(500L, 1_000L)
private val HOME_FETCH_RETRY_WINDOW = 10.seconds
/** A server that failed more often than this with no success in between is not retried. */
private const val HOME_FETCH_FAILURES_IN_A_ROW = 5

/**
 * The retries of one Home load: a failed fetch is tried twice more, so a cut connection does not leave
 * a row short or missing. Nothing is retried while there is no internet, when the server keeps failing,
 * after a slow failure, or for an answer that asking again would not change (including 429, too many requests).
 */
internal class HomeFetchRetry {
    private val failuresInARow = MutableStateFlow(emptyMap<String, Int>())

    suspend fun <T> retryQuickFailures(manifestUrl: String, block: suspend () -> T): T {
        val server = manifestUrl.substringAfter("://").substringBefore('/').lowercase()
        var retries = 0
        while (true) {
            val started = TimeSource.Monotonic.markNow()
            try {
                val result = block()
                failuresInARow.update { it - server }
                return result
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                if (!error.mayPass()) throw error
                val failures = failuresInARow.updateAndGet { it + (server to (it[server] ?: 0) + 1) }.getValue(server)
                val giveUp = retries == HOME_FETCH_RETRY_DELAYS_MS.size ||
                    failures > HOME_FETCH_FAILURES_IN_A_ROW ||
                    started.elapsedNow() > HOME_FETCH_RETRY_WINDOW ||
                    NetworkStatusRepository.uiState.value.condition == NetworkCondition.NoInternet
                if (giveUp) throw error
            }
            delay(HOME_FETCH_RETRY_DELAYS_MS[retries++])
        }
    }

    /** A network error, a timeout (408) or a server error. */
    private fun Exception.mayPass(): Boolean =
        if (this is HttpStatusException) status == 408 || status in 500..599 else this is IOException
}
