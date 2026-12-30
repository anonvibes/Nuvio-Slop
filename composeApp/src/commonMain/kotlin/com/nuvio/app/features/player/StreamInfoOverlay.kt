package com.nuvio.app.features.player

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import coil3.compose.AsyncImage
import nuvio.composeapp.generated.resources.*
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.stringResource
import kotlin.math.roundToInt


private fun formatResolution(width: Int, height: Int): String {
    val maxDimension = maxOf(width, height)
    val label = when {
        maxDimension >= 3600 -> "4K"
        maxDimension >= 2400 -> "1440p"
        maxDimension >= 1800 -> "1080p"
        maxDimension >= 1200 -> "720p"
        maxDimension >= 800 -> "480p"
        else -> "${minOf(width, height)}p"
    }
    return "$width × $height ($label)"
}

private fun formatBitrate(bitsPerSecond: Int): String =
    when {
        bitsPerSecond >= 1_000_000 -> "${formatDecimal(bitsPerSecond / 1_000_000.0, 1)} Mbps"
        bitsPerSecond >= 1_000 -> "${(bitsPerSecond / 1_000.0).roundToInt()} kbps"
        else -> "$bitsPerSecond bps"
    }

private fun formatChannelLayout(channels: Int): String =
    when (channels) {
        1 -> "Mono"
        2 -> "Stereo"
        6 -> "5.1"
        8 -> "7.1"
        else -> "${channels}ch"
    }

private fun formatDecimal(value: Double, decimals: Int): String {
    var factor = 1.0
    repeat(decimals) { factor *= 10 }
    return ((value * factor).roundToInt() / factor).toString().removeSuffix(".0")
}

@Composable
internal fun rememberStreamInfoSections(
    addonName: String,
    addonLogo: String?,
    streamName: String,
    streamDescription: String?,
    playbackEngine: AndroidPlaybackEngine?,
    serverPlayback: String?,
    mediaInfo: PlayerMediaInfo,
    audioTrack: AudioTrack?,
    subtitleTrack: SubtitleTrack?,
    addonSubtitle: AddonSubtitle?,
    /** Desktop, while the panel is open: values polled about once a second (#27). */
    liveStats: PlayerLiveStats? = null,
    /** Live rows that have had a value since the panel opened; see [streamInfoLiveRows]. */
    liveKeys: Set<StreamInfoLiveKey> = emptySet(),
): List<PlayerControlInfoSection> {
    fun items(vararg pairs: Pair<String, String?>) =
        pairs.mapNotNull { (label, value) -> value?.let { PlayerControlInfoItem(label, it) } }

    val liveRows = liveStats?.let { streamInfoLiveRows(it, liveKeys) }.orEmpty()
    val liveItems = liveRows.groupBy({ it.key.section }) { row ->
        PlayerControlInfoItem(
            label = stringResource(row.key.labelRes()),
            value = row.word?.let { stringResource(it.labelRes()) } ?: row.value,
        )
    }

    val source = PlayerControlInfoSection(
        title = stringResource(Res.string.stream_info_section_source),
        logo = addonLogo?.takeIf { it.isNotBlank() },
        name = addonName,
        subtitle = streamName.takeIf { it.isNotBlank() && it != addonName },
        description = streamDescription?.takeIf { it.isNotBlank() }?.replace("\n", " · "),
        items = items(
            stringResource(Res.string.stream_info_player_engine) to playbackEngine?.label,
            stringResource(Res.string.stream_info_server) to serverPlayback,
        ),
    )
    val liveVideo = liveItems[StreamInfoLiveSection.Video].orEmpty()
    val video = if (mediaInfo.videoCodec != null || mediaInfo.videoWidth != null || mediaInfo.videoFrameRate != null || liveVideo.isNotEmpty()) {
        PlayerControlInfoSection(
            title = stringResource(Res.string.stream_info_section_video),
            items = items(
                stringResource(Res.string.stream_info_codec) to mediaInfo.videoCodec,
                stringResource(Res.string.stream_info_resolution) to
                    if (mediaInfo.videoWidth != null && mediaInfo.videoHeight != null) {
                        formatResolution(mediaInfo.videoWidth, mediaInfo.videoHeight)
                    } else null,
                stringResource(Res.string.stream_info_frame_rate) to (
                    liveStats?.containerFps?.let(::formatLiveFps)
                        ?: mediaInfo.videoFrameRate?.let { "${formatDecimal(it.toDouble(), 3)} fps" }
                    ),
                stringResource(Res.string.stream_info_bitrate) to (
                    liveStats?.videoBitrate?.let(::formatLiveBitrate) ?: mediaInfo.videoBitrate?.let(::formatBitrate)
                    ),
                stringResource(Res.string.stream_info_decoder) to videoDecoderLabel(liveStats?.hwdecCurrent),
            ) + liveVideo,
        )
    } else null
    val liveAudio = liveItems[StreamInfoLiveSection.Audio].orEmpty()
    val audio = if (mediaInfo.audioCodec != null || mediaInfo.audioChannels != null || audioTrack?.language != null || liveAudio.isNotEmpty()) {
        PlayerControlInfoSection(
            title = stringResource(Res.string.stream_info_section_audio),
            items = items(
                stringResource(Res.string.stream_info_codec) to mediaInfo.audioCodec,
                stringResource(Res.string.stream_info_channels) to mediaInfo.audioChannels?.let(::formatChannelLayout),
                stringResource(Res.string.stream_info_sample_rate) to
                    mediaInfo.audioSampleRate?.let { "${formatDecimal(it / 1000.0, 1)} kHz" },
                stringResource(Res.string.stream_info_language) to
                    audioTrack?.language?.takeIf { it.isNotBlank() }?.let { languageLabelForCode(it) },
            ) + liveAudio,
        )
    } else null
    val network = liveItems[StreamInfoLiveSection.Network]?.let {
        PlayerControlInfoSection(title = stringResource(Res.string.stream_info_section_network), items = it)
    }
    val file = liveItems[StreamInfoLiveSection.File]?.let {
        PlayerControlInfoSection(title = stringResource(Res.string.stream_info_section_file), items = it)
    }
    val subtitle = if (addonSubtitle != null || subtitleTrack != null) {
        PlayerControlInfoSection(
            title = stringResource(Res.string.stream_info_section_subtitle),
            items = items(
                stringResource(Res.string.stream_info_name) to (
                    addonSubtitle?.display ?: subtitleTrack?.let {
                        localizedTrackDisplayName(it.label, it.language, it.index)
                    }
                    ),
                stringResource(Res.string.stream_info_language) to
                    (addonSubtitle?.language ?: subtitleTrack?.language)
                        ?.takeIf { it.isNotBlank() }
                        ?.let { languageLabelForCode(it) },
                stringResource(Res.string.stream_info_source) to stringResource(
                    if (addonSubtitle != null) {
                        Res.string.stream_info_subtitle_source_addon
                    } else {
                        Res.string.stream_info_subtitle_source_embedded
                    },
                ),
            ),
        )
    } else null
    return listOfNotNull(source, video, audio, subtitle, network, file)
}

