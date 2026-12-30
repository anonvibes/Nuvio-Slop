package com.nuvio.app.features.plugins

import com.nuvio.app.features.addons.httpRequestRaw
import com.sun.net.httpserver.HttpServer
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import java.net.InetSocketAddress
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertIs
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

class PluginDownloadTest {
    private val files = mutableMapOf<String, ByteArray>()

    private fun serve(block: suspend (String) -> Unit) {
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        server.createContext("/") { exchange ->
            val bytes = files[exchange.requestURI.path]
            exchange.sendResponseHeaders(if (bytes == null) 404 else 200, bytes?.size?.toLong() ?: -1)
            bytes?.let { exchange.responseBody.write(it) }
            exchange.close()
        }
        server.start()
        try {
            runBlocking { block("http://127.0.0.1:${server.address.port}") }
        } finally {
            server.stop(0)
        }
    }

    @Test
    fun `raw responses keep binary bytes`() = serve { base ->
        val binary = byteArrayOf(0, -1, -2, 65, -128)
        files["/data.bin"] = binary

        val response = httpRequestRaw("GET", "$base/data.bin", emptyMap(), "")

        assertContentEquals(binary, response.bodyBytes)
    }

    @Test
    fun `a partly failed add is reported and stays due for a retry`() = serve { base ->
        files["/manifest.json"] =
            """{"name":"Repo","version":"1","scrapers":[{"id":"a","name":"A","version":"1","filename":"a.js"},{"id":"b","name":"B","version":"1","filename":"b.js"}]}"""
                .encodeToByteArray()
        files["/a.js"] = "a".encodeToByteArray()
        val url = "$base/manifest.json"
        PluginRepository.clearLocalState()
        try {
            val added = assertIs<AddPluginRepositoryResult.Success>(PluginRepository.addRepository(url))
            assertNotNull(added.repository.errorMessage)
            assertEquals(0L, added.repository.lastUpdated)

            files["/b.js"] = "b".encodeToByteArray()
            PluginRepository.refreshRepository(url, pushAfterRefresh = false)
            val state = withTimeout(10_000) {
                PluginRepository.uiState.first { it.repositories.none(PluginRepositoryItem::isRefreshing) }
            }

            assertEquals(2, state.scrapers.size)
            assertNull(state.repositories.single().errorMessage)
            assertTrue(state.repositories.single().lastUpdated > 0L)
        } finally {
            PluginRepository.removeRepository(url)
        }
    }

    @Test
    fun `a failed provider download keeps the installed provider switched off`() = serve { base ->
        files["/manifest.json"] =
            """{"name":"Repo","version":"1","scrapers":[{"id":"a","name":"A","version":"1","filename":"a.js"},{"id":"b","name":"B","version":"1","filename":"b.js"}]}"""
                .encodeToByteArray()
        files["/a.js"] = "a".encodeToByteArray()
        files["/b.js"] = "b".encodeToByteArray()
        val url = "$base/manifest.json"
        PluginRepository.clearLocalState()
        try {
            PluginRepository.addRepository(url)
            val id = "${url.lowercase()}:b"
            PluginRepository.toggleScraper(id, false)
            files.remove("/b.js")

            PluginRepository.refreshRepository(url, pushAfterRefresh = false)
            val state = withTimeout(10_000) {
                PluginRepository.uiState.first { it.repositories.none(PluginRepositoryItem::isRefreshing) }
            }

            assertTrue(state.scrapers.any { it.id == id })
            assertFalse(state.scrapers.single { it.id == id }.enabled)
        } finally {
            PluginRepository.removeRepository(url)
        }
    }
}
