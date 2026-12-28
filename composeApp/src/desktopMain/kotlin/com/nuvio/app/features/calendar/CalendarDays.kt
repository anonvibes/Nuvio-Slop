package com.nuvio.app.features.calendar

import com.nuvio.app.core.time.EpisodeReleaseDatePlatform
import com.nuvio.app.core.time.isoEpochDay
import com.nuvio.app.core.time.parseEpisodeReleaseEpochMs
import com.nuvio.app.core.time.parseEpisodeReleaseLocalDate
import java.time.LocalDate

internal const val CALENDAR_PAST_DAYS = 7L
internal const val CALENDAR_FUTURE_DAYS = 120L

data class CalendarEntry(
    val contentId: String,
    val contentType: String,
    val name: String,
    val poster: String?,
    val episode: CalendarEpisode,
    val releasedAt: Long,
)

data class CalendarDay(
    val epochDay: Long,
    val entries: List<CalendarEntry>,
) {
    val date: String get() = LocalDate.ofEpochDay(epochDay).toString()
}

internal fun calendarToday(nowMs: Long = EpisodeReleaseDatePlatform.nowEpochMs()): Long =
    EpisodeReleaseDatePlatform.localIsoDateAtEpochMs(nowMs)?.let(::isoEpochDay)
        ?: nowMs.floorDiv(CALENDAR_DAY_MS)

internal fun buildCalendarDays(series: List<CalendarSeries>, from: Long, to: Long): List<CalendarDay> {
    val buckets = HashMap<Long, MutableList<CalendarEntry>>()
    val seen = HashSet<String>()
    for (show in series) {
        for (episode in show.episodes) {
            val date = parseEpisodeReleaseLocalDate(episode.released) ?: continue
            val epochDay = isoEpochDay(date)
            if (epochDay < from || epochDay > to) continue
            val releasedAt = parseEpisodeReleaseEpochMs(episode.released) ?: continue
            if (!seen.add("${show.name.lowercase()}|${episode.season}|${episode.episode}|${episode.released}")) continue
            buckets.getOrPut(epochDay) { ArrayList() } += CalendarEntry(
                contentId = show.contentId,
                contentType = show.contentType,
                name = show.name.ifBlank { show.contentId },
                poster = show.poster,
                episode = episode,
                releasedAt = releasedAt,
            )
        }
    }
    return buckets.entries.sortedBy { it.key }.map { (epochDay, entries) ->
        CalendarDay(
            epochDay = epochDay,
            entries = entries.sortedWith(
                compareBy<CalendarEntry> { it.releasedAt }
                    .thenBy { it.name.lowercase() }
                    .thenBy { it.episode.season }
                    .thenBy { it.episode.episode },
            ),
        )
    }
}
