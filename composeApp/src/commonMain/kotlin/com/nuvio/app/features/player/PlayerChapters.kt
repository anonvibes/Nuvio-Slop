package com.nuvio.app.features.player

import androidx.compose.runtime.Immutable

/** A chapter of the playing file, as its container lists it. */
@Immutable
data class PlayerChapter(
    val startMs: Long,
    val title: String?,
)

internal object PlayerChapters {

    /**
     * Sorted, one per start time, and only when there are at least two: a lone chapter (often a
     * single "Chapter 1" at 0) has nothing to skip to.
     */
    fun normalize(chapters: List<PlayerChapter>): List<PlayerChapter> {
        val sorted = chapters
            .filter { it.startMs >= 0L }
            .sortedBy { it.startMs }
            .distinctBy { it.startMs }
        return if (sorted.size < 2) emptyList() else sorted
    }

    /** Index of the chapter playing at [positionMs], or -1 before the first one starts. */
    fun indexAt(chapters: List<PlayerChapter>, positionMs: Long): Int =
        chapters.indexOfLast { it.startMs <= positionMs }
}

/**
 * mpv's chapter list read through a string property getter, as the iOS bridge exposes it: the
 * count, then each chapter's start time in seconds and its title.
 */
internal fun mpvChapters(property: (String) -> String?): List<PlayerChapter> {
    val count = property("chapter-list/count")?.trim()?.toIntOrNull() ?: return emptyList()
    return (0 until count).mapNotNull { i ->
        val seconds = property("chapter-list/$i/time")?.trim()?.toDoubleOrNull() ?: return@mapNotNull null
        PlayerChapter(
            startMs = (seconds * 1000.0).toLong(),
            title = property("chapter-list/$i/title")?.trim()?.takeIf { it.isNotBlank() },
        )
    }
}
