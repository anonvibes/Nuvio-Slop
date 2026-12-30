package com.nuvio.app.features.party

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import coil3.compose.AsyncImage
import com.nuvio.app.core.network.ServerConfigurationRepository
import com.nuvio.app.core.ui.nuvio
import com.nuvio.app.features.profiles.AvatarRepository
import com.nuvio.app.features.profiles.ProfileRepository
import com.nuvio.app.features.profiles.parseHexColor
import com.nuvio.app.features.profiles.profileAvatarImageUrl
import kotlinx.coroutines.delay
import nuvio.composeapp.generated.resources.Res
import nuvio.composeapp.generated.resources.party_control_everyone
import nuvio.composeapp.generated.resources.party_control_host_only
import nuvio.composeapp.generated.resources.party_ended
import nuvio.composeapp.generated.resources.party_episode_format
import nuvio.composeapp.generated.resources.party_error_ended
import nuvio.composeapp.generated.resources.party_error_full
import nuvio.composeapp.generated.resources.party_error_network
import nuvio.composeapp.generated.resources.party_error_not_found
import nuvio.composeapp.generated.resources.party_error_rate_limited
import nuvio.composeapp.generated.resources.party_error_removed
import nuvio.composeapp.generated.resources.party_media_changed
import nuvio.composeapp.generated.resources.party_member_joined
import nuvio.composeapp.generated.resources.party_member_left
import nuvio.composeapp.generated.resources.party_removed
import nuvio.composeapp.generated.resources.party_sign_in_required
import nuvio.composeapp.generated.resources.party_status_buffering
import nuvio.composeapp.generated.resources.party_status_choosing
import nuvio.composeapp.generated.resources.party_status_elsewhere
import nuvio.composeapp.generated.resources.party_status_loading
import nuvio.composeapp.generated.resources.party_status_offline
import nuvio.composeapp.generated.resources.party_status_ready
import nuvio.composeapp.generated.resources.party_unavailable
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.getString
import org.jetbrains.compose.resources.stringResource

internal enum class PartyPresenceState {
    Watching,
    Busy,
    Away,
    Offline,
}

internal data class ProfileAvatar(
    val name: String,
    val imageUrl: String?,
    val color: String?,
)


@Composable
internal fun rememberProfileAvatar(): ProfileAvatar {
    val profileState by ProfileRepository.state.collectAsStateWithLifecycle()
    val avatars by AvatarRepository.avatars.collectAsStateWithLifecycle()
    val profile = profileState.activeProfile
    val avatar = profile?.avatarId?.let { id -> avatars.firstOrNull { it.id == id } }
    return ProfileAvatar(
        name = profile?.name.orEmpty(),
        imageUrl = profile?.let { profileAvatarImageUrl(it, avatar) },
        color = profile?.avatarColorHex,
    )
}

private fun ActiveParty.presenceOf(member: PartyMember): PartyPresence? =
    presence[member.id] ?: PartyPresence(memberId = member.id).takeIf { member.id == memberId }

internal fun ActiveParty.presenceState(member: PartyMember): PartyPresenceState {
    val presence = presenceOf(member) ?: return PartyPresenceState.Offline
    if (presence.mediaKey != media.key) return PartyPresenceState.Away
    return when (presence.status) {
        PartyMemberStatus.Ready -> PartyPresenceState.Watching
        PartyMemberStatus.Loading, PartyMemberStatus.Buffering -> PartyPresenceState.Busy
        PartyMemberStatus.Browsing, PartyMemberStatus.Behind -> PartyPresenceState.Away
    }
}

internal fun ActiveParty.behindMs(member: PartyMember): Long? =
    presenceOf(member)
        ?.takeIf { it.status == PartyMemberStatus.Behind && it.mediaKey == media.key }
        ?.let { it.behindMs ?: 0L }

internal val PartyError.messageRes: StringResource
    get() = when (this) {
        PartyError.NotFound -> Res.string.party_error_not_found
        PartyError.Full -> Res.string.party_error_full
        PartyError.Removed -> Res.string.party_error_removed
        PartyError.Ended -> Res.string.party_error_ended
        PartyError.RateLimited -> Res.string.party_error_rate_limited
        PartyError.SignInRequired -> Res.string.party_sign_in_required
        PartyError.Unavailable -> Res.string.party_unavailable
        PartyError.Network -> Res.string.party_error_network
    }

internal fun ActiveParty.statusRes(member: PartyMember): StringResource {
    val presence = presenceOf(member) ?: return Res.string.party_status_offline
    if (presence.mediaKey != media.key) {
        return if (presence.status == PartyMemberStatus.Browsing) {
            Res.string.party_status_choosing
        } else {
            Res.string.party_status_elsewhere
        }
    }
    return when (presence.status) {
        PartyMemberStatus.Ready, PartyMemberStatus.Behind -> Res.string.party_status_ready
        PartyMemberStatus.Buffering -> Res.string.party_status_buffering
        PartyMemberStatus.Loading -> Res.string.party_status_loading
        PartyMemberStatus.Browsing -> Res.string.party_status_choosing
    }
}

@Composable
internal fun PartyMedia.episodeLabel(): String? {
    val season = season ?: return null
    val episode = episode ?: return null
    val label = stringResource(Res.string.party_episode_format, season, episode)
    return episodeTitle?.takeIf { it.isNotBlank() }?.let { "$label · $it" } ?: label
}

@Composable
internal fun PartyMedia.displayTitle(): String {
    val season = season
    val episode = episode
    if (season == null || episode == null) return title
    val label = stringResource(Res.string.party_episode_format, season, episode)
    return if (title.isBlank()) label else "$title · $label"
}

internal suspend fun PartyEvent.message(): String = when (this) {
    is PartyEvent.MemberJoined -> getString(Res.string.party_member_joined, name)
    is PartyEvent.MemberLeft -> getString(Res.string.party_member_left, name)
    PartyEvent.Removed -> getString(Res.string.party_removed)
    PartyEvent.Ended -> getString(Res.string.party_ended)
    is PartyEvent.MediaChanged -> getString(Res.string.party_media_changed, media.title)
    is PartyEvent.ControlChanged -> getString(
        if (hostOnly) Res.string.party_control_host_only else Res.string.party_control_everyone,
    )
}
