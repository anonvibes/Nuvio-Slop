package com.nuvio.app.features.player

import kotlin.math.abs
import kotlin.math.roundToInt
import kotlin.math.roundToLong
import kotlin.time.Duration
import kotlin.time.Duration.Companion.seconds
import kotlin.time.TimeMark
import kotlin.time.TimeSource

/**
 * Values that change during playback, read about once a second while the desktop Stream info
 * panel is open (#27). Every field is null when mpv does not report it.
 */
data class PlayerLiveStats(
    val containerFps: Double? = null,
    /** The frame rate leaving the filter chain. */
    val outputFps: Double? = null,
    val displayFps: Double? = null,
    /** Bits per second. */
    val videoBitrate: Long? = null,
    /** Bits per second. */
    val audioBitrate: Long? = null,
    /** "no" when the CPU decodes. */
    val hwdecCurrent: String? = null,
    val videoOutput: String? = null,
    val gpuApi: String? = null,
    /** "d3d11" and the like while hardware decoding. */
    val pixelFormat: String? = null,
    /** The real format behind a hardware surface, such as "p010". */
    val hwPixelFormat: String? = null,
    val sourceColour: MpvColourParams = MpvColourParams(),
    /** Colour after the renderer, which differs when HDR is tone-mapped. */
    val outputColour: MpvColourParams = MpvColourParams(),
    val decoderDrops: Long? = null,
    /** Frames the renderer dropped to keep sync. */
    val outputDrops: Long? = null,
    val delayedFrames: Long? = null,
    /** Positive when audio is ahead of video. */
    val avSyncSeconds: Double? = null,
    val audioOutput: String? = null,
    val audioOutSampleRate: Int? = null,
    val audioOutChannels: String? = null,
    val audioOutFormat: String? = null,
    val bufferAheadSeconds: Double? = null,
    val downloadBytesPerSecond: Long? = null,
    val cacheBytes: Long? = null,
    val viaNetwork: Boolean? = null,
    val fileFormat: String? = null,
    val fileSize: Long? = null,
    /** Zero-based; -1 before the first chapter. */
    val chapter: Int? = null,
    val chapterCount: Int? = null,
)

/**
 * Fills the frame rate, video bitrate and decoder from [previous] where mpv has none right now
 * (`video-bitrate` is briefly unavailable after a seek), so those panel rows do not drop out and come back.
 */
internal fun PlayerLiveStats.keepingLastKnown(previous: PlayerLiveStats?): PlayerLiveStats =
    if (previous == null) this else copy(
        containerFps = containerFps ?: previous.containerFps,
        videoBitrate = videoBitrate ?: previous.videoBitrate,
        hwdecCurrent = hwdecCurrent ?: previous.hwdecCurrent,
    )

data class MpvColourParams(
    val primaries: String? = null,
    val gamma: String? = null,
    val levels: String? = null,
    val sigPeak: Double? = null,
    val minLuma: Double? = null,
    val maxLuma: Double? = null,
    val maxCll: Double? = null,
    val maxFall: Double? = null,
) {
    val isHdr: Boolean get() = gamma == "pq" || gamma == "hlg"
}

/**
 * [property] returns mpv's string form of a property (numbers as mpv prints them, such as "23.976024"),
 * or null or blank when mpv does not have it.
 */