private fun StreamInfoLiveKey.labelRes(): StringResource = when (this) {
    StreamInfoLiveKey.OutputFrameRate -> Res.string.stream_info_output_frame_rate
    StreamInfoLiveKey.DisplayRefresh -> Res.string.stream_info_display_refresh
    StreamInfoLiveKey.Renderer -> Res.string.stream_info_renderer
    StreamInfoLiveKey.PixelFormat -> Res.string.stream_info_pixel_format
    StreamInfoLiveKey.Colour -> Res.string.stream_info_color
    StreamInfoLiveKey.ColourRange -> Res.string.stream_info_color_range
    StreamInfoLiveKey.OutputColour -> Res.string.stream_info_output_color
    StreamInfoLiveKey.MasteringLuminance -> Res.string.stream_info_mastering_luminance
    StreamInfoLiveKey.ContentLight -> Res.string.stream_info_content_light
    StreamInfoLiveKey.SignalPeak -> Res.string.stream_info_signal_peak
    StreamInfoLiveKey.DecoderDrops -> Res.string.stream_info_decoder_drops
    StreamInfoLiveKey.OutputDrops -> Res.string.stream_info_output_drops
    StreamInfoLiveKey.DelayedFrames -> Res.string.stream_info_delayed_frames
    StreamInfoLiveKey.AvSync -> Res.string.stream_info_av_sync
    StreamInfoLiveKey.AudioBitrate -> Res.string.stream_info_bitrate
    StreamInfoLiveKey.AudioOutput -> Res.string.stream_info_audio_output
    StreamInfoLiveKey.AudioOutputFormat -> Res.string.stream_info_audio_output_format
    StreamInfoLiveKey.BufferAhead -> Res.string.stream_info_buffer_ahead
    StreamInfoLiveKey.CacheSize -> Res.string.stream_info_cache_size
    StreamInfoLiveKey.DownloadSpeed -> Res.string.stream_info_download_speed
    StreamInfoLiveKey.Container -> Res.string.stream_info_container
    StreamInfoLiveKey.FileSize -> Res.string.stream_info_file_size
    StreamInfoLiveKey.Chapter -> Res.string.stream_info_chapter
}

private fun StreamInfoLiveWord.labelRes(): StringResource = when (this) {
    StreamInfoLiveWord.LevelsLimited -> Res.string.stream_info_color_range_limited
    StreamInfoLiveWord.LevelsFull -> Res.string.stream_info_color_range_full
}

/** mpv's hwdec-current names the hardware decoder in use, or "no" when the CPU decodes. */
@Composable
private fun videoDecoderLabel(hwdecCurrent: String?): String? = when {
    hwdecCurrent == null -> null
    hwdecCurrent.equals("no", ignoreCase = true) -> stringResource(Res.string.stream_info_decoder_software)
    else -> stringResource(Res.string.stream_info_decoder_hardware, hwdecCurrent)
}
