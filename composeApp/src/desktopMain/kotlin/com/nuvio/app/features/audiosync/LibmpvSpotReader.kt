package com.nuvio.app.features.audiosync

import co.touchlab.kermit.Logger
import com.nuvio.app.core.storage.DesktopStorage
import com.nuvio.app.features.player.desktop.DesktopHostOs
import com.nuvio.app.features.player.desktop.NativePlayerBridge
import com.sun.jna.Library
import com.sun.jna.Native
import com.sun.jna.Pointer
import java.io.File
import java.io.RandomAccessFile
import java.net.HttpURLConnection
import java.net.URI
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.Locale
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min

@Suppress("FunctionName")
private interface LibMpv : Library {
    fun mpv_create(): Pointer?
    fun mpv_initialize(ctx: Pointer): Int
    fun mpv_set_option_string(ctx: Pointer, name: String, data: String): Int
    fun mpv_command(ctx: Pointer, args: Array<String?>): Int
    fun mpv_set_property_string(ctx: Pointer, name: String, data: String): Int
    fun mpv_wait_event(ctx: Pointer, timeout: Double): Pointer
    fun mpv_get_property_string(ctx: Pointer, name: String): Pointer?
    fun mpv_free(data: Pointer)
    fun mpv_terminate_destroy(ctx: Pointer)
}

internal object LibmpvSpotReader : AudioSyncSpotReader {
    private const val SAMPLE_RATE = 16_000
    private const val BYTES_PER_SAMPLE = 4
    private const val CHUNK_SAMPLES = SAMPLE_RATE
    private const val READAHEAD_MS = 2_000L
    private const val MAX_SEEK_MISS_MS = 30_000L
    private const val MIN_SPEED_RATIO = 3.0
    private const val WAIT_SECONDS = 0.1
    private const val HTTP_TIMEOUT_MS = 15_000
    private const val MAX_PLAYLIST_BYTES = 4_000_000

    private const val EVENT_SHUTDOWN = 1
    private const val EVENT_END_FILE = 7
    private const val EVENT_FILE_LOADED = 8
    private const val EVENT_PLAYBACK_RESTART = 21

    private val log = Logger.withTag("NuvioAudioSync")

    private val mpv: LibMpv? by lazy {
        runCatching { candidates() }.getOrDefault(emptyList()).firstNotNullOfOrNull { path ->
            runCatching {
                Native.load(path, LibMpv::class.java, mapOf(Library.OPTION_STRING_ENCODING to "UTF-8"))
            }.getOrNull()
        }.also { if (it == null) log.w { "libmpv is not available for audio sampling" } }
    }

    private fun candidates(): List<String> {
        NativePlayerBridge.ensureLoaded()
        val directory = NativePlayerBridge.nativeLibraryDirectory
        return when (DesktopHostOs.current) {
            DesktopHostOs.WINDOWS -> listOfNotNull(directory?.resolve("libmpv-2.dll")?.absolutePath, "libmpv-2.dll")
            DesktopHostOs.MACOS -> listOfNotNull(directory?.resolve("libmpv.2.dylib")?.absolutePath, "libmpv.2.dylib")
            DesktopHostOs.LINUX -> listOf("libmpv.so.2", "libmpv.so")
            DesktopHostOs.UNKNOWN -> emptyList()
        }
    }

    override fun isUnmetered(): Boolean = true

