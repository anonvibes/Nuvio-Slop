package com.nuvio.app.features.calendar

import com.nuvio.app.core.time.parseEpisodeReleaseEpochMs
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
data class CalendarRetry(
    val failures: Int,
    @SerialName("retry_at") val retryAt: Long,
)

/** The official app also keeps a sync cursor and pending uploads here; this fork does not upload. */
@Serializable
data class CalendarSnapshot(
    val series: List<CalendarSeries> = emptyList(),
    val retries: Map<String, CalendarRetry> = emptyMap(),
)

internal fun CalendarSnapshot.withResults(
    results: List<Pair<CalendarTarget, EpisodeScheduleResult>>,
    nowMs: Long,
): CalendarSnapshot {
    if (results.isEmpty()) return this
    val byId = series.associateByTo(LinkedHashMap()) { it.contentId }
    val nextRetries = retries.toMutableMap()
    for ((target, result) in results) {
        val id = target.contentId
        when (result) {
            is EpisodeScheduleResult.Found -> {
                val schedule = result.schedule
                val episodes = trimCalendarEpisodes(schedule.episodes, nowMs)
                byId[id] = CalendarSeries(
                    contentId = id,
                    contentType = target.contentType,
                    name = schedule.name ?: target.name,
                    poster = schedule.poster ?: target.poster,
                    background = schedule.background ?: target.background,
                    logo = schedule.logo ?: target.logo,
                    episodes = episodes,
                    fetchedAt = nowMs,
                    nextRefreshAt = nextCalendarRefreshAt(
                        episodes,
                        nowMs,
                        hasOlderEpisodes = episodes.isEmpty() &&
                            schedule.episodes.any { parseEpisodeReleaseEpochMs(it.released) != null },
                    ),
                )
                nextRetries -= id
            }
            EpisodeScheduleResult.Failed -> {
                val failures = (nextRetries[id]?.failures ?: 0) + 1
                nextRetries[id] = CalendarRetry(failures, calendarRetryAt(failures, nowMs))
            }
        }
    }
    return copy(series = byId.values.toList(), retries = nextRetries)
}

internal fun CalendarSnapshot.pruned(trackedIds: Set<String>, nowMs: Long): CalendarSnapshot {
    val kept = series.filter { it.contentId in trackedIds || !isCalendarStale(it, nowMs) }
    if (kept.size == series.size && retries.keys.all { it in trackedIds }) return this
    return copy(
        series = kept,
        retries = retries.filterKeys { it in trackedIds },
    )
}

