package com.nuvio.app.features.player.skip

import com.nuvio.app.features.player.PlayerSettingsRepository
import com.nuvio.app.features.player.PlayerSettingsUiState
import com.nuvio.app.features.tmdb.TmdbService
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope

object SkipIntroRepository {

    private val cache = SkipIntervalCache()
    private val animeSkipShowIdCache = HashMap<String, String>()
    private const val NO_ID = "__none__"

    private val introDbConfigured: Boolean
        get() = IntroDbConfig.URL.isNotBlank()

    suspend fun getMovieSkipIntervals(
        contentId: String?,
        videoId: String?,
        requireSkipIntroEnabled: Boolean = true,
    ): List<SkipInterval> {
        if (!introDbConfigured ||
            (requireSkipIntroEnabled && !PlayerSettingsRepository.uiState.value.skipIntroEnabled)
        ) return emptyList()
        val imdbId = resolveMovieSkipImdbId(
            contentId, videoId,
            resolveTmdb = { TmdbService.tmdbToImdb(it, "movie") },
            resolveAnime = { source, id -> SimklIdResolver.resolveIds(source, id)?.imdb },
        ) ?: return emptyList()
        val cacheKey = "movie:$imdbId"
        return cache.getOrLookUp(cacheKey) { onFailure ->
            SkipIntroApi.getIntroDbMovieSegments(imdbId)?.movieSkipIntervals()
                ?: emptyList<SkipInterval>().also { onFailure() }
        }
    }

    suspend fun getSkipIntervals(
        imdbId: String?,
        season: Int,
        episode: Int,
        requireSkipIntroEnabled: Boolean = true,
    ): List<SkipInterval> {
        if (imdbId == null) return emptyList()
        val settings = PlayerSettingsRepository.uiState.value
        if (requireSkipIntroEnabled && !settings.skipIntroEnabled) return emptyList()

        val animeSkipClientId = enabledAnimeSkipClientId(settings)
        val cacheKey = skipCacheKey("$imdbId:$season:$episode", animeSkipClientId)
        return cache.getOrLookUp(cacheKey) { onFailure ->
            lookUpImdbEpisode(imdbId, season, episode, animeSkipClientId, onFailure)
        }
    }

    private suspend fun lookUpImdbEpisode(
        imdbId: String,
        season: Int,
        episode: Int,
        animeSkipClientId: String,
        onFailure: () -> Unit,
    ): List<SkipInterval> = coroutineScope {
        val introDbDeferred = async {
            if (introDbConfigured) fetchFromIntroDb(imdbId, season, episode, onFailure) else emptyList()
        }
        // Resolve IMDB -> season-specific MAL/AniList via Simkl full_anime_seasons
        val simklIds = SimklIdResolver.resolveIdsForImdbEpisode(imdbId, season, episode, onFailure)
        val malId = simklIds?.mal
        val anilistId = simklIds?.anilist

        // Remap the TVDB episode number to the anime-entry-local episode number.
        val animeEpisode = if (simklIds != null) {
            val mapping = SimklIdResolver.getEpisodeMapping(simklIds.simklId, simklIds.type, onFailure)
            mapping.firstOrNull { it.tvdbSeason == season && it.tvdbEpisode == episode }
                ?.animeEpisode
                ?: episode
        } else episode

        val aniSkipDeferred = async {
            if (malId != null) fetchFromAniSkip(malId, animeEpisode, onFailure) else emptyList()
        }
        val animeSkipDeferred = async {
            if (anilistId != null) fetchFromAnimeSkip(anilistId, animeEpisode, animeSkipClientId, onFailure) else emptyList()
        }

        mergeByPriority(
            introDbDeferred.await(),
            aniSkipDeferred.await(),
            animeSkipDeferred.await(),
        )
    }

    suspend fun getSkipIntervalsForMal(
        malId: String,
        episode: Int,
        requireSkipIntroEnabled: Boolean = true,
        imdbId: String? = null,
        imdbSeason: Int? = null,
        imdbEpisode: Int? = null,
    ): List<SkipInterval> =
        getSkipIntervalsForAnime("mal", malId, episode, requireSkipIntroEnabled, imdbId, imdbSeason, imdbEpisode)

