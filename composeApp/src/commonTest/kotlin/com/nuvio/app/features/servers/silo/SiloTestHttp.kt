package com.nuvio.app.features.servers.silo

import com.nuvio.app.features.servers.RecordingHttp
import io.ktor.client.request.HttpRequestData
import io.ktor.http.content.TextContent

internal typealias SiloTestHttp = RecordingHttp

internal val HttpRequestData.text: String
    get() = (body as? TextContent)?.text.orEmpty()