internal fun mpvLiveStats(property: (String) -> String?): PlayerLiveStats {
    fun text(name: String): String? = property(name)?.trim()?.takeIf { it.isNotEmpty() }
    fun double(name: String): Double? = text(name)?.toDoubleOrNull()?.takeIf { it.isFinite() }
    fun long(name: String): Long? = text(name)?.let { it.toLongOrNull() ?: it.toDoubleOrNull()?.takeIf(Double::isFinite)?.roundToLong() }
    fun colour(prefix: String) = MpvColourParams(
        primaries = text("$prefix/primaries")?.lowercase()?.takeUnless { it == "auto" },
        gamma = text("$prefix/gamma")?.lowercase()?.takeUnless { it == "auto" },
        levels = text("$prefix/colorlevels")?.lowercase()?.takeUnless { it == "auto" },
        sigPeak = double("$prefix/sig-peak")?.takeIf { it > 0.0 },
        minLuma = double("$prefix/min-luma")?.takeIf { it >= 0.0 },
        maxLuma = double("$prefix/max-luma")?.takeIf { it > 0.0 },
        maxCll = double("$prefix/max-cll")?.takeIf { it > 0.0 },
        maxFall = double("$prefix/max-fall")?.takeIf { it > 0.0 },
    )

    val cacheState = text("demuxer-cache-state")
    return PlayerLiveStats(
        containerFps = double("container-fps")?.takeIf { it > 0.0 },
        outputFps = double("estimated-vf-fps")?.takeIf { it > 0.0 },
        displayFps = double("display-fps")?.takeIf { it > 0.0 },
        videoBitrate = long("video-bitrate")?.takeIf { it > 0 },
        audioBitrate = long("audio-bitrate")?.takeIf { it > 0 },
        hwdecCurrent = text("hwdec-current"),
        videoOutput = text("current-vo"),
        gpuApi = text("current-gpu-context") ?: text("gpu-api")?.takeUnless { it.equals("auto", ignoreCase = true) },
        pixelFormat = text("video-params/pixelformat"),
        hwPixelFormat = text("video-params/hw-pixelformat"),
        sourceColour = colour("video-params"),
        outputColour = colour("video-out-params"),
        decoderDrops = long("decoder-frame-drop-count")?.takeIf { it >= 0 },
        outputDrops = long("frame-drop-count")?.takeIf { it >= 0 },
        delayedFrames = long("vo-delayed-frame-count")?.takeIf { it >= 0 },
        avSyncSeconds = double("avsync"),
        audioOutput = text("current-ao"),
        audioOutSampleRate = long("audio-out-params/samplerate")?.toInt()?.takeIf { it > 0 },
        audioOutChannels = text("audio-out-params/hr-channels")
            ?: long("audio-out-params/channel-count")?.takeIf { it > 0 }?.let { "${it}ch" },
        audioOutFormat = text("audio-out-params/format"),
        bufferAheadSeconds = double("demuxer-cache-duration")?.takeIf { it >= 0.0 },
        downloadBytesPerSecond = long("cache-speed")?.takeIf { it >= 0 },
        cacheBytes = (
            mpvNodeNumber(cacheState, "total-bytes")
                ?: mpvNodeNumber(cacheState, "fw-bytes")
                ?: long("demuxer-cache-state/fw-bytes")?.toDouble()
            )?.roundToLong()?.takeIf { it >= 0 },
        viaNetwork = when (text("demuxer-via-network")?.lowercase()) {
            "yes", "true" -> true
            "no", "false" -> false
            else -> null
        },
        fileFormat = text("file-format"),
        fileSize = long("file-size")?.takeIf { it > 0 },
        chapter = long("chapter")?.toInt(),
        chapterCount = long("chapters")?.toInt()?.takeIf { it > 0 },
    )
}

/**
 * A number from mpv's string form of a node property. mpv prints nodes as JSON
 * (`{"fw-bytes":123,...}`); the `key=value` form is accepted too, in case a build prints that.
 */
internal fun mpvNodeNumber(node: String?, key: String): Double? {
    if (node.isNullOrBlank()) return null
    val match = Regex("\"?${Regex.escape(key)}\"?\\s*[:=]\\s*(-?[0-9]+(?:\\.[0-9]+)?(?:[eE][-+]?[0-9]+)?)").find(node)
    return match?.groupValues?.get(1)?.toDoubleOrNull()?.takeIf { it.isFinite() }
}

internal enum class StreamInfoLiveSection { Video, Audio, Network, File }

