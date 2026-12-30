package com.nuvio.app.features.player.desktop

/*
 * Seekr (https://seekr.tv) seek-bar previews. The lookup, VTT parsing and cue choice are adapted from the Seekr
 * previews SDK (tv.seekr:seekr-core, Apache License 2.0) by way of the multiplatform port in
 * DavidVamaiotu/NuvioMobile-Reshaped.
 */

import com.nuvio.app.core.storage.DesktopStorage
import com.nuvio.app.features.player.SeekPreviewTitle
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.jetbrains.skia.EncodedImageFormat
import org.jetbrains.skia.Image
import org.jetbrains.skia.Rect
import org.jetbrains.skia.Surface
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URI
import java.net.URLEncoder
import java.util.concurrent.atomic.AtomicReference

/** The user's own Seekr API key: kept on this computer only (never part of the sync payload) and never logged. */
object SeekrApiKey {
    private const val STORE = "nuvio_player_settings"
    private const val KEY = "seekr_api_key"

    fun get(): String = DesktopStorage.store(STORE).getString(KEY).orEmpty()

    /** A blank value removes the key. Returns false for something that cannot be a key. */
    fun set(value: String): Boolean {
        val trimmed = value.trim()
        if (trimmed.length > 256 || trimmed.any { it.code !in 33..126 }) return false
        DesktopStorage.store(STORE).putString(KEY, trimmed.takeIf { it.isNotEmpty() })
        return true
    }
}

/** The `/sprites` query for [title], or null when Seekr cannot identify it. */
internal fun seekrQuery(title: SeekPreviewTitle?): String? {
    if (title == null) return null
    val id = title.contentId
        .removePrefix("tmdb:").removePrefix("movie:").removePrefix("series:")
        .substringBefore(':').substringBefore('/').trim()
    val imdb = id.takeIf { it.startsWith("tt") && it.drop(2).all(Char::isDigit) }
    val tmdb = id.toIntOrNull()
    if (imdb == null && tmdb == null) return null
    val season = title.season
    val episode = title.episode
    if (season != null && episode != null) {
        val show = if (imdb != null) "show_imdb_id=$imdb" else "show_tmdb_id=$tmdb"
        return "$show&season=$season&episode=$episode"
    }
    // A series without an episode would be looked up as a film.
    if (title.contentType.lowercase() in setOf("series", "tv", "show")) return null
    return if (imdb != null) "imdb_id=$imdb" else "tmdb_id=$tmdb"
}

private class SeekrCue(val startMs: Long, val sheetUrl: String, val x: Int, val y: Int, val w: Int, val h: Int)

/**
 * One playback's Seekr previews: the track is looked up on the first [writeFrame], sprite sheets are downloaded
 * only when a position on them is asked for, and the last [MaxSheets] are kept until [close]. Every failure is
 * silent. [writeFrame] blocks and is only called from the thumbnailer thread.
 */
