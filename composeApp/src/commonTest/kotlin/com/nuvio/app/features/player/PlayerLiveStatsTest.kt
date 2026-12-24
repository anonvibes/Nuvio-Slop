package com.nuvio.app.features.player

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds
import kotlin.time.TestTimeSource

class PlayerLiveStatsTest {

    /** mpv's string forms, as `mpv_get_property` with MPV_FORMAT_STRING returns them, for a 4K HDR10 file over HTTP. */
    private val hdr10Stream = mapOf(
        "container-fps" to "23.976024",
        "estimated-vf-fps" to "23.975986",
        "display-fps" to "59.940060",
        "video-bitrate" to "18234567.500000",
        "audio-bitrate" to "640000.000000",
        "hwdec-current" to "d3d11va",
        "current-vo" to "gpu-next",
        "current-gpu-context" to "d3d11",
        "gpu-api" to "auto",
        "video-params/pixelformat" to "d3d11",
        "video-params/hw-pixelformat" to "p010",
        "video-params/primaries" to "bt.2020",
        "video-params/gamma" to "pq",
        "video-params/colorlevels" to "limited",
        "video-params/sig-peak" to "4.926108",
        "video-params/min-luma" to "0.005000",
        "video-params/max-luma" to "1000.000000",
        "video-params/max-cll" to "1000.000000",
        "video-params/max-fall" to "400.000000",
        "video-out-params/primaries" to "bt.709",
        "video-out-params/gamma" to "bt.1886",
        "video-out-params/colorlevels" to "full",
        "decoder-frame-drop-count" to "2",
        "frame-drop-count" to "10",
        "vo-delayed-frame-count" to "1",
        "avsync" to "0.012345",
        "current-ao" to "wasapi",
        "audio-out-params/samplerate" to "48000",
        "audio-out-params/hr-channels" to "5.1(side)",
        "audio-out-params/channel-count" to "6",
        "audio-out-params/format" to "floatp",
        "demuxer-cache-duration" to "34.215000",
        "cache-speed" to "4404019",
        "demuxer-cache-state" to """{"seekable-ranges":[{"start":0.000000,"end":46.215000}],"bof-cached":true,""" +
            """"eof-cached":false,"fw-bytes":125829120,"file-cache-bytes":0,"cache-end":46.215000,""" +
            """"reader-pts":12.000000,"cache-duration":34.215000,"raw-input-rate":4404019,""" +
            """"total-bytes":157286400,"underrun":false,"idle":false}""",
        "demuxer-via-network" to "yes",
        "file-format" to "mkv",
        "file-size" to "4831838208",
        "chapter" to "2",
        "chapters" to "12",
    )

    /** A local 1080p SDR file decoded on the CPU; mpv leaves the HDR10 sub-properties unavailable. */
    private val sdrLocalFile = mapOf(
        "container-fps" to "24.000000",
        "display-fps" to "60.000000",
        "hwdec-current" to "no",
        "current-vo" to "gpu-next",
        "gpu-api" to "auto",
        "video-params/pixelformat" to "yuv420p",
        "video-params/primaries" to "bt.709",
        "video-params/gamma" to "bt.1886",
        "video-params/colorlevels" to "limited",
        "video-params/sig-peak" to "1.000000",
        "video-params/max-luma" to "",
        "frame-drop-count" to "0",
        "decoder-frame-drop-count" to "0",
        "avsync" to "-0.000412",
        "cache-speed" to "0",
        "demuxer-via-network" to "no",
        "chapter" to "-1",
        "chapters" to "0",
        "file-format" to "mp4",
    )

    private fun stats(properties: Map<String, String>) = mpvLiveStats { properties[it] }

    private fun rows(stats: PlayerLiveStats, sticky: Set<StreamInfoLiveKey> = emptySet()) =
        streamInfoLiveRows(stats, sticky).associateBy { it.key }

    @Test
    fun parsesAnHdr10StreamFromMpvStrings() {
        val stats = stats(hdr10Stream)

        assertEquals(23.976024, stats.containerFps)
        assertEquals(18_234_568L, stats.videoBitrate)
        assertEquals("d3d11", stats.gpuApi)
        assertEquals(MpvColourParams("bt.2020", "pq", "limited", 4.926108, 0.005, 1000.0, 1000.0, 400.0), stats.sourceColour)
        assertEquals("bt.709", stats.outputColour.primaries)
        assertEquals(157_286_400L, stats.cacheBytes)
        assertEquals(true, stats.viaNetwork)
        assertEquals(2, stats.chapter)
    }