    override fun read(request: AudioSyncSpotRequest, sink: AudioSyncSpotSink): AudioSyncSpotResult {
        val library = mpv ?: return AudioSyncSpotResult(0, 0, "audio decoder unavailable")
        val directory = DesktopStorage.cacheDir.resolve("audiosync").toFile().also { it.mkdirs() }
        val startedAt = System.nanoTime()
        var bytes = 0L
        var sampled = 0
        var failure: String? = null
        var bytesPerMs = 0.0
        var overheadBytes = 0L
        var marginMs = READAHEAD_MS
        val hls = lazy { costOf(request, "hls") }
        val dash = lazy { costOf(request, "dash") }
        for ((index, spotStartMs) in request.spotsMs.withIndex()) {
            if (sink.isCancelled() || bytes >= request.maxBytes) break
            val share = max(0L, request.targetBytes - bytes) / (request.spotsMs.size - index)
            val elapsedMs = (System.nanoTime() - startedAt) / 1_000_000.0
            val fast = bytesPerMs <= 0.0 || elapsedMs <= 0.0 ||
                bytes / elapsedMs >= MIN_SPEED_RATIO * bytesPerMs
            val pcm = File.createTempFile("spot", ".pcm", directory)
            try {
                var tooLarge = false
                val spot = readSpot(library, request, spotStartMs, pcm, sink) { format, fileBytesPerMs ->
                    val cost = when (format) {
                        "hls" -> hls.value
                        "dash" -> dash.value
                        else -> null
                    }
                    if (cost is PlaylistCost.Unusable) return@readSpot SpotLength(0L, cost.reason)
                    val known = cost as? PlaylistCost.Known
                    bytesPerMs = known?.bytesPerMs ?: fileBytesPerMs
                    overheadBytes = known?.overheadBytes ?: 0L
                    marginMs = known?.marginMs ?: READAHEAD_MS
                    val rate = bytesPerMs
                    if (rate <= 0.0) return@readSpot SpotLength(request.spotMs, null)
                    val remaining = request.maxBytes - bytes
                    val budgetMs = ((min(share, remaining) - overheadBytes) / rate).toLong() - marginMs
                    // A playlist is fetched in whole segments, so even its shortest spot must fit the limit.
                    val shortestFits = known == null ||
                        (request.minSpotMs + marginMs) * rate + overheadBytes <= remaining
                    val length = when {
                        budgetMs >= request.spotMs -> request.spotMs
                        budgetMs >= request.minSpotMs -> budgetMs
                        fast && shortestFits -> request.minSpotMs
                        else -> 0L
                    }
                    tooLarge = length == 0L
                    SpotLength(length, null)
                }
                if (tooLarge && sampled == 0) failure = "this stream needs too much data to sample"
                if (spot.failure != null) {
                    failure = spot.failure
                    break
                }
                if (spot.decodedMs <= 0L) continue
                if (bytesPerMs > 0.0) bytes += ((spot.decodedMs + marginMs) * bytesPerMs).toLong() + overheadBytes
                if (emit(pcm, spotStartMs, spot.lengthMs, sink)) {
                    sampled++
                    sink.onSpotEnd()
                }
            } finally {
                pcm.delete()
            }
        }
        return AudioSyncSpotResult(sampled, bytes, failure)
    }

    private class Spot(val decodedMs: Long, val failure: String?, val lengthMs: Long = 0L)

    private class SpotLength(val ms: Long, val failure: String?)

    private fun readSpot(
        library: LibMpv,
        request: AudioSyncSpotRequest,
        spotStartMs: Long,
        pcm: File,
        sink: AudioSyncSpotSink,
        lengthFor: (format: String, fileBytesPerMs: Double) -> SpotLength,
    ): Spot {
        val handle = library.mpv_create() ?: return Spot(0, "audio decoder unavailable")
        try {
            val options = buildList {
                add("config" to "no")
                add("terminal" to "no")
                // "no" lets mpv quit before the load command reaches it.
                add("idle" to "once")
                // Loaded paused, so the length can be chosen before any audio is decoded.
                add("pause" to "yes")
                // Only the audio is wanted: the smallest variant of an adaptive stream.
                add("hls-bitrate" to "min")
                add("vid" to "no")
                add("sid" to "no")
                add("ytdl" to "no")
                add("load-scripts" to "no")
                add("audio-display" to "no")
                add("input-default-bindings" to "no")
                add("cache" to "no")
                add("demuxer-readahead-secs" to (READAHEAD_MS / 1_000).toString())
                add("network-timeout" to "20")
                add("hr-seek" to "yes")
                add("ao" to "pcm")
                add("ao-pcm-file" to pcm.absolutePath)
                add("ao-pcm-waveheader" to "no")
                add("audio-format" to "float")
                add("audio-samplerate" to SAMPLE_RATE.toString())
                add("audio-channels" to "mono")
                add("start" to seconds(spotStartMs))
                add("end" to seconds(spotStartMs + request.spotMs))
                request.audioLanguage?.takeIf { it.isNotBlank() }?.let { add("alang" to it) }
                request.headers.forEach { (name, value) ->
                    when {
                        name.equals("User-Agent", ignoreCase = true) -> add("user-agent" to value)
                        name.equals("Referer", ignoreCase = true) -> add("referrer" to value)
                        else -> add("http-header-fields-append" to "$name: $value")
                    }
                }
            }
            options.forEach { (name, value) -> library.mpv_set_option_string(handle, name, value) }
            if (library.mpv_initialize(handle) < 0) return Spot(0, "audio decoder unavailable")
            library.mpv_command(handle, arrayOf("loadfile", request.url, null))
            var lengthMs = request.spotMs
            var started = false
            while (true) {
                if (sink.isCancelled()) return Spot(0, null)
                val event = library.mpv_wait_event(handle, WAIT_SECONDS).getInt(0)
                when (event) {
                    EVENT_FILE_LOADED -> {
                        if (property(library, handle, "seekable") == "no") return Spot(0, "stream cannot seek")
                        val size = property(library, handle, "file-size")?.toLongOrNull() ?: 0L
                        val durationMs = property(library, handle, "duration")?.toDoubleOrNull()?.times(1_000.0) ?: 0.0
                        val length = lengthFor(
                            property(library, handle, "file-format").orEmpty(),
                            if (size > 0 && durationMs > 0.0) size / durationMs else 0.0,
                        )
                        if (length.ms <= 0L) return Spot(0, length.failure)
                        lengthMs = length.ms
                        library.mpv_set_property_string(handle, "end", seconds(spotStartMs + lengthMs))
                        library.mpv_set_property_string(handle, "pause", "no")
                    }
                    EVENT_PLAYBACK_RESTART -> if (!started) {
                        started = true
                        val positionMs = property(library, handle, "time-pos")?.toDoubleOrNull()?.times(1_000.0)
                        if (positionMs != null && abs(positionMs - spotStartMs) > MAX_SEEK_MISS_MS) {
                            return Spot(0, "stream cannot seek")
                        }
                    }
                    EVENT_END_FILE, EVENT_SHUTDOWN -> break
                }
                // mpv stops at the end set above; this only guards against it reading on.
                if (started && pcm.length() / BYTES_PER_SAMPLE >= (lengthMs + 2_000L) * SAMPLE_RATE / 1_000) break
            }
            val decodedMs = pcm.length() / BYTES_PER_SAMPLE * 1_000 / SAMPLE_RATE
            return Spot(min(decodedMs, lengthMs), null, lengthMs)
        } finally {
            library.mpv_terminate_destroy(handle)
        }
    }