    suspend fun getSkipIntervalsForKitsu(
        kitsuId: String,
        episode: Int,
        requireSkipIntroEnabled: Boolean = true,
        imdbId: String? = null,
        imdbSeason: Int? = null,
        imdbEpisode: Int? = null,
    ): List<SkipInterval> =
        getSkipIntervalsForAnime("kitsu", kitsuId, episode, requireSkipIntroEnabled, imdbId, imdbSeason, imdbEpisode)

    private suspend fun getSkipIntervalsForAnime(
        source: String,
        id: String,
        episode: Int,
        requireSkipIntroEnabled: Boolean,
        imdbId: String?,
        imdbSeason: Int?,
        imdbEpisode: Int?,
    ): List<SkipInterval> {
        val settings = PlayerSettingsRepository.uiState.value
        if (requireSkipIntroEnabled && !settings.skipIntroEnabled) return emptyList()

        val animeSkipClientId = enabledAnimeSkipClientId(settings)
        val cacheKey = skipCacheKey("$source:$id:$episode", animeSkipClientId)
        return cache.getOrLookUp(cacheKey) { onFailure ->
            lookUpAnimeEpisode(source, id, episode, imdbId, imdbSeason, imdbEpisode, animeSkipClientId, onFailure)
        }
    }

    private suspend fun lookUpAnimeEpisode(
        source: String,
        id: String,
        episode: Int,
        imdbId: String?,
        imdbSeason: Int?,
        imdbEpisode: Int?,
        animeSkipClientId: String,
        onFailure: () -> Unit,
    ): List<SkipInterval> = coroutineScope {
        // A MAL id can ask AniSkip at once; a Kitsu id has to wait for Simkl to name the MAL id.
        val earlyAniSkip = if (source == "mal") async { fetchFromAniSkip(id, episode, onFailure) } else null

        val simklIds = SimklIdResolver.resolveIds(source, id, onFailure = onFailure)
        val resolvedImdbId = imdbId ?: simklIds?.imdb

        val aniSkipDeferred = earlyAniSkip ?: async {
            simklIds?.mal?.let { fetchFromAniSkip(it, episode, onFailure) } ?: emptyList()
        }

        val tvdbDeferred = async {
            if (introDbConfigured && resolvedImdbId != null && imdbSeason == null && simklIds != null) {
                SimklIdResolver.resolveEpisodeTvdb(source, id, episode, onFailure)
            } else null
        }

        // Anime-Skip only needs the AniList id, so it must not depend on the IntroDB episode mapping.
        val anilistId = simklIds?.anilist
        val animeSkipDeferred = async {
            if (anilistId != null) fetchFromAnimeSkip(anilistId, episode, animeSkipClientId, onFailure) else emptyList()
        }

        var introDb = emptyList<SkipInterval>()
        if (resolvedImdbId != null && introDbConfigured) {
            val tvdb = tvdbDeferred.await()
            val introDbSeason = imdbSeason ?: tvdb?.first
            if (introDbSeason != null) {
                val introDbEpisode = imdbEpisode ?: tvdb?.second ?: episode
                introDb = fetchFromIntroDb(resolvedImdbId, introDbSeason, introDbEpisode, onFailure)
            }
        }

        mergeByPriority(introDb, aniSkipDeferred.await(), animeSkipDeferred.await())
    }

    private fun mergeByPriority(vararg providerResults: List<SkipInterval>): List<SkipInterval> {
        val chosen = LinkedHashMap<String, SkipInterval>()
        for (result in providerResults) {
            for (interval in result) {
                val category = segmentCategory(interval.type) ?: continue
                if (category !in chosen) chosen[category] = interval
            }
        }
        return chosen.values.toList()
    }

