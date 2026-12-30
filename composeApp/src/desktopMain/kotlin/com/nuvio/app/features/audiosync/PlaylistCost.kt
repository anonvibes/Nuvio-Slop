package com.nuvio.app.features.audiosync

import java.net.URI

/**
 * What reading one spot of an HLS or DASH stream costs. mpv reports the playlist's own size as the
 * file size, so the data rate has to come from the playlist, or a segment, itself.
 */
internal sealed interface PlaylistCost {
    class Known(
        val bytesPerMs: Double,
        /** Fetched on every open besides the spot: the start of each variant, probed by the demuxer. */
        val overheadBytes: Long,
        /** Audio time downloaded besides the spot: whole segments around it and readahead. */
        val marginMs: Long,
    ) : PlaylistCost

    class Unusable(val reason: String) : PlaylistCost
}

internal class PlaylistText(val url: String, val body: String)

private const val PROBE_BYTES = 1_000_000L
private const val MAX_PROBED_VARIANTS = 5
private const val MIN_MARGIN_MS = 6_000L
private const val MAX_MARGIN_MS = 30_000L
private const val DASH_MARGIN_MS = 15_000L
private const val UNREADABLE = "the stream's playlist could not be read"
private const val UNKNOWN_RATE = "how much data this stream needs cannot be told"
private const val LIVE = "live streams cannot be sampled"

private val bandwidthAttribute = Regex("""(?:^|[:,\s])BANDWIDTH=(\d+)""")
private val adaptationSet = Regex("""<AdaptationSet\b.*?</AdaptationSet>""", RegexOption.DOT_MATCHES_ALL)
private val dashBandwidth = Regex("""\sbandwidth\s*=\s*["'](\d+)["']""")
private val dynamicManifest = Regex("""<MPD\b[^>]*\stype\s*=\s*["']dynamic["']""")

/**
 * [format] is mpv's "hls" or "dash". [fetch] returns a playlist's text with the address it finally
 * came from; [sizeOf] a segment's size in bytes. Both return null on failure.
 */
internal fun playlistCost(
    url: String,
    format: String,
    fetch: (String) -> PlaylistText?,
    sizeOf: (String) -> Long?,
): PlaylistCost {
    val playlist = fetch(url) ?: return PlaylistCost.Unusable(UNREADABLE)
    return if (format == "dash") dashCost(playlist.body) else hlsCost(playlist, fetch, sizeOf)
}

private fun playlistLines(body: String): List<String> = body.lines().map { it.trim() }.filter { it.isNotEmpty() }

private fun hlsCost(
    playlist: PlaylistText,
    fetch: (String) -> PlaylistText?,
    sizeOf: (String) -> Long?,
): PlaylistCost {
    val lines = playlistLines(playlist.body)
    val variants = lines.withIndex().filter { it.value.startsWith("#EXT-X-STREAM-INF:") }.mapNotNull { (index, line) ->
        val bandwidth = bandwidthAttribute.find(line)?.groupValues?.get(1)?.toLongOrNull() ?: return@mapNotNull null
        val uri = lines.drop(index + 1).firstOrNull { !it.startsWith("#") } ?: return@mapNotNull null
        bandwidth to uri
    }
    // The reader asks mpv for the lowest variant (hls-bitrate=min).
    val lowest = variants.minByOrNull { it.first }
    val media = if (lowest == null) {
        playlist
    } else {
        resolve(playlist.url, lowest.second)?.let(fetch) ?: return PlaylistCost.Unusable(UNREADABLE)
    }
    val mediaLines = playlistLines(media.body)
    if (mediaLines.none { it == "#EXT-X-ENDLIST" }) return PlaylistCost.Unusable(LIVE)
    val targetSeconds = mediaLines.firstOrNull { it.startsWith("#EXT-X-TARGETDURATION:") }
        ?.substringAfter(':')?.toDoubleOrNull() ?: 10.0
    val marginMs = ((targetSeconds * 2_000).toLong() + 2_000L).coerceIn(MIN_MARGIN_MS, MAX_MARGIN_MS)
    val bytesPerMs = if (lowest != null) {
        lowest.first / 8_000.0
    } else {
        segmentRate(media.url, mediaLines, sizeOf) ?: return PlaylistCost.Unusable(UNKNOWN_RATE)
    }
    if (bytesPerMs <= 0.0) return PlaylistCost.Unusable(UNKNOWN_RATE)
    val probed = variants.size.coerceIn(1, MAX_PROBED_VARIANTS)
    return PlaylistCost.Known(bytesPerMs, probed * PROBE_BYTES, marginMs)
}

/** The data rate of a playlist that names no bandwidth, from the size of a segment in its middle. */
private fun segmentRate(base: String, lines: List<String>, sizeOf: (String) -> Long?): Double? {
    var seconds: Double? = null
    var range: Long? = null
    val segments = ArrayList<Triple<String, Double, Long?>>()
    for (line in lines) {
        when {
            line.startsWith("#EXTINF:") -> seconds = line.substringAfter(':').substringBefore(',').toDoubleOrNull()
            line.startsWith("#EXT-X-BYTERANGE:") -> range = line.substringAfter(':').substringBefore('@').toLongOrNull()
            !line.startsWith("#") -> {
                val length = seconds
                if (length != null && length > 0.0) segments += Triple(line, length, range)
                seconds = null
                range = null
            }
        }
    }
    val (uri, length, bytes) = segments.getOrNull(segments.size / 2) ?: return null
    val size = bytes ?: resolve(base, uri)?.let(sizeOf) ?: return null
    return if (size > 0) size / (length * 1_000.0) else null
}

/** The lowest quality of every track set, which is more than mpv reads with video off. */
private fun dashCost(manifest: String): PlaylistCost {
    if (dynamicManifest.containsMatchIn(manifest)) return PlaylistCost.Unusable(LIVE)
    var representations = 0
    val bitsPerSecond = adaptationSet.findAll(manifest).sumOf { set ->
        val rates = dashBandwidth.findAll(set.value).mapNotNull { it.groupValues[1].toLongOrNull() }.toList()
        representations += rates.size
        rates.minOrNull() ?: 0L
    }
    if (bitsPerSecond <= 0L) return PlaylistCost.Unusable(UNKNOWN_RATE)
    val probed = representations.coerceIn(1, MAX_PROBED_VARIANTS)
    return PlaylistCost.Known(bitsPerSecond / 8_000.0, probed * PROBE_BYTES, DASH_MARGIN_MS)
}

private fun resolve(base: String, reference: String): String? =
    runCatching { URI(base).resolve(reference.replace(" ", "%20")).toString() }.getOrNull()
