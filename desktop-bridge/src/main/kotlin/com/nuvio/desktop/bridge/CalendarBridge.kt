package com.nuvio.desktop.bridge

import com.nuvio.app.core.time.EpisodeReleaseDatePlatform
import com.nuvio.app.features.calendar.CalendarRepository
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/**
 * The Calendar screen: recent and upcoming episodes of followed shows, grouped by day.
 * Items keep `id`, `type` and `poster` so a kids profile's title check applies to them.
 */
object CalendarBridge {
    fun dispatch(method: String): JsonElement? = when (method) {
        "calendar.snapshot" -> { CalendarRepository.open(); snapshot() }
        else -> null
    }

    fun snapshot(): JsonObject {
        val view = CalendarRepository.view()
        val now = EpisodeReleaseDatePlatform.nowEpochMs()
        return buildJsonObject {
            put("today", view.today.let(java.time.LocalDate::ofEpochDay).toString())
            put("loading", view.days.isEmpty() && (view.isRefreshing || !view.hasRefreshed))
            put("refreshing", view.isRefreshing)
            put("days", JsonArray(view.days.map { day ->
                buildJsonObject {
                    put("date", day.date)
                    put("items", JsonArray(day.entries.map { entry ->
                        buildJsonObject {
                            put("id", entry.contentId)
                            put("type", entry.contentType)
                            put("name", entry.name)
                            put("poster", entry.poster?.let(::JsonPrimitive) ?: JsonNull)
                            put("videoId", entry.episode.videoId)
                            put("season", entry.episode.season)
                            put("episode", entry.episode.episode)
                            put("episodeTitle", entry.episode.title?.let(::JsonPrimitive) ?: JsonNull)
                            put("releasedAt", entry.releasedAt)
                            put("aired", entry.releasedAt <= now)
                            put("watched", view.isWatched(entry))
                        }
                    }))
                }
            }))
        }
    }
}
