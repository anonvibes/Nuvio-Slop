package com.nuvio.app.features.watching.sync

import com.nuvio.app.features.addons.RawHttpResponse
import com.nuvio.app.features.addons.httpRequestRaw
import com.nuvio.app.features.simkl.epochMsToUtcIso
import com.nuvio.app.features.tmdb.TmdbService
import com.nuvio.app.features.tracking.TrackingProviderId
import com.nuvio.app.features.tracking.TrackingWatchedProvider
import com.nuvio.app.features.tracking.extractTrackingYear
import com.nuvio.app.features.trakt.TraktAuthRepository
import com.nuvio.app.features.trakt.TraktEpisodeMappingService
import com.nuvio.app.features.trakt.TraktPlatformClock
import com.nuvio.app.features.trakt.TraktWatchedHttpException
import com.nuvio.app.features.trakt.TraktWatchedPageClient
import com.nuvio.app.features.trakt.TraktWatchedShowSnapshotRepository
import com.nuvio.app.features.trakt.TraktWatchedSnapshotIds
import com.nuvio.app.features.trakt.TraktWatchedSnapshotMedia
import com.nuvio.app.features.trakt.fetchTraktWatchedPages
import com.nuvio.app.features.trakt.platformTraktWatchedHttpEngine
import com.nuvio.app.features.trakt.traktWatchedRetryDelayMs
import com.nuvio.app.features.watched.WatchedItem
import com.nuvio.app.features.watched.normalizeWatchedMarkedAtEpochMs
import kotlinx.atomicfu.locks.SynchronizedObject
import kotlinx.atomicfu.locks.synchronized
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

private const val BASE_URL = "https://api.trakt.tv"
private const val WATCHED_PAGE_LIMIT = 250