    private suspend fun fetchFromIntroDb(
        imdbId: String,
        season: Int,
        episode: Int,
        onFailure: () -> Unit,
    ): List<SkipInterval> {
        val data = SkipIntroApi.getIntroDbSegments(imdbId, season, episode)
            ?: return emptyList<SkipInterval>().also { onFailure() }
        return listOfNotNull(
            data.intro.movieIntervalOrNull("intro"),
            data.recap.movieIntervalOrNull("recap"),
            data.outro.movieIntervalOrNull("outro"),
        )
    }

    private suspend fun fetchFromAniSkip(malId: String, episode: Int, onFailure: () -> Unit): List<SkipInterval> {
        val data = SkipIntroApi.getAniSkipTimes(malId, episode)
            ?: return emptyList<SkipInterval>().also { onFailure() }
        return data.takeIf { it.found }?.results.orEmpty().map { result ->
            SkipInterval(
                startTime = result.interval.startTime,
                endTime = result.interval.endTime,
                type = result.skipType,
                provider = "aniskip",
            )
        }
    }

    /** The Anime-Skip client id to ask with, or blank when Anime-Skip is off. */
    private fun enabledAnimeSkipClientId(settings: PlayerSettingsUiState): String =
        if (settings.animeSkipEnabled) settings.animeSkipClientId.trim() else ""

    private suspend fun fetchFromAnimeSkip(
        anilistId: String,
        episode: Int,
        clientId: String,
        onFailure: () -> Unit,
    ): List<SkipInterval> {
        if (clientId.isBlank()) return emptyList()

        val showIds = resolveAnimeSkipShowIds(anilistId, clientId, onFailure)
        for (showId in showIds) {
            val query = "{ findEpisodesByShowId(showId: \"$showId\") { number baseDuration timestamps { at type { name } } } }"
            val episodes = SkipIntroApi.queryAnimeSkip(clientId, query)?.data?.findEpisodesByShowId
            if (episodes == null) {
                onFailure()
                continue
            }

            val result = episodes
                .filter { ep -> ep.number?.toIntOrNull() == episode }
                .bestAnimeSkipIntervals()
            if (result.isNotEmpty()) return result
        }
        return emptyList()
    }

    private suspend fun resolveAnimeSkipShowIds(
        anilistId: String,
        clientId: String,
        onFailure: () -> Unit,
    ): List<String> {
        animeSkipShowIdCache[anilistId]?.let { cached ->
            return if (cached == NO_ID) emptyList() else listOf(cached)
        }
        val query = "{ findShowsByExternalId(service: ANILIST, serviceId: \"$anilistId\") { id } }"
        // Null when the request failed: that says nothing about the show, so it is not remembered.
        val shows = SkipIntroApi.queryAnimeSkip(clientId, query)?.data?.findShowsByExternalId
        if (shows == null) onFailure()
        val showIds = shows?.map { it.id }.orEmpty()

        if (showIds.size == 1) animeSkipShowIdCache[anilistId] = showIds[0]
        else if (shows?.isEmpty() == true) animeSkipShowIdCache[anilistId] = NO_ID
        return showIds
    }

    suspend fun submitIntro(
        imdbId: String,
        season: Int,
        episode: Int,
        startSec: Double,
        endSec: Double,
        segmentType: String,
    ): Boolean {
        val settings = PlayerSettingsRepository.uiState.value
        val apiKey = settings.introDbApiKey.trim()
        if (!settings.introSubmitEnabled || apiKey.isBlank()) return false

        val request = SubmitIntroRequest(
            imdbId = imdbId,
            season = season,
            episode = episode,
            startSec = startSec,
            endSec = endSec,
            startMs = (startSec * 1000).toLong(),
            endMs = (endSec * 1000).toLong(),
            segmentType = segmentType,
        )

        return SkipIntroApi.submitIntro(apiKey, request)
    }

    suspend fun verifyIntroDbApiKey(apiKey: String): Boolean {
        return SkipIntroApi.verifyIntroDbApiKey(apiKey)
    }
}

/** Providers that can be switched on and off are part of the key, so a change asks again. */
internal fun skipCacheKey(episodeKey: String, animeSkipClientId: String): String =
    "$episodeKey|$animeSkipClientId"

