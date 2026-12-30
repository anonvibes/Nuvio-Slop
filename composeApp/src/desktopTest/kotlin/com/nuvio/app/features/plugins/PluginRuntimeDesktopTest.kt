package com.nuvio.app.features.plugins

import com.nuvio.app.features.plugins.runtime.PluginRuntime
import com.sun.net.httpserver.HttpServer
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import java.net.InetSocketAddress
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import kotlin.test.BeforeTest
import kotlin.test.Test
import kotlin.test.assertEquals

class PluginRuntimeDesktopTest {
    @BeforeTest
    fun resumeSearch() = PluginRuntime.setSearchPaused(false)

    @Test
    fun `desktop runtime executes scraper code`() = runBlocking {
        val results = PluginRuntime.executePlugin(
            code = """
                module.exports.getStreams = async function(tmdbId, mediaType) {
                    return [{
                        title: "Desktop stream " + tmdbId + " " + mediaType,
                        url: "https://example.test/movie.mp4",
                        quality: "1080p",
                        provider: "Desktop Test"
                    }];
                };
            """.trimIndent(),
            tmdbId = "603",
            mediaType = "movie",
            season = null,
            episode = null,
            scraperId = "desktop-runtime-test",
        )

        assertEquals(1, results.size)
        assertEquals("Desktop stream 603 movie", results.single().title)
        assertEquals("https://example.test/movie.mp4", results.single().url)
        assertEquals("1080p", results.single().quality)
        assertEquals("Desktop Test", results.single().provider)
    }

    @Test
    fun `standard page and address helpers behave like the real ones`() = runBlocking {
        val results = PluginRuntime.executePlugin(
            code = """
                module.exports.getStreams = async function() {
                    var $ = require('cheerio').load('<ul><li class="on"><a>one</a></li><li><a>two</a></li></ul>');
                    var url = new URL('//cdn.test/api?token=abc==', 'https://base.test/x');
                    url.searchParams.set('id', '5');
                    var page = [
                        $('li').filter('.on').length,
                        $('ul').children().length,
                        $('a').parent().length,
                        $.html($('a').first())
                    ].join(' ');
                    return [
                        { title: page, url: url.toString() },
                        { title: 'odd', url: 'https://example.test/odd.mp4', size: { bytes: 1 } }
                    ];
                };
            """.trimIndent(),
            tmdbId = "603",
            mediaType = "movie",
            season = null,
            episode = null,
            scraperId = "desktop-runtime-helpers",
        )

        assertEquals(2, results.size)
        assertEquals("1 2 2 <a>one</a>", results.first().title)
        assertEquals("https://cdn.test/api?token=abc%3D%3D&id=5", results.first().url)
    }

    @Test
    fun `aborting a fetch cancels the request`() = runBlocking {
        val release = CountDownLatch(1)
        val executor = Executors.newCachedThreadPool()
        val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
        server.executor = executor
        server.createContext("/") { exchange ->
            release.await(30, TimeUnit.SECONDS)
            exchange.close()
        }
        server.start()
        try {
            val address = "http://127.0.0.1:${server.address.port}/slow"
            // The runtime only returns once its native requests have ended.
            val results = withTimeout(15_000) {
                PluginRuntime.executePlugin(
                    code = """
                        module.exports.getStreams = async function() {
                            async function attempt(delay) {
                                var controller = new AbortController();
                                if (delay !== null) setTimeout(function() { controller.abort(); }, delay);
                                var request = fetch('$address', { signal: controller.signal });
                                if (delay === null) controller.abort();
                                try { await request; return 'answered'; } catch (e) { return e.name; }
                            }
                            var names = [await attempt(200), await attempt(null)];
                            return [{ title: names.join(' '), url: 'https://example.test/a.mp4' }];
                        };
                    """.trimIndent(),
                    tmdbId = "603",
                    mediaType = "movie",
                    season = null,
                    episode = null,
                    scraperId = "desktop-runtime-abort",
                )
            }

            assertEquals("AbortError AbortError", results.single().title)
        } finally {
            release.countDown()
            server.stop(0)
            executor.shutdown()
        }
    }

    @Test
    fun `desktop runtime handles concurrent scraper executions`() = runBlocking {
        val results = coroutineScope {
            (0 until 32).map { index ->
                async(Dispatchers.Default) {
                    PluginRuntime.executePlugin(
                        code = """
                            module.exports.getStreams = async function(tmdbId, mediaType) {
                                await Promise.resolve();
                                return [{
                                    title: "Concurrent stream " + tmdbId + " " + mediaType,
                                    url: "https://example.test/" + tmdbId + ".mp4",
                                    provider: "Desktop Stress Test"
                                }];
                            };
                        """.trimIndent(),
                        tmdbId = index.toString(),
                        mediaType = "movie",
                        season = null,
                        episode = null,
                        scraperId = "desktop-runtime-stress-$index",
                    )
                }
            }.awaitAll()
        }

        assertEquals(32, results.size)
        results.forEachIndexed { index, streams ->
            assertEquals(1, streams.size)
            assertEquals("https://example.test/$index.mp4", streams.single().url)
        }
    }
}
