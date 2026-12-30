package com.nuvio.app.features.settings

import com.nuvio.app.features.addons.httpRequestRaw
import kotlinx.serialization.Serializable
import kotlinx.serialization.decodeFromString
import kotlinx.serialization.json.Json
import nuvio.composeapp.generated.resources.*
import org.jetbrains.compose.resources.getString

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
            progress = null,
        )
    }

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
}
