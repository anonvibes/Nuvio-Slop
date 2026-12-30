package com.nuvio.app.features.trailer

/**
 * A copy of an HLS master playlist that lists only the variant a player would pick anyway: the one with the
 * highest BANDWIDTH (mpv's default `hls-bitrate=max`; height breaks a tie), with that variant's audio group.
 * Subtitle and other renditions are kept, every URI made absolute.
 *
 * Why: FFmpeg's HLS demuxer downloads every variant and rendition playlist, one after another, before the
 * first frame. A YouTube master lists ~16 variants, and each of those playlists takes ~0.7 s, so a YouTube
 * stream took ~25 s to start on desktop. Opening the slim copy: 2.5 s against 18.6 s for the full master
 * (ffprobe, 2026-12-08).
 *
 * Returns null when the master lists no variant (then it is not a master playlist and is used as it is).
 */
internal fun slimHlsMaster(masterText: String, masterUrl: String): String? {
    val lines = masterText.lineSequence().map { it.trim() }.filter { it.isNotEmpty() }.toList()

    var chosenIndex = -1
    var chosenBandwidth = -1L
    var chosenHeight = -1
    for (index in lines.indices) {
        val line = lines[index]
        if (!line.startsWith("#EXT-X-STREAM-INF:")) continue
        val uri = lines.getOrNull(index + 1) ?: continue
        if (uri.startsWith("#")) continue
        val attributes = hlsAttributes(line)
        val bandwidth = attributes["BANDWIDTH"]?.toLongOrNull() ?: 0L
        val height = attributes["RESOLUTION"]?.substringAfter('x', "")?.toIntOrNull() ?: 0
        if (bandwidth > chosenBandwidth || (bandwidth == chosenBandwidth && height > chosenHeight)) {
            chosenIndex = index
            chosenBandwidth = bandwidth
            chosenHeight = height
        }
    }
    if (chosenIndex < 0) return null

    val audioGroup = hlsAttributes(lines[chosenIndex])["AUDIO"]
    val out = StringBuilder()
    var index = 0
    while (index < lines.size) {
        val line = lines[index]
        when {
            line.startsWith("#EXT-X-STREAM-INF:") -> {
                // A variant line is followed by its URI line; both go, unless it is the chosen one.
                if (index == chosenIndex) {
                    out.append(line).append('\n')
                    out.append(absoluteHlsUri(masterUrl, lines[index + 1])).append('\n')
                }
                index += 2
                continue
            }
            line.startsWith("#EXT-X-I-FRAME-STREAM-INF:") -> Unit
            line.startsWith("#EXT-X-MEDIA:") -> {
                val attributes = hlsAttributes(line)
                val otherAudioGroup = attributes["TYPE"] == "AUDIO" && audioGroup != null &&
                    attributes["GROUP-ID"] != audioGroup
                if (!otherAudioGroup) out.append(absoluteMediaUri(masterUrl, line)).append('\n')
            }
            line.startsWith("#") -> out.append(line).append('\n')
            // A URI line without a variant line in front of it: not part of a well-formed master; dropped.
            else -> Unit
        }
        index++
    }
    return out.toString()
}

private val HlsAttribute = Regex("""([A-Z0-9-]+)=("[^"]*"|[^,]*)""")
private val HlsMediaUri = Regex("""URI="([^"]*)"""")

internal fun hlsAttributes(line: String): Map<String, String> =
    HlsAttribute.findAll(line.substringAfter(':'))
        .associate { match -> match.groupValues[1] to match.groupValues[2].removeSurrounding("\"") }

private fun absoluteMediaUri(masterUrl: String, line: String): String =
    line.replace(HlsMediaUri) { match -> "URI=\"${absoluteHlsUri(masterUrl, match.groupValues[1])}\"" }

internal fun absoluteHlsUri(masterUrl: String, uri: String): String {
    if (uri.startsWith("http://") || uri.startsWith("https://")) return uri
    val scheme = masterUrl.substringBefore("://", "https")
    if (uri.startsWith('/')) {
        val host = masterUrl.substringAfter("://", "").substringBefore('/')
        return "$scheme://$host$uri"
    }
    val base = masterUrl.substringBefore('?').substringBeforeLast('/')
    return "$base/$uri"
}
