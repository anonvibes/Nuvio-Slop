package com.nuvio.app.features.settings

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.OpenInNew
import androidx.compose.material3.Button
import com.nuvio.app.core.ui.DialogButton
import com.nuvio.app.core.ui.DialogButtons
import com.nuvio.app.core.ui.DialogButtonStyle
import com.nuvio.app.core.ui.DialogSurface
import com.nuvio.app.core.ui.NuvioLoadingIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.nuvio.app.core.build.AppFeaturePolicy
import com.nuvio.app.core.ui.NuvioAsyncImage as AsyncImage
import com.nuvio.app.features.addons.httpRequestRaw
import com.nuvio.app.features.membership.MembershipOverviewRepository
import kotlinx.coroutines.launch
import kotlinx.serialization.Serializable
import kotlinx.serialization.decodeFromString
import kotlinx.serialization.json.Json
import kotlin.math.roundToInt
import nuvio.composeapp.generated.resources.*
import org.jetbrains.compose.resources.getString
import org.jetbrains.compose.resources.stringResource

private enum class CommunityTab {
    Contributors,
    Supporters,
}

private const val PatreonMembershipUrl = "https://www.patreon.com/settings/memberships"

private data class CommunityUiState(
    val selectedTab: CommunityTab = CommunityTab.Contributors,
    val isContributorsLoading: Boolean = false,
    val hasLoadedContributors: Boolean = false,
    val contributors: List<CommunityContributor> = emptyList(),
    val contributorsErrorMessage: String? = null,
    val donationProgress: DonationProgress? = null,
    val isSupportersLoading: Boolean = false,
    val hasLoadedSupporters: Boolean = false,
    val supporters: List<CommunitySupporter> = emptyList(),
    val supportersErrorMessage: String? = null,
)

@Serializable
private data class ContributionsResponseDto(
    val contributors: List<ContributionDto> = emptyList(),
)

@Serializable
private data class ContributionDto(
    val name: String? = null,
    val avatar: String? = null,
    val profile: String? = null,
    val total: Int? = null,
)

@Serializable
private data class DonationsResponseDto(
    val monthlyGoal: DonationMonthlyGoalDto? = null,
)

@Serializable
private data class DonationMonthlyGoalDto(
    val progressPercent: Double? = null,
    val monthLabel: String? = null,
)

@Serializable
private data class SupportersWallResponseDto(
    val top: SupportersWallGroupDto = SupportersWallGroupDto(),
)

@Serializable
private data class SupportersWallGroupDto(
    val members: List<SupporterMemberDto> = emptyList(),
)

@Serializable
private data class SupporterMemberDto(
    val displayName: String? = null,
    val avatarUrl: String? = null,
    val membershipLevel: String? = null,
    val supporterSince: String? = null,
)

internal data class CommunityContributor(
    val login: String,
    val avatarUrl: String?,
    val profileUrl: String?,
    val totalContributions: Int,
)

internal data class CommunitySupporter(
    val key: String,
    val name: String,
    val avatarUrl: String?,
    val membershipLevel: String,
    val supporterSince: String?,
)

internal data class DonationProgress(
    val progressPercent: Int,
)

internal data class SupportersResult(
    val supporters: List<CommunitySupporter>,
    val progress: DonationProgress?,
)

internal object SupportersContributorsRepository {
    private val json = Json { ignoreUnknownKeys = true; isLenient = true }

    suspend fun getContributors(): Result<List<CommunityContributor>> = runCatching {
        val contributionsUrl = CommunityConfig.CONTRIBUTIONS_URL.trim()
        check(contributionsUrl.isNotBlank()) {
            getString(Res.string.community_error_unable_load_contributors)
        }

        val response = httpRequestRaw(
            method = "GET",
            url = contributionsUrl,
            headers = emptyMap(),
            body = "",
        )
        if (response.status !in 200..299) {
            error(getString(Res.string.community_error_contributors_request_failed))
        }

        json.decodeFromString<ContributionsResponseDto>(response.body)
            .contributors
            .mapNotNull(::normalizeContributor)
            .sortedWith(
                compareByDescending<CommunityContributor> { it.totalContributions }
                    .thenBy { it.login.lowercase() },
            )
    }

    suspend fun getSupporters(): Result<SupportersResult> = runCatching {
        val wallUrl = CommunityConfig.SUPPORTERS_WALL_URL.trim()
        check(wallUrl.isNotBlank()) {
            getString(Res.string.community_supporters_not_configured)
        }

        val response = httpRequestRaw(
            method = "GET",
            url = wallUrl,
            headers = emptyMap(),
            body = "",
        )
        if (response.status !in 200..299) {
            error(getString(Res.string.community_error_supporters_request_failed))
        }

        val supporters = json.decodeFromString<SupportersWallResponseDto>(response.body)
            .top
            .members
            .mapNotNull { member ->
                val name = member.displayName?.trim().orEmpty()
                if (name.isBlank()) return@mapNotNull null

                CommunitySupporter(
                    key = "${name.lowercase()}-${member.supporterSince.orEmpty()}",
                    name = name,
                    avatarUrl = member.avatarUrl?.trim()?.takeIf { it.isNotBlank() },
                    membershipLevel = member.membershipLevel?.trim()?.takeIf { it.isNotBlank() }
                        ?: "SUPPORTER",
                    supporterSince = member.supporterSince?.trim()?.takeIf { it.isNotBlank() },
                )
            }
            .mapIndexed { index, supporter ->
                supporter.copy(key = "${supporter.key}#$index")
            }

        SupportersResult(
            supporters = supporters,
            progress = if (AppFeaturePolicy.donationProgressEnabled) getDonationProgress() else null,
        )
    }

    private suspend fun getDonationProgress(): DonationProgress? = runCatching {
        val baseUrl = CommunityConfig.DONATIONS_BASE_URL.trim().removeSuffix("/")
        if (baseUrl.isBlank()) return@runCatching null

        val response = httpRequestRaw(
            method = "GET",
            url = "$baseUrl/api/donations?view=recent",
            headers = emptyMap(),
            body = "",
        )
        if (response.status !in 200..299) return@runCatching null

        json.decodeFromString<DonationsResponseDto>(response.body)
            .monthlyGoal
            ?.progressPercent
            ?.toDonationProgressPercent()
            ?.let { percent -> DonationProgress(progressPercent = percent) }
    }.getOrNull()

    private fun normalizeContributor(dto: ContributionDto): CommunityContributor? {
        val login = dto.name?.trim().orEmpty()
        val contributions = dto.total ?: 0
        if (login.isBlank() || contributions <= 0) return null

        return CommunityContributor(
            login = login,
            avatarUrl = dto.avatar?.trim()?.takeIf { it.isNotBlank() },
            profileUrl = dto.profile?.trim()?.takeIf { it.isNotBlank() },
            totalContributions = contributions,
        )
    }

    private fun Double.toDonationProgressPercent(): Int? {
        if (isNaN()) return null
        return when {
            this >= 100.0 -> 100
            this <= 0.0 -> 0
            else -> roundToInt().coerceIn(0, 99)
        }
    }
}