    @Test
    fun hdr10RowsShowColourMetadataAndSplitDrops() {
        val rows = rows(stats(hdr10Stream))

        assertEquals("23.976 fps", rows.getValue(StreamInfoLiveKey.OutputFrameRate).value)
        assertEquals("59.94 Hz", rows.getValue(StreamInfoLiveKey.DisplayRefresh).value)
        assertEquals("gpu-next (d3d11)", rows.getValue(StreamInfoLiveKey.Renderer).value)
        assertEquals("p010 (d3d11)", rows.getValue(StreamInfoLiveKey.PixelFormat).value)
        assertEquals("BT.2020 · PQ", rows.getValue(StreamInfoLiveKey.Colour).value)
        assertEquals(StreamInfoLiveWord.LevelsLimited, rows.getValue(StreamInfoLiveKey.ColourRange).word)
        assertEquals("BT.709 · BT.1886", rows.getValue(StreamInfoLiveKey.OutputColour).value)
        assertEquals("0.005–1000 cd/m²", rows.getValue(StreamInfoLiveKey.MasteringLuminance).value)
        assertEquals("1000 / 400 cd/m²", rows.getValue(StreamInfoLiveKey.ContentLight).value)
        assertFalse(StreamInfoLiveKey.SignalPeak in rows, "mastering metadata makes sig-peak redundant")
        assertEquals("2", rows.getValue(StreamInfoLiveKey.DecoderDrops).value)
        assertEquals("10", rows.getValue(StreamInfoLiveKey.OutputDrops).value)
        assertEquals("1", rows.getValue(StreamInfoLiveKey.DelayedFrames).value)
        assertEquals("+12.3 ms", rows.getValue(StreamInfoLiveKey.AvSync).value)
        assertEquals("640 kbps", rows.getValue(StreamInfoLiveKey.AudioBitrate).value)
        assertEquals("wasapi", rows.getValue(StreamInfoLiveKey.AudioOutput).value)
        assertEquals("48 kHz · 5.1(side) · floatp", rows.getValue(StreamInfoLiveKey.AudioOutputFormat).value)
        assertEquals("34.2 s", rows.getValue(StreamInfoLiveKey.BufferAhead).value)
        assertEquals("150 MB", rows.getValue(StreamInfoLiveKey.CacheSize).value)
        assertEquals("4.2 MB/s", rows.getValue(StreamInfoLiveKey.DownloadSpeed).value)
        assertEquals("mkv", rows.getValue(StreamInfoLiveKey.Container).value)
        assertEquals("4.5 GB", rows.getValue(StreamInfoLiveKey.FileSize).value)
        assertEquals("3 / 12", rows.getValue(StreamInfoLiveKey.Chapter).value)
    }

    @Test
    fun rowsFollowTheKeyOrder() {
        val keys = streamInfoLiveRows(stats(hdr10Stream)).map { it.key }
        assertEquals(keys.sortedBy { it.ordinal }, keys)
    }

    @Test
    fun sdrLocalFileHasNoHdrRowsAndNoDownloadSpeed() {
        val stats = stats(sdrLocalFile)
        val rows = rows(stats)

        assertNull(stats.sourceColour.maxLuma)
        assertNull(stats.gpuApi, "gpu-api=auto names no API")
        assertEquals("gpu-next", rows.getValue(StreamInfoLiveKey.Renderer).value)
        assertEquals("yuv420p", rows.getValue(StreamInfoLiveKey.PixelFormat).value)
        assertEquals("BT.709 · BT.1886", rows.getValue(StreamInfoLiveKey.Colour).value)
        assertEquals("−0.4 ms", rows.getValue(StreamInfoLiveKey.AvSync).value)
        listOf(
            StreamInfoLiveKey.MasteringLuminance,
            StreamInfoLiveKey.ContentLight,
            StreamInfoLiveKey.SignalPeak,
            StreamInfoLiveKey.DownloadSpeed,
            StreamInfoLiveKey.Chapter,
            StreamInfoLiveKey.OutputFrameRate,
            StreamInfoLiveKey.OutputColour,
            StreamInfoLiveKey.CacheSize,
        ).forEach { assertFalse(it in rows, "$it should be absent") }
    }

    @Test
    fun hlgWithoutMasteringMetadataShowsTheSignalPeak() {
        val rows = rows(
            stats(mapOf("video-params/primaries" to "bt.2020", "video-params/gamma" to "hlg", "video-params/sig-peak" to "4.926108")),
        )
        assertEquals("BT.2020 · HLG", rows.getValue(StreamInfoLiveKey.Colour).value)
        assertEquals("4.9×", rows.getValue(StreamInfoLiveKey.SignalPeak).value)
        assertFalse(StreamInfoLiveKey.MasteringLuminance in rows)
    }

    @Test
    fun unavailablePropertiesGiveEmptyStatsAndNoRows() {
        assertEquals(PlayerLiveStats(), mpvLiveStats { null })
        assertEquals(PlayerLiveStats(), mpvLiveStats { "" })
        assertEquals(PlayerLiveStats(), mpvLiveStats { "  " })
        assertEquals(emptyList(), streamInfoLiveRows(PlayerLiveStats()))
    }

    @Test
    fun garbageNumbersAreDropped() {
        val stats = stats(
            mapOf(
                "container-fps" to "nan",
                "display-fps" to "0.000000",
                "video-bitrate" to "-1",
                "file-size" to "abc",
                "video-params/primaries" to "auto",
            ),
        )
        assertEquals(PlayerLiveStats(), stats)
    }

