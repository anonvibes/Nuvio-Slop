package com.nuvio.app.features.player

internal const val SleepTimerFadeDurationMs = 10_000L

internal enum class SleepTimerOption(val wire: String, val durationMs: Long?) {
    Off("off", null),
    Minutes15("15", 15 * 60_000L),
    Minutes30("30", 30 * 60_000L),
    Minutes45("45", 45 * 60_000L),
    Minutes60("60", 60 * 60_000L),
    Minutes90("90", 90 * 60_000L),
    EndOfEpisode("end", null),
}

internal fun sleepTimerOptionFromControl(value: Double): SleepTimerOption? = when (value.toInt()) {
    0 -> SleepTimerOption.Off
    15 -> SleepTimerOption.Minutes15
    30 -> SleepTimerOption.Minutes30
    45 -> SleepTimerOption.Minutes45
    60 -> SleepTimerOption.Minutes60
    90 -> SleepTimerOption.Minutes90
    -1 -> SleepTimerOption.EndOfEpisode
    else -> null
}

internal enum class SleepTimerPhase {
    Idle,
    Armed,
    Fading,
    Stopped,
}

internal data class SleepTimerState(
    val option: SleepTimerOption = SleepTimerOption.Off,
    val phase: SleepTimerPhase = SleepTimerPhase.Idle,
    val deadlineEpochMs: Long? = null,
    val fadeStartedEpochMs: Long? = null,
    val fadeDurationMs: Long = SleepTimerFadeDurationMs,
    val stopAfterEpisode: Boolean = false,
)

internal data class SleepTimerStep(
    val state: SleepTimerState,
    /** 1 is the listener's own volume. Null leaves the volume alone. */
    val volumeFraction: Float?,
    val pause: Boolean,
    val saveProgress: Boolean,
    val remainingMs: Long?,
)

internal fun SleepTimerState.selectOption(option: SleepTimerOption, nowEpochMs: Long): SleepTimerState {
    if (option == SleepTimerOption.Off || option == this.option) {
        return copy(
            option = SleepTimerOption.Off,
            phase = if (phase == SleepTimerPhase.Stopped) SleepTimerPhase.Stopped else SleepTimerPhase.Idle,
            deadlineEpochMs = null,
            fadeStartedEpochMs = null,
        )
    }
    return copy(
        option = option,
        phase = SleepTimerPhase.Armed,
        deadlineEpochMs = option.durationMs?.let { nowEpochMs + it },
        fadeStartedEpochMs = null,
        fadeDurationMs = SleepTimerFadeDurationMs,
    )
}

internal fun SleepTimerState.toggleStopAfterEpisode(): SleepTimerState =
    copy(stopAfterEpisode = !stopAfterEpisode)

/** A fired timer and "stop after this episode" apply to one episode. */
internal fun SleepTimerState.onEpisodeChanged(): SleepTimerState {
    val fired = phase == SleepTimerPhase.Fading || phase == SleepTimerPhase.Stopped
    return copy(
        stopAfterEpisode = false,
        option = if (fired) SleepTimerOption.Off else option,
        phase = if (fired) SleepTimerPhase.Idle else phase,
        deadlineEpochMs = if (fired) null else deadlineEpochMs,
        fadeStartedEpochMs = null,
    )
}

internal fun SleepTimerState.blocksAutomaticNextEpisode(): Boolean =
    stopAfterEpisode ||
        option == SleepTimerOption.EndOfEpisode ||
        phase == SleepTimerPhase.Fading ||
        phase == SleepTimerPhase.Stopped

internal fun SleepTimerState.step(
    nowEpochMs: Long,
    positionMs: Long,
    durationMs: Long,
    isPlaying: Boolean,
    isEnded: Boolean,
): SleepTimerStep {
    if (phase == SleepTimerPhase.Fading) {
        return stepFade(nowEpochMs, positionMs, durationMs, isEnded)
    }
    if (phase != SleepTimerPhase.Armed) {
        return SleepTimerStep(this, null, false, false, null)
    }
    return when (option) {
        SleepTimerOption.Off -> SleepTimerStep(
            copy(phase = SleepTimerPhase.Idle),
            null,
            false,
            false,
            null,
        )
        SleepTimerOption.EndOfEpisode -> stepEndOfEpisode(
            nowEpochMs = nowEpochMs,
            positionMs = positionMs,
            durationMs = durationMs,
            isPlaying = isPlaying,
            isEnded = isEnded,
        )
        else -> stepDeadline(
            nowEpochMs = nowEpochMs,
            isPlaying = isPlaying,
        )
    }
}

internal fun sleepTimerFadeFraction(elapsedMs: Long, fadeDurationMs: Long): Float {
    if (fadeDurationMs <= 0L) return 0f
    val elapsed = elapsedMs.coerceIn(0L, fadeDurationMs)
    return (1f - elapsed.toFloat() / fadeDurationMs.toFloat()).coerceIn(0f, 1f)
}

