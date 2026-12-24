package com.nuvio.app.features.trailer

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

class HlsSlimMasterTest {
    private val masterUrl = "https://manifest.googlevideo.com/api/manifest/hls_variant/id/abc/file/index.m3u8"

    // The shape of the master YouTube's visionOS client returned on 2026-12-08 (URIs shortened).
    private val master = """
        #EXTM3U
        #EXT-X-INDEPENDENT-SEGMENTS
        #EXT-X-MEDIA:URI="https://manifest.googlevideo.com/a233.m3u8",TYPE=AUDIO,GROUP-ID="233",NAME="Default",DEFAULT=YES,AUTOSELECT=YES
        #EXT-X-MEDIA:URI="https://manifest.googlevideo.com/a234.m3u8",TYPE=AUDIO,GROUP-ID="234",NAME="Default",DEFAULT=YES,AUTOSELECT=YES
        #EXT-X-MEDIA:URI="https://www.youtube.com/api/timedtext?v=x&lang=en&fmt=vtt",TYPE=SUBTITLES,GROUP-ID="vtt",LANGUAGE="en",NAME="English",DEFAULT=NO,AUTOSELECT=YES
        #EXT-X-MEDIA:URI="https://www.youtube.com/api/timedtext?v=x&lang=hi&fmt=vtt",TYPE=SUBTITLES,GROUP-ID="vtt",LANGUAGE="hi",NAME="Hindi",DEFAULT=NO,AUTOSELECT=YES
        #EXT-X-STREAM-INF:BANDWIDTH=316961,CODECS="avc1.4D4015,mp4a.40.5",RESOLUTION=426x240,FRAME-RATE=24,AUDIO="233",SUBTITLES="vtt",CLOSED-CAPTIONS=NONE
        https://manifest.googlevideo.com/v240.m3u8
        #EXT-X-STREAM-INF:BANDWIDTH=5615080,CODECS="avc1.640028,mp4a.40.2",RESOLUTION=1920x1080,FRAME-RATE=24,AUDIO="234",SUBTITLES="vtt",CLOSED-CAPTIONS=NONE
        https://manifest.googlevideo.com/v1080avc.m3u8
        #EXT-X-STREAM-INF:BANDWIDTH=19032781,CODECS="vp09.00.50.08,mp4a.40.2",RESOLUTION=3840x2160,FRAME-RATE=24,AUDIO="234",SUBTITLES="vtt",CLOSED-CAPTIONS=NONE
        https://manifest.googlevideo.com/v2160vp9.m3u8
        #EXT-X-STREAM-INF:BANDWIDTH=3174494,CODECS="vp09.00.40.08,mp4a.40.2",RESOLUTION=1920x1080,FRAME-RATE=24,AUDIO="234",SUBTITLES="vtt",CLOSED-CAPTIONS=NONE
        https://manifest.googlevideo.com/v1080vp9.m3u8
    """.trimIndent()

    @Test
    fun keepsOnlyTheHighestBandwidthVariantWithItsAudioGroupAndAllSubtitles() {
        val slim = slimHlsMaster(master, masterUrl)!!.lines().filter { it.isNotEmpty() }

        assertEquals(listOf("https://manifest.googlevideo.com/v2160vp9.m3u8"), slim.filter { it.startsWith("https://") })
        assertEquals(1, slim.count { it.startsWith("#EXT-X-STREAM-INF:") })
        assertTrue(slim.single { it.startsWith("#EXT-X-STREAM-INF:") }.contains("BANDWIDTH=19032781"))
        val audio = slim.filter { it.contains("TYPE=AUDIO") }
        assertEquals(1, audio.size)
        assertTrue(audio.single().contains("GROUP-ID=\"234\""))
        assertEquals(2, slim.count { it.contains("TYPE=SUBTITLES") })
        assertEquals(listOf("#EXTM3U", "#EXT-X-INDEPENDENT-SEGMENTS"), slim.take(2))
    }

    @Test
    fun aBandwidthTieGoesToTheTallerVariant() {
        val tied = """
            #EXTM3U
            #EXT-X-STREAM-INF:BANDWIDTH=1000,RESOLUTION=1280x720
            https://h/720.m3u8
            #EXT-X-STREAM-INF:BANDWIDTH=1000,RESOLUTION=1920x1080
            https://h/1080.m3u8
        """.trimIndent()

        assertTrue(slimHlsMaster(tied, masterUrl)!!.contains("https://h/1080.m3u8"))
        assertTrue(!slimHlsMaster(tied, masterUrl)!!.contains("https://h/720.m3u8"))
    }

    @Test
    fun relativeUrisBecomeAbsolute() {
        val relative = """
            #EXTM3U
            #EXT-X-MEDIA:URI="audio/a.m3u8",TYPE=AUDIO,GROUP-ID="a",NAME="x"
            #EXT-X-STREAM-INF:BANDWIDTH=1000,AUDIO="a"
            video/v.m3u8
            #EXT-X-STREAM-INF:BANDWIDTH=500,AUDIO="a"
            /root/low.m3u8
        """.trimIndent()

        val slim = slimHlsMaster(relative, "https://cdn.example/path/master.m3u8?token=1")!!

        assertTrue(slim.contains("URI=\"https://cdn.example/path/audio/a.m3u8\""))
        assertTrue(slim.lines().contains("https://cdn.example/path/video/v.m3u8"))
        assertTrue(!slim.contains("low.m3u8"))
    }

    @Test
    fun onlyTheAppsSlimMasterFilesGetTheNetworkWhitelist() {
        val slimFile = "file:/C:/Users/x/AppData/Local/Nuvio/Cache/youtube-hls/nuvio-youtube-hls-326953ec-1796711837141.m3u8"

        assertEquals(
            "protocol_whitelist=%35%file,http,https,tls,tcp,crypto,data",
            TrailerExtractionPlatform.slimMasterLavfOptions(slimFile),
        )
        assertNull(TrailerExtractionPlatform.slimMasterLavfOptions("file:/C:/Downloads/movie.m3u8"))
        assertNull(TrailerExtractionPlatform.slimMasterLavfOptions("file:/C:/Downloads/nuvio-youtube-hls-1.mkv"))
        assertNull(TrailerExtractionPlatform.slimMasterLavfOptions("https://h/nuvio-youtube-hls-1.m3u8"))
    }

    @Test
    fun aMediaPlaylistIsNotAMaster() {
        val media = """
            #EXTM3U
            #EXT-X-TARGETDURATION:6
            #EXTINF:5.0,
            https://h/seg1.ts
        """.trimIndent()

        assertNull(slimHlsMaster(media, masterUrl))
    }
}