/** Rows the live stats add to the Stream info panel, in display order within each section. */
internal enum class StreamInfoLiveKey(val section: StreamInfoLiveSection) {
    OutputFrameRate(StreamInfoLiveSection.Video),
    DisplayRefresh(StreamInfoLiveSection.Video),
    Renderer(StreamInfoLiveSection.Video),
    PixelFormat(StreamInfoLiveSection.Video),
    Colour(StreamInfoLiveSection.Video),
    ColourRange(StreamInfoLiveSection.Video),
    OutputColour(StreamInfoLiveSection.Video),
    MasteringLuminance(StreamInfoLiveSection.Video),
    ContentLight(StreamInfoLiveSection.Video),
    SignalPeak(StreamInfoLiveSection.Video),
    DecoderDrops(StreamInfoLiveSection.Video),
    OutputDrops(StreamInfoLiveSection.Video),
    DelayedFrames(StreamInfoLiveSection.Video),
    AvSync(StreamInfoLiveSection.Video),
    AudioBitrate(StreamInfoLiveSection.Audio),
    AudioOutput(StreamInfoLiveSection.Audio),
    AudioOutputFormat(StreamInfoLiveSection.Audio),
    BufferAhead(StreamInfoLiveSection.Network),
    CacheSize(StreamInfoLiveSection.Network),
    DownloadSpeed(StreamInfoLiveSection.Network),
    Container(StreamInfoLiveSection.File),
    FileSize(StreamInfoLiveSection.File),
    Chapter(StreamInfoLiveSection.File),
}

internal enum class StreamInfoLiveWord { LevelsLimited, LevelsFull }

/** [value] is display text; [word], when set, is translated by the UI and shown instead. */
internal data class StreamInfoLiveRow(
    val key: StreamInfoLiveKey,
    val value: String,
    val word: StreamInfoLiveWord? = null,
)

/** Shown for a row that had a value earlier but has none now, so the panel's rows stay put. */
internal const val StreamInfoLivePlaceholder = "—"

/**
 * The live rows for [stats]. A key in [sticky] whose value is missing now still gets a row, with
 * [StreamInfoLivePlaceholder], so rows don't come and go between ticks (the panel rebuilds, and
 * loses its scroll position, only when its rows change).
 */
internal fun streamInfoLiveRows(
    stats: PlayerLiveStats,
    sticky: Set<StreamInfoLiveKey> = emptySet(),
): List<StreamInfoLiveRow> = StreamInfoLiveKey.entries.mapNotNull { key ->
    streamInfoLiveRow(stats, key)
        ?: if (key in sticky) StreamInfoLiveRow(key, StreamInfoLivePlaceholder) else null
}

internal fun nextStreamInfoLiveKeys(
    stats: PlayerLiveStats,
    sticky: Set<StreamInfoLiveKey>,
): Set<StreamInfoLiveKey> = sticky + StreamInfoLiveKey.entries.filter { streamInfoLiveRow(stats, it) != null }

