package com.nuvio.app.features.streams

/**
 * Builds a target filename string by replacing episode/season numbers in the
 * current filename with the next episode's numbers. Used for precise stream
 * matching when binge group alone is ambiguous.
 */
object FilenameEpisodeMatcher {

    fun matches(candidateFilename: String?, expectedFilename: String?): Boolean {
        if (candidateFilename.isNullOrBlank() || expectedFilename.isNullOrBlank()) return false
        return candidateFilename.equals(expectedFilename, ignoreCase = true)
    }

    /**
     * [filename] with its first episode marker moved to [nextSeason] and [nextEpisode], keeping the
     * zero padding and separators. Returned unchanged when it has no marker.
     */
    fun nextFilename(filename: String, nextSeason: Int?, nextEpisode: Int): String {
        sXeY.find(filename)?.let { match ->
            val (s, season, e, episode) = match.destructured
            val newSeason = (nextSeason ?: season.toInt()).toString().padStart(season.length, '0')
            val newEpisode = nextEpisode.toString().padStart(episode.length, '0')
            return filename.replaceRange(match.range, "$s$newSeason$e$newEpisode")
        }
        seasonXepisode.find(filename)?.let { match ->
            val (season, separator, episode) = match.destructured
            val newSeason = (nextSeason ?: season.toInt()).toString().padStart(season.length, '0')
            val newEpisode = nextEpisode.toString().padStart(episode.length, '0')
            return filename.replaceRange(match.range, "$newSeason$separator$newEpisode")
        }
        episodeOnly.find(filename)?.let { match ->
            val (prefix, separator, episode) = match.destructured
            val newEpisode = nextEpisode.toString().padStart(episode.length, '0')
            return filename.replaceRange(match.range, "$prefix$separator$newEpisode")
        }
        return filename
    }

    private val sXeY = Regex("""(?i)(S)\s*(\d{1,3})\s*(E)\s*(\d{1,4})""")

    // 01x03, 1x03 (negative lookbehind for digit avoids matching 1920x1080)
    private val seasonXepisode = Regex("""(?<!\d)(\d{1,2})([xX])(\d{1,4})""")

    private val episodeOnly = Regex("""(?i)\b(E[Pp]?)([.\s]?)(\d{1,4})\b""")
}
