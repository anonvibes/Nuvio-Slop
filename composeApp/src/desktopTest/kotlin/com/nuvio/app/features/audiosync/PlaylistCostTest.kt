package com.nuvio.app.features.audiosync

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertIs

class PlaylistCostTest {
    private val master = """
        #EXTM3U
        #EXT-X-STREAM-INF:AVERAGE-BANDWIDTH=9000000,BANDWIDTH=8000000
        high/index.m3u8
        #EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360
        low/index.m3u8
    """.trimIndent()

    private fun media(end: Boolean = true) = "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXTINF:6.0,\na.ts\n" +
        "#EXTINF:6.0,\nb.ts\n" + if (end) "#EXT-X-ENDLIST\n" else ""

    private fun cost(
        pages: Map<String, String>,
        format: String = "hls",
        sizes: Map<String, Long> = emptyMap(),
    ): PlaylistCost = playlistCost(
        url = "https://example.com/v/start",
        format = format,
        fetch = { url -> pages[url]?.let { PlaylistText(url, it) } },
        sizeOf = { sizes[it] },
    )

    @Test
    fun aMasterPlaylistIsPricedByItsLowestVariant() {
        val known = assertIs<PlaylistCost.Known>(
            cost(mapOf("https://example.com/v/start" to master, "https://example.com/v/low/index.m3u8" to media())),
        )
        assertEquals(100.0, known.bytesPerMs)
        assertEquals(2_000_000L, known.overheadBytes)
        assertEquals(14_000L, known.marginMs)
    }

    @Test
    fun aPlaylistWithoutBandwidthIsPricedByASegment() {
        val pages = mapOf("https://example.com/v/start" to media())
        val known = assertIs<PlaylistCost.Known>(cost(pages, sizes = mapOf("https://example.com/v/b.ts" to 1_200_000L)))
        assertEquals(200.0, known.bytesPerMs)
        assertIs<PlaylistCost.Unusable>(cost(pages))
    }

    @Test
    fun liveStreamsAreRefused() {
        assertIs<PlaylistCost.Unusable>(cost(mapOf("https://example.com/v/start" to media(end = false))))
        val live = """<MPD type="dynamic"><AdaptationSet><Representation bandwidth="1000"/></AdaptationSet></MPD>"""
        assertIs<PlaylistCost.Unusable>(cost(mapOf("https://example.com/v/start" to live), format = "dash"))
    }

    @Test
    fun aDashManifestAddsTheLowestQualityOfEachTrack() {
        val manifest = """<MPD type="static">
            <AdaptationSet><Representation bandwidth="4000000"/><Representation bandwidth="672000"/></AdaptationSet>
            <AdaptationSet><Representation id="a" bandwidth="128000"/></AdaptationSet>
        </MPD>"""
        val known = assertIs<PlaylistCost.Known>(cost(mapOf("https://example.com/v/start" to manifest), format = "dash"))
        assertEquals(100.0, known.bytesPerMs)
        assertEquals(3_000_000L, known.overheadBytes)
    }
}
