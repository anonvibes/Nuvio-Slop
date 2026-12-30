package com.nuvio.app.features.watching.sync

import com.nuvio.app.features.addons.RawHttpResponse
import com.nuvio.app.features.trakt.TraktWatchedHttpException
import kotlinx.coroutines.test.runTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith

class TraktHistoryPostTest {

    @Test
    fun `a rate limited history change is sent again`() = runTest {
        var attempts = 0

        val result = postTraktHistory(
            send = { response(if (++attempts == 1) 429 else 201) },
            sleep = {},
        )

        assertEquals(201, result.status)
        assertEquals(2, attempts)
    }

    @Test
    fun `an error reply fails instead of passing as done`() = runTest {
        var attempts = 0

        val error = assertFailsWith<TraktWatchedHttpException> {
            postTraktHistory(send = { attempts += 1; response(503) }, sleep = {})
        }

        assertEquals(503, error.status)
        assertEquals(1, attempts)
    }

    private fun response(status: Int) = RawHttpResponse(
        status = status,
        statusText = "",
        url = "https://api.trakt.tv/sync/history",
        body = "",
        headers = emptyMap(),
    )
}