object TraktWatchedSyncAdapter : TrackingWatchedProvider {
    override val providerId: TrackingProviderId = TrackingProviderId.TRAKT
    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = false
        explicitNulls = false
    }
    private val pageClient = TraktWatchedPageClient(platformTraktWatchedHttpEngine)
    private val extraWatchedKeysLock = SynchronizedObject()
    private val extraWatchedKeysByProfile = mutableMapOf<Int, Set<String>>()

    override suspend fun pull(
        profileId: Int,
        pageSize: Int,
    ): List<WatchedItem> {
        val headers = TraktAuthRepository.authorizedHeaders() ?: run {
            // Failing keeps the watched history; an empty answer would replace it.
            check(!TraktAuthRepository.isAuthenticated.value) { "Trakt token could not be renewed" }
            setExtraWatchedKeys(profileId, emptySet())
            return emptyList()
        }

        val (movieItems, showItems) = coroutineScope {
            val movies = async { fetchWatchedMoviePages(headers) }
            val shows = async { TraktWatchedShowSnapshotRepository.get(headers) }
            movies.await() to shows.await()
        }

        val candidates = mutableListOf<TraktWatchedProjectionCandidate>()

        movieItems.forEach { item ->
            val movie = item.movie ?: return@forEach
            val contentIds = movie.ids.watchedContentIds()
            val id = contentIds.firstOrNull() ?: return@forEach
            candidates += TraktWatchedProjectionCandidate(
                item = WatchedItem(
                    id = id,
                    type = "movie",
                    name = movie.title ?: id,
                    season = null,
                    episode = null,
                    markedAtEpochMs = rankedTimestamp(item.lastWatchedAt),
                ),
                contentIds = contentIds,
            )
        }

        val showItemsWithIds = showItems.map { item -> item to item.show?.ids.watchedContentIds() }
        val ambiguousShowIds = ambiguousTraktWatchedShowIds(
            showItemsWithIds.map { (_, contentIds) -> contentIds },
        )
        showItemsWithIds.forEach { (item, contentIds) ->
            val show = item.show ?: return@forEach
            val safeContentIds = contentIds.filterNot(ambiguousShowIds::contains)
            val showId = safeContentIds.firstOrNull() ?: return@forEach
            val showName = show.title ?: showId

            item.seasons.orEmpty().forEach seasonLoop@{ season ->
                val seasonNumber = season.number ?: return@seasonLoop
                season.episodes.orEmpty().forEach episodeLoop@{ episode ->
                    val episodeNumber = episode.number ?: return@episodeLoop
                    if ((episode.plays ?: 1) <= 0) return@episodeLoop
                    candidates += TraktWatchedProjectionCandidate(
                        item = WatchedItem(
                            id = showId,
                            type = "series",
                            name = showName,
                            season = seasonNumber,
                            episode = episodeNumber,
                            markedAtEpochMs = rankedTimestamp(episode.lastWatchedAt ?: item.lastWatchedAt),
                        ),
                        contentIds = safeContentIds,
                    )
                }
            }
        }

        val projection = buildTraktWatchedProjection(candidates)
        setExtraWatchedKeys(profileId, projection.extraWatchedKeys)
        return projection.items
    }

    override suspend fun pullExtraWatchedKeys(profileId: Int): Set<String> =
        synchronized(extraWatchedKeysLock) { extraWatchedKeysByProfile[profileId].orEmpty() }

    override fun observeExtraWatchedKeys(profileId: Int) = emptyFlow<Set<String>>()

    private suspend fun fetchWatchedMoviePages(headers: Map<String, String>): List<TraktWatchedMovieDto> =
        fetchTraktWatchedPages(
            pageClient = pageClient,
            headers = headers,
            url = { page -> "$BASE_URL/sync/watched/movies?page=$page&limit=$WATCHED_PAGE_LIMIT" },
            label = "movies",
            decode = { body -> json.decodeFromString<List<TraktWatchedMovieDto>>(body) },
        )

    override suspend fun push(
        profileId: Int,
        items: Collection<WatchedItem>,
    ) {
        if (items.isEmpty()) return
        val headers = TraktAuthRepository.authorizedHeaders() ?: return

        val movies = mutableListOf<TraktHistoryMovieRequestDto>()
        val shows = mutableListOf<TraktHistoryShowRequestDto>()

        for (item in items) {
            if (!item.shouldSyncToTraktHistory()) continue

            val ids = resolveHistoryIds(item) ?: continue
            val normalizedType = item.type.trim().lowercase()

            if (normalizedType == "movie" || normalizedType == "film") {
                movies += TraktHistoryMovieRequestDto(
                    title = item.name.takeIf { it.isNotBlank() },
                    year = extractTrackingYear(item.releaseInfo),
                    ids = ids,
                    watchedAt = item.watchedAtIso(),
                )
            } else if (item.season != null && item.episode != null) {
                // Episode-level mark → attach to show with specific season/episode
                shows.addWatchedEpisode(item, ids, season = item.season, number = item.episode)
            }
        }

        if (movies.isEmpty() && shows.isEmpty()) return

        val body = json.encodeToString(
            TraktHistoryAddRequestDto(
                movies = movies.takeIf { it.isNotEmpty() },
                shows = shows.takeIf { it.isNotEmpty() },
            ),
        )

        try {
            val response = postHistory("$BASE_URL/sync/history", body, headers)

            val responseBody = response.body.takeIf { it.isNotBlank() }?.let { payload ->
                runCatching { json.decodeFromString<TraktHistoryAddResponseDto>(payload) }.getOrNull()
            }
            val shouldRetryRemap = shows.isNotEmpty() && (
                hasHistoryAddNotFound(responseBody) ||
                    !hasSuccessfulHistoryAdd(responseBody)
            )
            if (shouldRetryRemap) {
                val episodeItems = items.filter {
                    it.season != null && it.episode != null &&
                        it.type.trim().lowercase() !in listOf("movie", "film")
                }
                if (episodeItems.isNotEmpty()) {
                    retryWithRemappedEpisodes(headers, episodeItems)
                }
            }
        } finally {
            if (shows.isNotEmpty()) {
                TraktWatchedShowSnapshotRepository.clear()
            }
        }
    }

    private suspend fun postHistory(url: String, body: String, headers: Map<String, String>): RawHttpResponse =
        postTraktHistory(
            send = {
                httpRequestRaw(
                    method = "POST",
                    url = url,
                    body = body,
                    headers = jsonHeaders(headers),
                )
            },
        )

    private suspend fun retryWithRemappedEpisodes(
        headers: Map<String, String>,
        items: Collection<WatchedItem>,
    ) {
        val remappedShows = mutableListOf<TraktHistoryShowRequestDto>()

        for (item in items) {
            val season = item.season ?: continue
            val episode = item.episode ?: continue
            val mapped = TraktEpisodeMappingService.resolveEpisodeMapping(
                contentId = item.id,
                contentType = item.type,
                videoId = null,
                season = season,
                episode = episode,
            ) ?: continue
            if (mapped.season == season && mapped.episode == episode) continue

            val ids = resolveHistoryIds(item) ?: continue
            remappedShows.addWatchedEpisode(item, ids, season = mapped.season, number = mapped.episode)
        }

        if (remappedShows.isEmpty()) return

        val retryBody = json.encodeToString(
            TraktHistoryAddRequestDto(
                movies = null,
                shows = remappedShows,
            ),
        )

        postHistory("$BASE_URL/sync/history", retryBody, headers)
    }

    override suspend fun delete(
        profileId: Int,
        items: Collection<WatchedItem>,
    ) {
        if (items.isEmpty()) return
        val headers = TraktAuthRepository.authorizedHeaders() ?: return

        val movies = mutableListOf<TraktHistoryMovieRequestDto>()
        val shows = mutableListOf<TraktHistoryShowRequestDto>()

        for (item in items) {
            if (!item.shouldSyncToTraktHistory()) continue

            val ids = resolveHistoryIds(item) ?: continue
            val normalizedType = item.type.trim().lowercase()

            if (normalizedType == "movie" || normalizedType == "film") {
                movies += TraktHistoryMovieRequestDto(
                    title = item.name.takeIf { it.isNotBlank() },
                    year = extractTrackingYear(item.releaseInfo),
                    ids = ids,
                )
            } else if (item.season != null && item.episode != null) {
                shows += showRequest(item, ids, item.season, TraktHistoryEpisodeRequestDto(number = item.episode))
            }
        }

        if (movies.isEmpty() && shows.isEmpty()) return

        val body = json.encodeToString(
            TraktHistoryRemoveRequestDto(
                movies = movies.takeIf { it.isNotEmpty() },
                shows = shows.takeIf { it.isNotEmpty() },
            ),
        )

        try {
            val response = postHistory("$BASE_URL/sync/history/remove", body, headers)

            val episodeItems = items.filter {
                it.season != null && it.episode != null &&
                    it.type.trim().lowercase() !in listOf("movie", "film")
            }
            val responseBody = response.body.takeIf { it.isNotBlank() }?.let { payload ->
                runCatching { json.decodeFromString<TraktHistoryRemoveResponseDto>(payload) }.getOrNull()
            }
            val shouldRetryRemap = episodeItems.isNotEmpty() && (
                hasHistoryRemoveNotFound(responseBody) ||
                    (responseBody?.deleted?.episodes ?: 0) == 0
            )
            if (shouldRetryRemap) {
                retryDeleteWithRemappedEpisodes(headers, episodeItems)
            }
        } finally {
            if (shows.isNotEmpty()) {
                TraktWatchedShowSnapshotRepository.clear()
            }
        }
    }

    private suspend fun retryDeleteWithRemappedEpisodes(
        headers: Map<String, String>,
        items: Collection<WatchedItem>,
    ) {
        val remappedShowDtos = mutableListOf<TraktHistoryShowRequestDto>()

        for (item in items) {
            val season = item.season ?: continue
            val episode = item.episode ?: continue
            val mapped = TraktEpisodeMappingService.resolveEpisodeMapping(
                contentId = item.id,
                contentType = item.type,
                videoId = null,
                season = season,
                episode = episode,
            ) ?: continue
            if (mapped.season == season && mapped.episode == episode) continue

            val ids = resolveHistoryIds(item) ?: continue
            remappedShowDtos += showRequest(item, ids, mapped.season, TraktHistoryEpisodeRequestDto(number = mapped.episode))
        }

        if (remappedShowDtos.isEmpty()) return

        val retryBody = json.encodeToString(
            TraktHistoryRemoveRequestDto(
                movies = null,
                shows = remappedShowDtos,
            ),
        )

        postHistory("$BASE_URL/sync/history/remove", retryBody, headers)
    }

    private fun WatchedItem.watchedAtIso(): String? =
        if (markedAtEpochMs > 0) epochMsToIso(markedAtEpochMs) else null

    private fun showRequest(
        item: WatchedItem,
        ids: TraktWatchedSnapshotIds,
        season: Int,
        episode: TraktHistoryEpisodeRequestDto,
    ) = TraktHistoryShowRequestDto(
        title = item.name.takeIf { it.isNotBlank() },
        year = extractTrackingYear(item.releaseInfo),
        ids = ids,
        seasons = mutableListOf(
            TraktHistorySeasonRequestDto(number = season, episodes = mutableListOf(episode)),
        ),
    )

    /** Adds one watched episode, grouped under its show and season. */
    private fun MutableList<TraktHistoryShowRequestDto>.addWatchedEpisode(
        item: WatchedItem,
        ids: TraktWatchedSnapshotIds,
        season: Int,
        number: Int,
    ) {
        val episode = TraktHistoryEpisodeRequestDto(number = number, watchedAt = item.watchedAtIso())
        val show = firstOrNull { it.ids == ids }
        if (show == null) {
            add(showRequest(item, ids, season, episode))
            return
        }
        val seasonDto = show.seasons?.firstOrNull { it.number == season }
        if (seasonDto != null) {
            (seasonDto.episodes as? MutableList)?.add(episode)
        } else {
            (show.seasons as? MutableList)?.add(
                TraktHistorySeasonRequestDto(number = season, episodes = mutableListOf(episode)),
            )
        }
    }

    private fun TraktWatchedSnapshotIds?.watchedContentIds(): List<String> = traktWatchedContentIds(
        imdb = this?.imdb,
        tmdb = this?.tmdb,
        tvdb = this?.tvdb,
        trakt = this?.trakt,
        slug = this?.slug,
    )

    private fun setExtraWatchedKeys(profileId: Int, keys: Set<String>) {
        synchronized(extraWatchedKeysLock) {
            extraWatchedKeysByProfile[profileId] = keys
        }
    }

    private fun parseIds(rawId: String): TraktWatchedSnapshotIds? {
        val trimmed = rawId.trim()
        if (trimmed.isBlank()) return null

        if (trimmed.startsWith("tt")) {
            return TraktWatchedSnapshotIds(imdb = trimmed.substringBefore(':'))
        }
        if (trimmed.startsWith("tmdb:", ignoreCase = true)) {
            val value = trimmed.substringAfter(':').toIntOrNull() ?: return null
            return TraktWatchedSnapshotIds(tmdb = value)
        }
        if (trimmed.startsWith("tvdb:", ignoreCase = true)) {
            val value = trimmed.substringAfter(':').toIntOrNull() ?: return null
            return TraktWatchedSnapshotIds(tvdb = value)
        }
        if (trimmed.startsWith("trakt:", ignoreCase = true)) {
            val value = trimmed.substringAfter(':').toIntOrNull() ?: return null
            return TraktWatchedSnapshotIds(trakt = value)
        }
        val numeric = trimmed.substringBefore(':').toIntOrNull()
        if (numeric != null) {
            return TraktWatchedSnapshotIds(trakt = numeric)
        }
        if (':' !in trimmed) {
            return TraktWatchedSnapshotIds(slug = trimmed)
        }

        return null
    }

    private suspend fun resolveHistoryIds(item: WatchedItem): TraktWatchedSnapshotIds? {
        val ids = parseIds(item.id) ?: return null
        return enrichWithImdb(ids = ids, contentType = item.type)
    }

    private suspend fun enrichWithImdb(
        ids: TraktWatchedSnapshotIds,
        contentType: String,
    ): TraktWatchedSnapshotIds {
        if (ids.tmdb == null || !ids.imdb.isNullOrBlank()) return ids
        val imdb = runCatching {
            TmdbService.tmdbToImdb(tmdbId = ids.tmdb, mediaType = contentType)
        }.getOrNull() ?: return ids
        return ids.copy(imdb = imdb)
    }

    private fun jsonHeaders(headers: Map<String, String>): Map<String, String> =
        mapOf(
            "Accept" to "application/json",
            "Content-Type" to "application/json",
        ) + headers

    private fun hasSuccessfulHistoryAdd(body: TraktHistoryAddResponseDto?): Boolean {
        val added = body?.added ?: return false
        val addedCount = (added.movies ?: 0) +
            (added.episodes ?: 0) +
            (added.shows ?: 0) +
            (added.seasons ?: 0)
        return addedCount > 0
    }

    private fun hasHistoryAddNotFound(body: TraktHistoryAddResponseDto?): Boolean {
        val notFound = body?.notFound ?: return false
        return !notFound.movies.isNullOrEmpty() ||
            !notFound.shows.isNullOrEmpty() ||
            !notFound.seasons.isNullOrEmpty() ||
            !notFound.episodes.isNullOrEmpty()
    }

    private fun hasHistoryRemoveNotFound(body: TraktHistoryRemoveResponseDto?): Boolean {
        val notFound = body?.notFound ?: return false
        return !notFound.movies.isNullOrEmpty() ||
            !notFound.shows.isNullOrEmpty() ||
            !notFound.seasons.isNullOrEmpty() ||
            !notFound.episodes.isNullOrEmpty()
    }

    private fun rankedTimestamp(isoDate: String?): Long {
        return isoDate
            ?.takeIf { it.isNotBlank() }
            ?.let(TraktPlatformClock::parseIsoDateTimeToEpochMs)
            ?: 0L
    }

    private fun epochMsToIso(epochMs: Long): String =
        normalizeWatchedMarkedAtEpochMs(epochMs).epochMsToUtcIso()
            ?.removeSuffix("Z")?.plus(".000Z")
            ?: "unknown"
}