private fun streamInfoLiveRow(stats: PlayerLiveStats, key: StreamInfoLiveKey): StreamInfoLiveRow? {
    fun row(value: String?) = value?.let { StreamInfoLiveRow(key, it) }
    val source = stats.sourceColour
    return when (key) {
        StreamInfoLiveKey.OutputFrameRate -> row(stats.outputFps?.let(::formatLiveFps))
        StreamInfoLiveKey.DisplayRefresh -> row(stats.displayFps?.let { "${formatLiveDecimal(it, 2)} Hz" })
        StreamInfoLiveKey.Renderer -> row(
            stats.videoOutput?.let { vo -> stats.gpuApi?.let { "$vo ($it)" } ?: vo },
        )
        StreamInfoLiveKey.PixelFormat -> row(
            stats.pixelFormat?.let { format ->
                stats.hwPixelFormat?.takeIf { it != format }?.let { "$it ($format)" } ?: format
            } ?: stats.hwPixelFormat,
        )
        StreamInfoLiveKey.Colour -> row(colourSummary(source))
        StreamInfoLiveKey.ColourRange -> when (val levels = source.levels) {
            null -> null
            "limited", "tv" -> StreamInfoLiveRow(key, levels, StreamInfoLiveWord.LevelsLimited)
            "full", "pc" -> StreamInfoLiveRow(key, levels, StreamInfoLiveWord.LevelsFull)
            else -> StreamInfoLiveRow(key, levels)
        }
        StreamInfoLiveKey.OutputColour -> row(colourSummary(stats.outputColour))
        StreamInfoLiveKey.MasteringLuminance -> row(
            source.maxLuma?.takeIf { source.isHdr }?.let { max ->
                val maxText = "${formatLiveDecimal(max, 0)} cd/m²"
                source.minLuma?.takeIf { it > 0.0 }?.let { "${formatLiveDecimal(it, 4)}–$maxText" } ?: maxText
            },
        )
        StreamInfoLiveKey.ContentLight -> row(
            if (source.isHdr && (source.maxCll != null || source.maxFall != null)) {
                "${source.maxCll?.let { formatLiveDecimal(it, 0) } ?: StreamInfoLivePlaceholder} / " +
                    "${source.maxFall?.let { formatLiveDecimal(it, 0) } ?: StreamInfoLivePlaceholder} cd/m²"
            } else null,
        )
        // sig-peak is relative to SDR white; only worth showing when mpv has no mastering metadata.
        StreamInfoLiveKey.SignalPeak -> row(
            source.sigPeak
                ?.takeIf { source.isHdr && source.maxLuma == null && it > 1.0 }
                ?.let { "${formatLiveDecimal(it, 1)}×" },
        )
        StreamInfoLiveKey.DecoderDrops -> row(stats.decoderDrops?.toString())
        StreamInfoLiveKey.OutputDrops -> row(stats.outputDrops?.toString())
        StreamInfoLiveKey.DelayedFrames -> row(stats.delayedFrames?.toString())
        StreamInfoLiveKey.AvSync -> row(stats.avSyncSeconds?.let(::formatAvSync))
        StreamInfoLiveKey.AudioBitrate -> row(stats.audioBitrate?.let(::formatLiveBitrate))
        StreamInfoLiveKey.AudioOutput -> row(stats.audioOutput)
        StreamInfoLiveKey.AudioOutputFormat -> row(
            listOfNotNull(
                stats.audioOutSampleRate?.let { "${formatLiveDecimal(it / 1000.0, 1)} kHz" },
                stats.audioOutChannels,
                stats.audioOutFormat,
            ).takeIf { it.isNotEmpty() }?.joinToString(" · "),
        )
        StreamInfoLiveKey.BufferAhead -> row(stats.bufferAheadSeconds?.let { "${formatLiveDecimal(it, 1)} s" })
        StreamInfoLiveKey.CacheSize -> row(stats.cacheBytes?.let(::formatLiveBytes))
        // A local file reports a cache speed of 0; only a network stream downloads.
        StreamInfoLiveKey.DownloadSpeed -> row(
            stats.downloadBytesPerSecond
                ?.takeIf { stats.viaNetwork != false }
                ?.let { "${formatLiveBytes(it)}/s" },
        )
        StreamInfoLiveKey.Container -> row(stats.fileFormat)
        StreamInfoLiveKey.FileSize -> row(stats.fileSize?.let(::formatLiveBytes))
        StreamInfoLiveKey.Chapter -> row(
            stats.chapterCount?.let { count ->
                stats.chapter?.takeIf { it in 0 until count }?.let { "${it + 1} / $count" }
            },
        )
    }
}

private fun colourSummary(colour: MpvColourParams): String? =
    listOfNotNull(colour.primaries?.let(::mpvColourName), colour.gamma?.let(::mpvColourName))
        .takeIf { it.isNotEmpty() }
        ?.joinToString(" · ")

