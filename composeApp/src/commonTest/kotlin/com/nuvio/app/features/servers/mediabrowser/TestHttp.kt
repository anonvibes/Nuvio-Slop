package com.nuvio.app.features.servers.mediabrowser

import com.nuvio.app.features.servers.RecordingHttp
import io.ktor.client.request.HttpRequestData
import io.ktor.http.content.TextContent

internal class TestHttp(private val responder: (HttpRequestData) -> String = { error("Unexpected request ${it.url}") }) {
    private val http = RecordingHttp { 200 to responder(it) }

    val requests: List<HttpRequestData>
        get() = http.requests

    val client = http.client
}

internal val HttpRequestData.text: String
    get() = (body as TextContent).text