    @Test
    fun cacheBytesFallBackFromTotalToForwardToSubProperty() {
        assertEquals(125_829_120L, stats(mapOf("demuxer-cache-state" to """{"fw-bytes":125829120}""")).cacheBytes)
        assertEquals(
            2048L,
            stats(mapOf("demuxer-cache-state" to "not json", "demuxer-cache-state/fw-bytes" to "2048")).cacheBytes,
        )
        assertNull(stats(mapOf("demuxer-cache-state" to "{}")).cacheBytes)
    }

    @Test
    fun readsNodeNumbersInJsonAndKeyValueForms() {
        assertEquals(123.0, mpvNodeNumber("""{"fw-bytes":123,"total-bytes":456}""", "fw-bytes"))
        assertEquals(456.0, mpvNodeNumber("""{"fw-bytes":123,"total-bytes":456}""", "total-bytes"))
        assertEquals(1.5e9, mpvNodeNumber("""{"total-bytes":1.5e9}""", "total-bytes"))
        assertEquals(7.0, mpvNodeNumber("fw-bytes=7,total-bytes=9", "fw-bytes"))
        assertNull(mpvNodeNumber(null, "fw-bytes"))
        assertNull(mpvNodeNumber("""{"underrun":false}""", "fw-bytes"))
    }

    @Test
    fun aRowThatHadAValueKeepsItsPlaceWithAPlaceholder() {
        val first = stats(hdr10Stream)
        val sticky = nextStreamInfoLiveKeys(first, emptySet())
        assertTrue(StreamInfoLiveKey.DownloadSpeed in sticky)
        assertTrue(StreamInfoLiveKey.AvSync in sticky)

        // Fully buffered and paused: no download speed, no A/V sync.
        val later = first.copy(downloadBytesPerSecond = null, avSyncSeconds = null)
        val stickyRows = streamInfoLiveRows(later, sticky)
        assertEquals(streamInfoLiveRows(first).map { it.key }, stickyRows.map { it.key })
        assertEquals(
            StreamInfoLivePlaceholder,
            stickyRows.single { it.key == StreamInfoLiveKey.DownloadSpeed }.value,
        )
        assertFalse(StreamInfoLiveKey.DownloadSpeed in rows(later), "without the sticky set the row goes")
        assertEquals(sticky, nextStreamInfoLiveKeys(later, sticky))
    }

    @Test
    fun frameRateBitrateAndDecoderKeepTheirLastKnownValues() {
        val previous = stats(hdr10Stream)
        // Right after a seek mpv has no video-bitrate yet; the other values move on.
        val next = previous.copy(videoBitrate = null, containerFps = null, hwdecCurrent = null, decoderDrops = 3)

        val kept = next.keepingLastKnown(previous)
        assertEquals(previous.videoBitrate, kept.videoBitrate)
        assertEquals(previous.containerFps, kept.containerFps)
        assertEquals(previous.hwdecCurrent, kept.hwdecCurrent)
        assertEquals(3L, kept.decoderDrops)
        assertEquals(next, next.keepingLastKnown(null))
        assertEquals(19_000_000L, next.copy(videoBitrate = 19_000_000L).keepingLastKnown(previous).videoBitrate)
    }

    @Test
    fun formatsValues() {
        assertEquals("0 B", formatLiveBytes(0))
        assertEquals("512 B", formatLiveBytes(512))
        assertEquals("2 KB", formatLiveBytes(2048))
        assertEquals("1.5 MB", formatLiveBytes(1_572_864))
        assertEquals("1 GB", formatLiveBytes(1_073_741_824))
        assertEquals("0 ms", formatAvSync(0.00001))
        assertEquals("−4 ms", formatAvSync(-0.004))
        assertEquals("950 bps", formatLiveBitrate(950))
        assertEquals("5 Mbps", formatLiveBitrate(5_000_000))
        assertEquals("23.976", formatLiveDecimal(23.976024, 3))
        assertEquals("-1.5", formatLiveDecimal(-1.5, 1))
        assertEquals("0.005", formatLiveDecimal(0.005, 4))
        assertEquals("1000", formatLiveDecimal(999.6, 0))
        assertEquals("γ 2.2", mpvColourName("gamma2.2"))
        assertEquals("unknown-token", mpvColourName("unknown-token"))
    }

    @Test
    fun leaseIsHeldOnlyWhileRenewedWithinTheTimeout() {
        val time = TestTimeSource()
        val lease = StreamInfoLiveLease(timeSource = time, timeout = 3.seconds)
        assertFalse(lease.isHeld, "not held before the panel opens")

        lease.renew()
        time += 2900.milliseconds
        assertTrue(lease.isHeld)

        lease.renew()
        time += 2.seconds
        assertTrue(lease.isHeld, "a renewal restarts the timeout")

        time += 1.seconds
        assertFalse(lease.isHeld, "no renewal for 3 s ends it")

        lease.renew()
        lease.end()
        assertFalse(lease.isHeld, "closing the panel ends it at once")
    }
}