internal fun formatSleepTimerClock(remainingMs: Long): String {
    val totalSeconds = (remainingMs.coerceAtLeast(0L) + 999L) / 1_000L
    val hours = totalSeconds / 3_600L
    val minutes = (totalSeconds % 3_600L) / 60L
    val seconds = totalSeconds % 60L
    val minuteText = minutes.toString().padStart(if (hours > 0L) 2 else 1, '0')
    val secondText = seconds.toString().padStart(2, '0')
    return if (hours > 0L) "$hours:$minuteText:$secondText" else "$minuteText:$secondText"
}

private fun SleepTimerState.stepEndOfEpisode(
    nowEpochMs: Long,
    positionMs: Long,
    durationMs: Long,
    isPlaying: Boolean,
    isEnded: Boolean,
): SleepTimerStep {
    if (isEnded) return stopNow()
    val remaining = if (durationMs > 0L) (durationMs - positionMs).coerceAtLeast(0L) else null
    if (remaining != null && remaining <= SleepTimerFadeDurationMs && isPlaying) {
        val fadeFor = remaining.coerceAtLeast(1L)
        return SleepTimerStep(
            copy(
                phase = SleepTimerPhase.Fading,
                fadeStartedEpochMs = nowEpochMs,
                fadeDurationMs = fadeFor,
            ),
            volumeFraction = 1f,
            pause = false,
            saveProgress = false,
            remainingMs = fadeFor,
        )
    }
    return SleepTimerStep(this, null, false, false, remaining)
}

private fun SleepTimerState.stepDeadline(
    nowEpochMs: Long,
    isPlaying: Boolean,
): SleepTimerStep {
    val deadline = deadlineEpochMs ?: return SleepTimerStep(this, null, false, false, null)
    val fadeStart = deadline - SleepTimerFadeDurationMs
    if (nowEpochMs >= deadline || (nowEpochMs >= fadeStart && !isPlaying)) {
        return stopNow()
    }
    if (nowEpochMs >= fadeStart && isPlaying) {
        val fadeFor = (deadline - nowEpochMs).coerceAtLeast(1L)
        return SleepTimerStep(
            copy(
                phase = SleepTimerPhase.Fading,
                fadeStartedEpochMs = nowEpochMs,
                fadeDurationMs = fadeFor,
            ),
            volumeFraction = 1f,
            pause = false,
            saveProgress = false,
            remainingMs = fadeFor,
        )
    }
    return SleepTimerStep(this, null, false, false, (deadline - nowEpochMs).coerceAtLeast(0L))
}

private fun SleepTimerState.stepFade(
    nowEpochMs: Long,
    positionMs: Long,
    durationMs: Long,
    isEnded: Boolean,
): SleepTimerStep {
    if (option == SleepTimerOption.EndOfEpisode) {
        return stepEndOfEpisodeFade(positionMs, durationMs, isEnded)
    }
    val started = fadeStartedEpochMs ?: nowEpochMs
    val duration = fadeDurationMs.coerceAtLeast(1L)
    val elapsed = (nowEpochMs - started).coerceAtLeast(0L)
    if (isEnded || elapsed >= duration) return stopNow()
    return SleepTimerStep(
        this,
        volumeFraction = sleepTimerFadeFraction(elapsed, duration),
        pause = false,
        saveProgress = false,
        remainingMs = duration - elapsed,
    )
}

/**
 * The end-of-episode fade follows the time left in the file. A seek backward, a stall,
 * or slow playback must not pause on the wall clock.
 */
private fun SleepTimerState.stepEndOfEpisodeFade(
    positionMs: Long,
    durationMs: Long,
    isEnded: Boolean,
): SleepTimerStep {
    if (isEnded) return stopNow()
    val remaining = if (durationMs > 0L) (durationMs - positionMs).coerceAtLeast(0L) else null
    if (remaining == null) {
        return SleepTimerStep(this, null, false, false, null)
    }
    if (remaining > SleepTimerFadeDurationMs) {
        return SleepTimerStep(
            copy(
                phase = SleepTimerPhase.Armed,
                fadeStartedEpochMs = null,
                fadeDurationMs = SleepTimerFadeDurationMs,
            ),
            volumeFraction = 1f,
            pause = false,
            saveProgress = false,
            remainingMs = remaining,
        )
    }
    if (remaining == 0L) return stopNow()
    val span = fadeDurationMs.coerceAtLeast(1L)
    val covered = (span - remaining).coerceIn(0L, span)
    return SleepTimerStep(
        this,
        volumeFraction = sleepTimerFadeFraction(covered, span),
        pause = false,
        saveProgress = false,
        remainingMs = remaining,
    )
}

private fun SleepTimerState.stopNow(): SleepTimerStep {
    val stopped = copy(
        option = SleepTimerOption.Off,
        phase = SleepTimerPhase.Stopped,
        deadlineEpochMs = null,
        fadeStartedEpochMs = null,
    )
    return SleepTimerStep(
        state = stopped,
        volumeFraction = 1f,
        pause = true,
        saveProgress = true,
        remainingMs = 0L,
    )
}
