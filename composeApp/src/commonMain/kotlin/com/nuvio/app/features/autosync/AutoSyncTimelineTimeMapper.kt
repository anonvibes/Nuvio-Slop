package com.nuvio.app.features.autosync

import kotlin.math.abs
import kotlin.math.roundToLong

internal interface SubtitleTimeMapping {
    fun mapStartMs(originalMs: Long): Long

    fun mapEndMs(originalMs: Long): Long
}

/**
 * Maps original subtitle times onto a retimed AutoSync timeline: the nearest retimed cue boundary
 * when one is close enough, otherwise the timeline's whole-film transform.
 */
internal class AutoSyncTimelineTimeMapper(private val timeline: AutoSyncTimelineRetimeResult) : SubtitleTimeMapping {
    private val startOriginal: LongArray
    private val startRetimed: LongArray
    private val endOriginal: LongArray
    private val endRetimed: LongArray

    init {
        val byStart = timeline.cues.sortedBy { it.originalStartTimeMs }
        val byEnd = timeline.cues.sortedBy { it.originalEndTimeMs }
        startOriginal = LongArray(byStart.size) { byStart[it].originalStartTimeMs }
        startRetimed = LongArray(byStart.size) { byStart[it].startTimeMs }
        endOriginal = LongArray(byEnd.size) { byEnd[it].originalEndTimeMs }
        endRetimed = LongArray(byEnd.size) { byEnd[it].endTimeMs }
    }

    override fun mapStartMs(originalMs: Long): Long = mapTime(originalMs, startOriginal, startRetimed)

    override fun mapEndMs(originalMs: Long): Long = mapTime(originalMs, endOriginal, endRetimed)

    private fun mapTime(originalMs: Long, originals: LongArray, retimed: LongArray): Long {
        val n = originals.size
        if (n > 0) {
            var low = 0
            var high = n
            while (low < high) {
                val mid = (low + high) ushr 1
                if (originals[mid] < originalMs) low = mid + 1 else high = mid
            }

            val first = (low - 2).coerceAtLeast(0)
            val last = (low + 2).coerceAtMost(n - 1)
            var bestIdx = -1
            var bestError = Long.MAX_VALUE
            var index = first
            while (index <= last) {
                val error = abs(originals[index] - originalMs)
                if (error < bestError) {
                    bestIdx = index
                    bestError = error
                }
                index++
            }
            if (bestIdx >= 0 && bestError <= BOUNDARY_TOLERANCE_MS) {
                if (bestError <= EXACT_BOUNDARY_TOLERANCE_MS) {
                    return retimed[bestIdx].coerceAtLeast(0L)
                }
                // Preserve exact relative timing for filtered events (ASS signs, karaoke syllables,
                // SDH cues) that sit near a dialogue boundary instead of collapsing them onto it.
                val deltaMs =
                    ((originalMs - originals[bestIdx]).toDouble() * timeline.alignmentScale)
                        .roundToLong()
                return (retimed[bestIdx] + deltaMs).coerceAtLeast(0L)
            }
        }

        return (
            originalMs.toDouble() * timeline.alignmentScale +
                timeline.alignmentInterceptMs
            ).roundToLong().coerceAtLeast(0L)
    }

    private companion object {
        const val EXACT_BOUNDARY_TOLERANCE_MS = 20L
        const val BOUNDARY_TOLERANCE_MS = 500L
    }
}