internal class SeekrSession(
    private val apiKey: String,
    private val query: String,
    private val durationMs: Long,
) {
    private var cues: List<SeekrCue>? = null
    private var failedLookups = 0
    private val sheets = LinkedHashMap<String, Image>(4, 0.75f, true)

    @Volatile
    private var closed = false

    /** True after a lookup that failed to get through, while another try is still allowed. */
    val lookupPending: Boolean get() = cues == null && failedLookups > 0

    /** Writes the JPEG covering [positionMs] to [output]; false when Seekr has nothing for it. */
    fun writeFrame(positionMs: Long, output: File): Boolean = runCatching {
        if (closed) return false
        val track = cues ?: loadTrack()?.also { cues = it } ?: return false
        val cue = track.lastOrNull { it.startMs <= positionMs } ?: track.firstOrNull() ?: return false
        val sheet = sheet(cue.sheetUrl) ?: return false
        val x = cue.x.coerceIn(0, sheet.width - 1)
        val y = cue.y.coerceIn(0, sheet.height - 1)
        val w = cue.w.coerceIn(1, sheet.width - x)
        val h = cue.h.coerceIn(1, sheet.height - y)
        val outWidth = minOf(w, 320)
        val outHeight = (h.toLong() * outWidth / w).toInt().coerceIn(1, 320)
        val jpeg = Surface.makeRasterN32Premul(outWidth, outHeight).use { surface ->
            surface.canvas.drawImageRect(
                sheet,
                Rect.makeXYWH(x.toFloat(), y.toFloat(), w.toFloat(), h.toFloat()),
                Rect.makeWH(outWidth.toFloat(), outHeight.toFloat()),
            )
            surface.makeImageSnapshot().use { it.encodeToData(EncodedImageFormat.JPEG, 80)?.bytes }
        } ?: return false
        output.writeBytes(jpeg)
        true
    }.getOrDefault(false)

    fun close() {
        closed = true
        synchronized(sheets) { sheets.clear() }
    }

    private fun loadTrack(): List<SeekrCue>? = runCatching {
        // The only request that carries the key; redirects are not followed, so it stays on api.seekr.tv.
        val lookup = download("https://api.seekr.tv/sprites?$query&duration_ms=$durationMs", MaxTextBytes, apiKey)
            ?: return@runCatching emptyList()
        val vttUrl = Json.parseToJsonElement(lookup.decodeToString()).jsonObject["vtt_url"]!!.jsonPrimitive.content
        // st=1 asks for cue times already on the player's timeline.
        val separator = if ('?' in vttUrl) '&' else '?'
        val vtt = download("$vttUrl${separator}st=1", MaxTextBytes) ?: return@runCatching emptyList()
        parseVtt(vtt.decodeToString())
    }.getOrElse { if (++failedLookups < MaxLookups) null else emptyList() }

    private fun parseVtt(vtt: String): List<SeekrCue> {
        val lines = vtt.lines().map(String::trim).filter(String::isNotEmpty)
        return lines.indices.mapNotNull { index ->
            if ("-->" !in lines[index]) return@mapNotNull null
            val startMs = parseTime(lines[index].substringBefore("-->").trim()) ?: return@mapNotNull null
            val payload = lines.getOrNull(index + 1) ?: return@mapNotNull null
            val rect = payload.substringAfterLast("#xywh=", "").split(",").mapNotNull { it.trim().toIntOrNull() }
            if (rect.size != 4) return@mapNotNull null
            SeekrCue(startMs, payload.substringBeforeLast('#'), rect[0], rect[1], rect[2], rect[3])
        }.sortedBy { it.startMs }
    }

    /** `[hh:]mm:ss.mmm` */
    private fun parseTime(time: String): Long? {
        val parts = time.split(":")
        if (parts.size !in 2..3) return null
        val seconds = parts.last().toDoubleOrNull() ?: return null
        val minutes = parts.dropLast(1).fold(0L) { total, part -> total * 60 + (part.toLongOrNull() ?: return null) }
        return minutes * 60_000L + (seconds * 1000).toLong()
    }

    private fun sheet(url: String): Image? {
        synchronized(sheets) { sheets[url] }?.let { return it }
        val bytes = download(url, MaxSheetBytes) ?: return null
        // Decoded once here; cropping the encoded image would decode the whole sheet for every picture.
        val image = Image.makeFromEncoded(bytes).use { encoded ->
            if (encoded.width.toLong() * encoded.height > MaxSheetPixels) return null
            Surface.makeRasterN32Premul(encoded.width, encoded.height).use { surface ->
                surface.canvas.drawImage(encoded, 0f, 0f)
                surface.makeImageSnapshot()
            }
        }
        synchronized(sheets) {
            if (closed) return null
            sheets[url] = image
            while (sheets.size > MaxSheets) sheets.remove(sheets.keys.first())
        }
        return image
    }

    /** HTTPS only, size-limited. [key] is sent only when given, and then redirects are refused. */
    private fun download(url: String, maxBytes: Int, key: String? = null): ByteArray? {
        if (closed) return null
        val uri = URI(url)
        if (!"https".equals(uri.scheme, ignoreCase = true)) return null
        val connection = uri.toURL().openConnection() as HttpURLConnection
        return try {
            connection.connectTimeout = 5_000
            connection.readTimeout = 10_000
            connection.instanceFollowRedirects = key == null
            key?.let { connection.setRequestProperty("X-API-Key", it) }
            val status = connection.responseCode
            // Busy or broken for now: thrown, so the lookup is tried again. Anything else means nothing here.
            if (status == 429 || status in 500..599) throw IOException("Seekr HTTP $status")
            if (status != HttpURLConnection.HTTP_OK) return null
            connection.inputStream.use { it.readNBytes(maxBytes + 1) }.takeIf { it.size <= maxBytes }
        } finally {
            connection.disconnect()
        }
    }

    private companion object {
        const val MaxSheets = 3
        const val MaxLookups = 3
        const val MaxTextBytes = 2 * 1024 * 1024
        const val MaxSheetBytes = 8 * 1024 * 1024
        const val MaxSheetPixels = 16_000_000L
    }
}

/**
 * Seekr first; the local decoder only for what Seekr cannot show, and it is not opened until then. [close] does
 * not close [seekr]: the thumbnailer closes idle sources, while the track stays for the rest of the playback.
 */
internal class SeekrFirstFrameSource(
    private val seekr: SeekrSession?,
    private val openLocal: (() -> SeekPreviewFrameSource?)?,
) : SeekPreviewFrameSource {
    private val local = AtomicReference<SeekPreviewFrameSource?>(null)

    @Volatile
    private var closed = false

    override fun frame(positionMs: Long, output: File, timeoutMs: Long): Long {
        if (seekr?.writeFrame(positionMs, output) == true) return positionMs
        if (closed) return SeekPreviewFrameSource.RETRY_LATER
        val decoder = local.get() ?: openLocal?.invoke()?.also { local.set(it) }
            ?: return if (seekr?.lookupPending == true) {
                SeekPreviewFrameSource.RETRY_LATER
            } else {
                SeekPreviewFrameSource.UNAVAILABLE
            }
        // close() may have run while opening.
        if (closed) {
            close()
            return SeekPreviewFrameSource.RETRY_LATER
        }
        return decoder.frame(positionMs, output, timeoutMs)
    }

    override fun close() {
        closed = true
        local.getAndSet(null)?.close()
    }
}