/**
 * Sends a history change and fails on any error reply, so the caller logs it. Only a rate limit is
 * retried: Trakt did not take the request then, while after a server error it may have.
 */
internal suspend fun postTraktHistory(
    send: suspend () -> RawHttpResponse,
    sleep: suspend (Long) -> Unit = { delayMs -> delay(delayMs) },
): RawHttpResponse {
    var response = send()
    if (response.status == 429) {
        val retryAfter = response.headers.entries
            .firstOrNull { (name, _) -> name.equals("retry-after", ignoreCase = true) }
            ?.value
        sleep(traktWatchedRetryDelayMs(attempt = 0, retryAfterSeconds = retryAfter))
        response = send()
    }
    if (response.status !in 200..299) throw TraktWatchedHttpException(response.status)
    return response
}

internal fun WatchedItem.shouldSyncToTraktHistory(): Boolean {
    val normalizedType = type.trim().lowercase()
    return normalizedType == "movie" ||
        normalizedType == "film" ||
        (season != null && episode != null)
}

@Serializable
private data class TraktWatchedMovieDto(
    @SerialName("last_watched_at") val lastWatchedAt: String? = null,
    @SerialName("movie") val movie: TraktWatchedSnapshotMedia? = null,
)

@Serializable
private data class TraktHistoryAddRequestDto(
    @SerialName("movies") val movies: List<TraktHistoryMovieRequestDto>? = null,
    @SerialName("shows") val shows: List<TraktHistoryShowRequestDto>? = null,
)