    private fun emit(pcm: File, spotStartMs: Long, lengthMs: Long, sink: AudioSyncSpotSink): Boolean {
        val decoded = (pcm.length() / BYTES_PER_SAMPLE).toInt()
        // On HLS the output opens with a scrap of audio from the start of the segment, before the
        // spot itself: whatever exceeds the requested length is that scrap.
        val excess = (decoded - lengthMs * SAMPLE_RATE / 1_000).toInt().coerceIn(0, SAMPLE_RATE)
        val total = decoded - excess
        if (total <= 0) return false
        RandomAccessFile(pcm, "r").use { file ->
            val bytes = ByteArray(CHUNK_SAMPLES * BYTES_PER_SAMPLE)
            var offset = 0
            file.seek(excess.toLong() * BYTES_PER_SAMPLE)
            while (offset < total) {
                if (sink.isCancelled()) return false
                val count = min(CHUNK_SAMPLES, total - offset)
                file.readFully(bytes, 0, count * BYTES_PER_SAMPLE)
                val samples = FloatArray(count)
                ByteBuffer.wrap(bytes, 0, count * BYTES_PER_SAMPLE).order(ByteOrder.LITTLE_ENDIAN)
                    .asFloatBuffer().get(samples, 0, count)
                val timeUs = spotStartMs * 1_000L + offset * 1_000_000L / SAMPLE_RATE
                sink.onPcm(samples, count, SAMPLE_RATE, timeUs)
                offset += count
            }
        }
        return true
    }

    private fun costOf(request: AudioSyncSpotRequest, format: String): PlaylistCost = playlistCost(
        url = request.url,
        format = format,
        fetch = { fetchPlaylist(it, request.headers) },
        sizeOf = { fetchSize(it, request.headers) },
    )

    private fun connect(url: String, headers: Map<String, String>): HttpURLConnection? {
        if (!url.startsWith("http://", ignoreCase = true) && !url.startsWith("https://", ignoreCase = true)) return null
        return (URI(url).toURL().openConnection() as HttpURLConnection).apply {
            connectTimeout = HTTP_TIMEOUT_MS
            readTimeout = HTTP_TIMEOUT_MS
            headers.forEach { (name, value) -> setRequestProperty(name, value) }
        }
    }

    private fun fetchPlaylist(url: String, headers: Map<String, String>): PlaylistText? = runCatching {
        connect(url, headers)?.let { connection ->
            try {
                if (connection.responseCode !in 200..299) {
                    null
                } else {
                    val body = connection.inputStream.use { it.readNBytes(MAX_PLAYLIST_BYTES) }
                    PlaylistText(connection.url.toString(), body.toString(Charsets.UTF_8))
                }
            } finally {
                connection.disconnect()
            }
        }
    }.getOrNull()

    private fun fetchSize(url: String, headers: Map<String, String>): Long? = runCatching {
        connect(url, headers)?.let { connection ->
            try {
                connection.setRequestProperty("Range", "bytes=0-0")
                when (connection.responseCode) {
                    206 -> connection.getHeaderField("Content-Range")?.substringAfterLast('/')?.toLongOrNull()
                    200 -> connection.contentLengthLong.takeIf { it > 0 }
                    else -> null
                }
            } finally {
                connection.disconnect()
            }
        }
    }.getOrNull()

    private fun property(library: LibMpv, handle: Pointer, name: String): String? {
        val value = library.mpv_get_property_string(handle, name) ?: return null
        return try {
            value.getString(0, "UTF-8")
        } finally {
            library.mpv_free(value)
        }
    }

    private fun seconds(ms: Long): String = String.format(Locale.ROOT, "%.3f", ms / 1_000.0)
}
