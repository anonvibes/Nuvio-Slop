package com.nuvio.app.features.player

import com.sun.net.httpserver.HttpServer
import kotlinx.coroutines.runBlocking
import java.io.File
import java.net.InetSocketAddress
import java.net.URI
import kotlin.test.Test
import kotlin.test.assertEquals

class DesktopExternalSubtitleCacheTest {
    @Test
    fun webSubtitlesBecomeLocalFilesAndFailedOnesAreLeftOut() {
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        server.createContext("/en.srt") { exchange ->
            val body = "1".toByteArray()
            exchange.sendResponseHeaders(200, body.size.toLong())
            exchange.responseBody.use { it.write(body) }
        }
        server.start()
        try {
            val base = "http://127.0.0.1:${server.address.port}"
            val cached = runBlocking {
                SubtitleCacheProvider.cacheForExternalPlayer(
                    listOf(
                        SubtitleInput("$base/missing.srt", "Missing", "en"),
                        SubtitleInput("$base/en.srt", "English", "en"),
                    ),
                )
            }.orEmpty()
            assertEquals(listOf("English"), cached.map { it.name })
            assertEquals("1", File(URI(cached.single().url)).readText())
        } finally {
            server.stop(0)
        }
    }
}