/** Remembers a lookup's skip times only when it found some and every provider answered. */
internal class SkipIntervalCache {
    private val entries = HashMap<String, List<SkipInterval>>()

    suspend fun getOrLookUp(
        key: String,
        lookUp: suspend (onFailure: () -> Unit) -> List<SkipInterval>,
    ): List<SkipInterval> {
        entries[key]?.let { return it }
        var failed = false
        val result = lookUp { failed = true }
        if (!failed && result.isNotEmpty()) entries[key] = result
        return result
    }
}

internal suspend fun resolveMovieSkipImdbId(
    contentId: String?,
    videoId: String?,
    resolveTmdb: suspend (Int) -> String?,
    resolveAnime: suspend (String, String) -> String?,
): String? {
    val ids = listOfNotNull(contentId, videoId).map(String::trim).distinct()
    val imdbPattern = Regex("tt[0-9]+")
    ids.map { it.substringBefore(':') }.firstOrNull { imdbPattern.matches(it) }?.let { return it }
    return ids.firstNotNullOfOrNull { id ->
        val parts = id.split(':')
        val value = parts.getOrNull(1)?.takeIf { it.isNotEmpty() && it.all(Char::isDigit) }
            ?: return@firstNotNullOfOrNull null
        when (parts.first().lowercase()) {
            "tmdb" -> value.toIntOrNull()?.takeIf { it > 0 }?.let { resolveTmdb(it) }
            "mal", "kitsu" -> resolveAnime(parts.first().lowercase(), value)
            else -> null
        }?.trim()?.takeIf { imdbPattern.matches(it) }
    }
}

/**
 * A show can hold several community entries for the same episode number, some of them incomplete.
 * Pick the entry covering the most segment categories (opening / ending / recap), then the one
 * with the most segments; on a tie the earlier entry wins.
 */
internal fun List<AnimeSkipEpisode>.bestAnimeSkipIntervals(): List<SkipInterval> =
    map { it.timestamps.orEmpty().toAnimeSkipIntervals(it.baseDuration) }
        .filter { it.isNotEmpty() }
        .maxWithOrNull(
            compareBy<List<SkipInterval>>(
                { intervals -> intervals.mapNotNull { segmentCategory(it.type) }.toSet().size },
                { it.size }
            )
        )
        .orEmpty()

/**
 * Anime-Skip timestamps only mark where a segment starts; each one ends where the next begins.
 * The last timestamp has no known end. Only an ending may run to the end of the episode, and only
 * when it starts in the second half of it (if the duration is known); an open-ended intro or recap
 * is dropped, since stretching it would skip the whole episode.
 */
internal fun List<AnimeSkipTimestamp>.toAnimeSkipIntervals(baseDuration: Double? = null): List<SkipInterval> {
    val sorted = sortedBy { it.at }
    return sorted.mapIndexedNotNull { i, ts ->
        val type = when (ts.type.name.lowercase()) {
            "intro", "new intro" -> "op"
            "credits", "new credits" -> "ed"
            "mixed intro" -> "mixed-op"
            "mixed credits" -> "mixed-ed"
            "recap" -> "recap"
            else -> return@mapIndexedNotNull null
        }
        val next = sorted.getOrNull(i + 1)
        val endTime = when {
            next != null -> next.at.takeIf { it > ts.at } ?: return@mapIndexedNotNull null
            segmentCategory(type) == "ending" && (baseDuration == null || ts.at >= baseDuration / 2) ->
                Double.MAX_VALUE
            else -> return@mapIndexedNotNull null
        }
        SkipInterval(startTime = ts.at, endTime = endTime, type = type, provider = "animeskip")
    }
}

internal fun segmentCategory(type: String): String? = when (type.lowercase()) {
    "intro", "op", "mixed-op" -> "opening"
    "outro", "ed", "mixed-ed", "credits", "ending" -> "ending"
    "recap" -> "recap"
    else -> null
}