@Serializable
private data class TraktHistoryAddResponseDto(
    @SerialName("added") val added: TraktHistoryMutationCountDto? = null,
    @SerialName("not_found") val notFound: TraktHistoryNotFoundDto? = null,
)

@Serializable
private data class TraktHistoryRemoveResponseDto(
    @SerialName("deleted") val deleted: TraktHistoryMutationCountDto? = null,
    @SerialName("not_found") val notFound: TraktHistoryNotFoundDto? = null,
)

@Serializable
private data class TraktHistoryMutationCountDto(
    @SerialName("movies") val movies: Int? = null,
    @SerialName("episodes") val episodes: Int? = null,
    @SerialName("shows") val shows: Int? = null,
    @SerialName("seasons") val seasons: Int? = null,
)

@Serializable
private data class TraktHistoryNotFoundDto(
    @SerialName("movies") val movies: List<TraktWatchedSnapshotMedia>? = null,
    @SerialName("shows") val shows: List<TraktWatchedSnapshotMedia>? = null,
    @SerialName("seasons") val seasons: List<TraktHistorySeasonRequestDto>? = null,
    @SerialName("episodes") val episodes: List<TraktSyncEpisodeDto>? = null,
)

@Serializable
private data class TraktHistoryMovieRequestDto(
    @SerialName("title") val title: String? = null,
    @SerialName("year") val year: Int? = null,
    @SerialName("ids") val ids: TraktWatchedSnapshotIds,
    @SerialName("watched_at") val watchedAt: String? = null,
)

@Serializable
private data class TraktHistoryShowRequestDto(
    @SerialName("title") val title: String? = null,
    @SerialName("year") val year: Int? = null,
    @SerialName("ids") val ids: TraktWatchedSnapshotIds,
    @SerialName("seasons") val seasons: List<TraktHistorySeasonRequestDto>? = null,
)

@Serializable
private data class TraktHistorySeasonRequestDto(
    @SerialName("number") val number: Int,
    @SerialName("episodes") val episodes: List<TraktHistoryEpisodeRequestDto>? = null,
)

@Serializable
private data class TraktHistoryEpisodeRequestDto(
    @SerialName("number") val number: Int,
    @SerialName("watched_at") val watchedAt: String? = null,
)

@Serializable
private data class TraktSyncEpisodeDto(
    @SerialName("season") val season: Int? = null,
    @SerialName("number") val number: Int? = null,
    @SerialName("ids") val ids: TraktWatchedSnapshotIds? = null,
)

@Serializable
private data class TraktHistoryRemoveRequestDto(
    @SerialName("movies") val movies: List<TraktHistoryMovieRequestDto>? = null,
    @SerialName("shows") val shows: List<TraktHistoryShowRequestDto>? = null,
)
