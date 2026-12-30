package com.nuvio.app.features.calendar

import com.nuvio.app.features.library.LibraryItem
import com.nuvio.app.features.notifications.isSeriesLibraryType
import com.nuvio.app.features.servers.ServerItemRef

internal const val CALENDAR_MAX_PREMIERE_CANDIDATES = 50

private val YEAR_PATTERN = Regex("\\d{4}")

internal fun calendarPremiereCandidates(
    library: List<LibraryItem>,
    progressContentIds: Set<String>,
    progressSeriesIds: Set<String>,
    watchedContentIds: Set<String>,
    siblings: Map<String, Set<String>>,
    isDropped: (String) -> Boolean,
    currentYear: Int,
): List<CalendarTarget> = library.asSequence()
    .filter { item ->
        isSeriesLibraryType(item.type) &&
            item.id.isNotBlank() &&
            !ServerItemRef.isServerId(item.id) &&
            item.isFollowedList()
    }
    .filter { item -> releaseStartYear(item.releaseInfo)?.let { it >= currentYear - 1 } ?: true }
    .filterNot { item ->
        item.id in progressSeriesIds || siblings.validSiblingIds(item.id).any { id ->
            id in progressContentIds || id in watchedContentIds
        }
    }
    .filterNot { item -> isDropped(item.id) || item.isPausedOrDropped() }
    .distinctBy { it.id }
    .sortedByDescending { it.savedAtEpochMs }
    .take(CALENDAR_MAX_PREMIERE_CANDIDATES)
    .map { it.toCalendarTarget() }
    .toList()

internal fun releaseStartYear(releaseInfo: String?): Int? =
    releaseInfo?.let { YEAR_PATTERN.find(it)?.value?.toIntOrNull() }