internal fun mpvColourName(token: String): String = when (token) {
    "bt.2020" -> "BT.2020"
    "bt.709" -> "BT.709"
    "bt.470m" -> "BT.470M"
    "bt.601-525" -> "BT.601 (525)"
    "bt.601-625" -> "BT.601 (625)"
    "dci-p3" -> "DCI-P3"
    "display-p3" -> "Display P3"
    "apple" -> "Apple RGB"
    "adobe" -> "Adobe RGB"
    "prophoto" -> "ProPhoto"
    "cie1931" -> "CIE 1931"
    "aces-ap0" -> "ACES AP0"
    "aces-ap1" -> "ACES AP1"
    "v-gamut" -> "V-Gamut"
    "s-gamut" -> "S-Gamut"
    "ebu3213" -> "EBU 3213"
    "film-c" -> "Film C"
    "pq" -> "PQ"
    "hlg" -> "HLG"
    "bt.1886" -> "BT.1886"
    "srgb" -> "sRGB"
    "linear" -> "Linear"
    "st428" -> "ST 428"
    "v-log" -> "V-Log"
    "s-log1" -> "S-Log1"
    "s-log2" -> "S-Log2"
    else -> when {
        token.startsWith("gamma") -> "γ ${token.removePrefix("gamma")}"
        else -> token
    }
}

internal fun formatLiveFps(fps: Double): String = "${formatLiveDecimal(fps, 3)} fps"

internal fun formatLiveBitrate(bitsPerSecond: Long): String = when {
    bitsPerSecond >= 1_000_000 -> "${formatLiveDecimal(bitsPerSecond / 1_000_000.0, 1)} Mbps"
    bitsPerSecond >= 1_000 -> "${(bitsPerSecond / 1_000.0).roundToInt()} kbps"
    else -> "$bitsPerSecond bps"
}

/** Binary units, written the way players and download tools usually write them (MB, GB). */
internal fun formatLiveBytes(bytes: Long): String {
    val kib = 1024.0
    return when {
        bytes >= kib * kib * kib -> "${formatLiveDecimal(bytes / (kib * kib * kib), 2)} GB"
        bytes >= kib * kib -> "${formatLiveDecimal(bytes / (kib * kib), 1)} MB"
        bytes >= kib -> "${(bytes / kib).roundToInt()} KB"
        else -> "$bytes B"
    }
}

internal fun formatAvSync(seconds: Double): String {
    val ms = seconds * 1000.0
    val text = formatLiveDecimal(abs(ms), 1)
    return when {
        text == "0" -> "0 ms"
        ms > 0 -> "+$text ms"
        else -> "−$text ms"
    }
}

/** [value] rounded to [decimals] places, without a trailing ".0". */
internal fun formatLiveDecimal(value: Double, decimals: Int): String {
    var factor = 1.0
    repeat(decimals) { factor *= 10 }
    val rounded = (value * factor).roundToLong()
    val whole = abs(rounded) / factor.toLong()
    val fraction = (abs(rounded) % factor.toLong()).toString().padStart(decimals, '0').trimEnd('0')
    val sign = if (rounded < 0) "-" else ""
    return if (fraction.isEmpty()) "$sign$whole" else "$sign$whole.$fraction"
}

/**
 * Held while the controls page keeps renewing it; runs out on its own after [timeout] when the page stops.
 * See StreamInfoLivePolling.kt.
 */
internal class StreamInfoLiveLease(
    private val timeSource: TimeSource = TimeSource.Monotonic,
    private val timeout: Duration = 3.seconds,
) {
    private var renewedAt: TimeMark? = null

    fun renew() {
        renewedAt = timeSource.markNow()
    }

    fun end() {
        renewedAt = null
    }

    val isHeld: Boolean
        get() = renewedAt?.let { it.elapsedNow() < timeout } ?: false
}

internal val StreamInfoLivePollInterval: Duration = 1.seconds
