package com.nuvio.app.features.trakt

import co.touchlab.kermit.Logger
import com.nuvio.app.features.addons.RawHttpResponse
import com.nuvio.app.features.addons.httpGetTextWithHeaders
import com.nuvio.app.features.addons.httpRequestRaw
import com.nuvio.app.features.details.MetaDetails
import com.nuvio.app.features.details.MetaDetailsRepository
import com.nuvio.app.features.watchprogress.ContinueWatchingPreferencesRepository
import com.nuvio.app.features.watchprogress.WatchProgressEntry
import com.nuvio.app.features.watchprogress.WatchProgressSourceTraktHistory
import com.nuvio.app.features.watchprogress.WatchProgressSourceTraktPlayback
import com.nuvio.app.features.watchprogress.WatchProgressSourceTraktShowProgress
import com.nuvio.app.features.watchprogress.buildPlaybackVideoId
import com.nuvio.app.features.watchprogress.shouldReplaceProgressSnapshotEntry
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import nuvio.composeapp.generated.resources.*
import org.jetbrains.compose.resources.getString
import kotlinx.serialization.decodeFromString
import kotlinx.serialization.json.Json
import kotlin.math.abs
import kotlin.time.Instant

private const val BASE_URL = "https://api.trakt.tv"
private const val TRAKT_COMPLETION_PERCENT_THRESHOLD = 90f
private const val HISTORY_PAGE_LIMIT = 1000
private const val HISTORY_MAX_PAGES = 5
private const val HISTORY_MAX_PAGES_ALL = 20
private const val MAX_RECENT_EPISODE_HISTORY_ENTRIES = 300
private const val METADATA_FETCH_TIMEOUT_MS = 3_500L
private const val METADATA_FETCH_CONCURRENCY = 5
private const val METADATA_HYDRATION_LIMIT = 110
private const val REFRESH_BASE_INTERVAL_MS = 60L * 1000L
private const val OPTIMISTIC_PROGRESS_TTL_MS = 3L * 60L * 1000L
private const val MILLIS_PER_DAY = 24L * 60L * 60L * 1000L
private const val AMBIGUOUS_ID_MARKER = "__ambiguous__"

data class TraktProgressUiState(
    val entries: List<WatchProgressEntry> = emptyList(),
    val isLoading: Boolean = false,
    val errorMessage: String? = null,
    val hasLoadedRemoteProgress: Boolean = false,
)

private data class TraktMetadataHydrationResult(
    val entries: List<WatchProgressEntry>,
    val meta: MetaDetails?,
)

object TraktProgressRepository {
    private data class OptimisticProgressEntry(
        val progress: WatchProgressEntry,
        val expiresAtMs: Long,
    )

    private val log = Logger.withTag("TraktProgress")
    private val json = Json { ignoreUnknownKeys = true }
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)


    private val _uiState = MutableStateFlow(TraktProgressUiState())
    val uiState: StateFlow<TraktProgressUiState> = _uiState.asStateFlow()

    private val hiddenProgressShowIds = MutableStateFlow<Set<String>>(emptySet())
    private val optimisticProgress = MutableStateFlow<Map<String, OptimisticProgressEntry>>(emptyMap())

    private var refreshRequestId: Long = 0L
    private val refreshJobMutex = Mutex()
    private var inFlightRefresh: Deferred<Unit>? = null
    private var metadataHydrationJob: Job? = null
    private var remoteEntriesSnapshot: List<WatchProgressEntry> = emptyList()
    private var lastKnownActivityFingerprint: String? = null
    private var showIdSiblingsMap: Map<String, Set<String>> = emptyMap()
    /** IMDb ids that more than one watched show on Trakt carries. */
    private var sharedImdbIds: Set<String> = emptySet()

    fun getShowIdSiblings(): Map<String, Set<String>> = showIdSiblingsMap

    init {
        scope.launch {
            while (true) {
                delay(REFRESH_BASE_INTERVAL_MS)
                TraktAuthRepository.ensureLoaded()
                TraktSettingsRepository.ensureLoaded()
                if (!shouldUseTraktProgress(
                        isAuthenticated = TraktAuthRepository.isAuthenticated.value,
                        source = TraktSettingsRepository.uiState.value.watchProgressSource,
                    )
                ) {
                    continue
                }

                runCatching {
                    refreshIfActivityChanged()
                }.onFailure { error ->
                    if (error is CancellationException) throw error
                    log.w { "Periodic Trakt activity refresh failed: ${error.message}" }
                }
            }
        }
    }

    /** Loads nothing, but callers must keep calling it: touching the object starts the poll loop above. */
    fun ensureLoaded() = Unit

    fun isShowHiddenFromProgress(contentId: String): Boolean {
        val ids = hiddenProgressShowIds.value
        if (ids.isEmpty()) return false
        val parsed = parseTraktContentIds(contentId)
        val keys = buildList {
            add(contentId)
            parsed.imdb?.takeIf { it.isNotBlank() }?.let { add(it) }
            parsed.tmdb?.let { add("tmdb:$it") }
            parsed.trakt?.let { add("trakt:$it") }
            showIdSiblingsMap[contentId]?.forEach { add(it) }
        }
        return keys.any { ids.contains(it) }
    }

    fun onProfileChanged() = clearLocalState()

    fun clearLocalState() {
        invalidateInFlightRefreshes()
        remoteEntriesSnapshot = emptyList()
        optimisticProgress.value = emptyMap()
        hiddenProgressShowIds.value = emptySet()
        resetActivitySnapshot()
        resetShowProgressCaches()
        _uiState.value = TraktProgressUiState()
    }

    suspend fun refreshNow() {
        val refresh = refreshJobMutex.withLock {
            inFlightRefresh?.takeIf { it.isActive } ?: scope.async {
                refreshNowInternal()
            }.also { inFlightRefresh = it }
        }

        try {
            refresh.awaitUnlessSuperseded()
        } finally {
            refreshJobMutex.withLock {
                if (inFlightRefresh == refresh && refresh.isCompleted) {
                    inFlightRefresh = null
                }
            }
        }
    }

    suspend fun invalidateAndRefresh() {
        invalidateInFlightRefreshes()
        resetActivitySnapshot()
        refreshNow()
    }

    private suspend fun refreshIfActivityChanged() {
        val headers = TraktAuthRepository.authorizedHeaders() ?: return
        if (hasActivityChanged(headers) || !_uiState.value.hasLoadedRemoteProgress) {
            refreshNow()
        }
    }

    private suspend fun hasActivityChanged(headers: Map<String, String>): Boolean {
        val activities = runCatching {
            val endpoint = "$BASE_URL/sync/last_activities"
            val payload = httpGetTextWithHeaders(
                url = endpoint,
                headers = headers,
            )
            json.decodeFromString<TraktLastActivitiesResponse>(
                payload,
            )
        }.onFailure { error ->
            if (error is CancellationException) throw error
        }.getOrNull() ?: return !_uiState.value.hasLoadedRemoteProgress

        val fingerprint = listOfNotNull(
            activities.movies?.pausedAt,
            activities.movies?.watchedAt,
            activities.episodes?.pausedAt,
            activities.episodes?.watchedAt,
        ).joinToString("|")
        val changed = fingerprint != lastKnownActivityFingerprint
        lastKnownActivityFingerprint = fingerprint
        return changed
    }

    private fun resetActivitySnapshot() {
        lastKnownActivityFingerprint = null
    }

    private fun resetShowProgressCaches() {
        showIdSiblingsMap = emptyMap()
        sharedImdbIds = emptySet()
    }

    private suspend fun refreshNowInternal() {
        val requestId = nextRefreshRequestId()
        val headers = TraktAuthRepository.authorizedHeaders()
        if (headers == null) {
            if (!isLatestRefreshRequest(requestId)) return
            // Still signed in means the token could not be renewed this time: keep what is shown.
            if (TraktAuthRepository.isAuthenticated.value) {
                lastKnownActivityFingerprint = null
                _uiState.value = _uiState.value.copy(
                    isLoading = false,
                    errorMessage = getString(Res.string.trakt_progress_load_failed),
                )
                return
            }
            remoteEntriesSnapshot = emptyList()
            optimisticProgress.value = emptyMap()
            _uiState.value = TraktProgressUiState()
            return
        }

        publishProgressState(isLoading = true, errorMessage = null)

        val playbackItems = runCatching {
            fetchPlaybackItems(headers)
        }.onFailure { error ->
            if (error is CancellationException) throw error
            log.w { "Failed to refresh Trakt progress: ${error.message}" }
        }.getOrNull()

        if (playbackItems == null) {
            if (!isLatestRefreshRequest(requestId)) return
            // The activity fingerprint already counts this change, so without clearing it the next
            // poll would see nothing new and the last snapshot would stay until the next activity.
            lastKnownActivityFingerprint = null
            _uiState.value = _uiState.value.copy(
                isLoading = false,
                errorMessage = getString(Res.string.trakt_progress_load_failed),
            )
            return
        }
        if (!isLatestRefreshRequest(requestId)) return

        val playbackEntries = mapPlaybackItems(playbackItems)

        // Merge new playback entries into the existing state rather than replacing it wholesale.
        // This prevents the CW list from briefly losing "next up" seeds (like One Piece) for the
        // ~2.8s gap between fetchPlaybackItems completing and the full sync finishing.
        val existingEntries = remoteEntriesSnapshot
        remoteEntriesSnapshot = if (existingEntries.isEmpty()) {
            playbackEntries
        } else {
            mergeNewestByVideoId(existingEntries + playbackEntries)
        }
        publishProgressState(
            entries = remoteEntriesSnapshot,
            isLoading = true,
            errorMessage = null,
            hasLoadedRemoteProgress = false,
        )

        val completedEntries = runCatching {
            coroutineScope {
                val watchedShowSeeds = async { fetchWatchedShowSeedEntries(headers) }
                // The watched shows say which IMDb ids are shared, which decides the history's ids.
                val history = async {
                    watchedShowSeeds.join()
                    fetchHistoryEntries(headers)
                }
                val hiddenShows = async { fetchHiddenShowIds(headers) }
                
                val list = history.await() + watchedShowSeeds.await()
                hiddenShows.await()?.let { hiddenProgressShowIds.value = it }
                list
            }
        }.onFailure { error ->
            if (error is CancellationException) throw error
            log.w { "Failed to fetch Trakt history snapshot: ${error.message}" }
        }.getOrNull()

        if (completedEntries == null) {
            if (!isLatestRefreshRequest(requestId)) return
            publishProgressState(
                isLoading = false,
                errorMessage = null,
                hasLoadedRemoteProgress = false,
            )
            return
        }

        if (!isLatestRefreshRequest(requestId)) return

        // Mapped again: the watched shows may have changed which id a paused episode goes under.
        remoteEntriesSnapshot = mergeNewestByVideoId(mapPlaybackItems(playbackItems) + completedEntries)
        reconcileOptimisticProgress(remoteEntriesSnapshot)

        publishProgressState(
            entries = remoteEntriesSnapshot,
            isLoading = false,
            errorMessage = null,
            hasLoadedRemoteProgress = true,
        )

        val visibleEntries = _uiState.value.entries
        if (visibleEntries.isNotEmpty()) {
            launchHydration(requestId = requestId, entries = visibleEntries)
        }
    }

    private fun launchHydration(
        requestId: Long,
        entries: List<WatchProgressEntry>,
    ) {
        metadataHydrationJob?.cancel()
        metadataHydrationJob = scope.launch {
            runCatching {
                hydrateEntriesFromAddonMeta(
                    requestId = requestId,
                    entries = entries,
                )
            }.onFailure { error ->
                if (error is CancellationException) throw error
                log.w { "Failed to hydrate Trakt metadata: ${error.message}" }
            }
        }
    }

    private fun publishProgressState(
        entries: List<WatchProgressEntry> = remoteEntriesSnapshot,
        isLoading: Boolean = _uiState.value.isLoading,
        errorMessage: String? = _uiState.value.errorMessage,
        hasLoadedRemoteProgress: Boolean = _uiState.value.hasLoadedRemoteProgress,
    ) {
        val publishedEntries = mergeWithActiveOptimistic(entries)
        _uiState.value = TraktProgressUiState(
            entries = publishedEntries,
            isLoading = isLoading,
            errorMessage = errorMessage,
            hasLoadedRemoteProgress = hasLoadedRemoteProgress,
        )
    }

    private fun mergeWithActiveOptimistic(entries: List<WatchProgressEntry>): List<WatchProgressEntry> {
        val optimisticEntries = activeOptimisticEntries()
        if (optimisticEntries.isEmpty()) {
            return entries.sortedByDescending { it.lastUpdatedEpochMs }
        }
        return mergeNewestByVideoId(entries + optimisticEntries)
    }

    private fun activeOptimisticEntries(
        now: Long = TraktPlatformClock.nowEpochMs(),
    ): List<WatchProgressEntry> {
        val current = optimisticProgress.value
        if (current.isEmpty()) return emptyList()
        val active = current.filterValues { entry -> entry.expiresAtMs > now }
        if (active.size != current.size) {
            optimisticProgress.value = active
        }
        return active.values.map { it.progress }
    }

    private fun putOptimisticProgress(entry: WatchProgressEntry) {
        val now = TraktPlatformClock.nowEpochMs()
        optimisticProgress.update { current ->
            val active = current
                .filterValues { optimistic -> optimistic.expiresAtMs > now }
                .toMutableMap()
            val existing = active[entry.videoId]?.progress
            if (existing == null || shouldReplaceProgressSnapshotEntry(existing = existing, candidate = entry)) {
                active[entry.videoId] = OptimisticProgressEntry(
                    progress = entry,
                    expiresAtMs = now + OPTIMISTIC_PROGRESS_TTL_MS,
                )
            }
            active
        }
    }

    private fun removeOptimisticProgress(
        shouldRemove: (WatchProgressEntry) -> Boolean,
    ) {
        optimisticProgress.update { current ->
            current.filterValues { optimistic -> !shouldRemove(optimistic.progress) }
        }
    }

    private fun reconcileOptimisticProgress(remoteEntries: List<WatchProgressEntry>) {
        if (remoteEntries.isEmpty() || optimisticProgress.value.isEmpty()) return
        val remoteByVideoId = remoteEntries.associateBy { it.videoId }
        val now = TraktPlatformClock.nowEpochMs()
        optimisticProgress.update { current ->
            current.filter { (videoId, optimistic) ->
                if (optimistic.expiresAtMs <= now) return@filter false
                val remoteEntry = remoteByVideoId[videoId] ?: return@filter true
                !remoteConfirmsOptimisticEntry(
                    remote = remoteEntry,
                    optimistic = optimistic.progress,
                )
            }
        }
    }

    private fun remoteConfirmsOptimisticEntry(
        remote: WatchProgressEntry,
        optimistic: WatchProgressEntry,
    ): Boolean {
        val normalizedRemote = remote.normalizedCompletion()
        val normalizedOptimistic = optimistic.normalizedCompletion()
        val remoteNewEnough = normalizedRemote.lastUpdatedEpochMs >= normalizedOptimistic.lastUpdatedEpochMs - 60_000L
        if (normalizedOptimistic.isEffectivelyCompleted) {
            return normalizedRemote.isEffectivelyCompleted && remoteNewEnough
        }

        val closeEnough = abs(normalizedRemote.progressFraction - normalizedOptimistic.progressFraction) <= 0.03f
        return closeEnough && remoteNewEnough
    }

    fun applyOptimisticProgress(entry: WatchProgressEntry) {
        if (!TraktAuthRepository.isAuthenticated.value) return
        val normalizedEntry = entry.normalizedCompletion()
        putOptimisticProgress(normalizedEntry)
        publishProgressState()
    }

    fun applyOptimisticRemoval(
        contentId: String,
        seasonNumber: Int? = null,
        episodeNumber: Int? = null,
    ) {
        if (!TraktAuthRepository.isAuthenticated.value) return
        val normalizedContentId = contentId.trim()
        if (normalizedContentId.isBlank()) return
        if (!hasCompleteTraktEpisodeContext(seasonNumber, episodeNumber)) return
        val shouldRemove: (WatchProgressEntry) -> Boolean = { entry ->
            entry.matchesTraktRemovalContext(
                contentId = normalizedContentId,
                seasonNumber = seasonNumber,
                episodeNumber = episodeNumber,
            )
        }
        removeOptimisticProgress(shouldRemove)
        remoteEntriesSnapshot = remoteEntriesSnapshot.filterNot(shouldRemove)
        publishProgressState()
    }

    suspend fun removeProgress(
        contentId: String,
        seasonNumber: Int? = null,
        episodeNumber: Int? = null,
        traktEpisode: Pair<Int, Int>? = null,
    ) {
        val normalizedContentId = contentId.trim()
        if (normalizedContentId.isBlank()) return
        if (!hasCompleteTraktEpisodeContext(seasonNumber, episodeNumber)) return
        val headers = TraktAuthRepository.authorizedHeaders() ?: return

        applyOptimisticRemoval(
            contentId = normalizedContentId,
            seasonNumber = seasonNumber,
            episodeNumber = episodeNumber,
        )

        val playbackMovies = runCatching {
            json.decodeFromString<List<TraktPlaybackItem>>(
                httpGetTextWithHeaders(
                    url = "$BASE_URL/sync/playback/movies",
                    headers = headers,
                ),
            )
        }.getOrDefault(emptyList())
        val playbackEpisodes = runCatching {
            json.decodeFromString<List<TraktPlaybackItem>>(
                httpGetTextWithHeaders(
                    url = "$BASE_URL/sync/playback/episodes",
                    headers = headers,
                ),
            )
        }.getOrDefault(emptyList())

        val movieIds = playbackMovies
            .filter { item -> normalizeTraktContentId(item.movie?.ids, fallback = item.movie?.title) == normalizedContentId }
            .mapNotNull { it.id }
        val showEpisodes = playbackEpisodes.filter { item ->
            traktShowContentId(item.show?.ids, item.show?.title, sharedImdbIds) == normalizedContentId
        }
        var removedTraktEpisode = traktEpisode
        val matchingEpisodes = if (seasonNumber == null || episodeNumber == null) {
            showEpisodes
        } else {
            fun numbered(numbers: Pair<Int, Int>) = showEpisodes.filter { item ->
                item.episode?.season == numbers.first && item.episode.number == numbers.second
            }
            var matches = numbered(traktEpisode ?: (seasonNumber to episodeNumber))
            if (matches.isEmpty() && traktEpisode == null && showEpisodes.isNotEmpty()) {
                // The add-on's numbering can differ from Trakt's.
                val mapped = runCatching {
                    TraktEpisodeMappingService.resolveEpisodeMapping(
                        contentId = normalizedContentId,
                        contentType = "series",
                        videoId = null,
                        season = seasonNumber,
                        episode = episodeNumber,
                    )
                }.onFailure { error ->
                    if (error is CancellationException) throw error
                }.getOrNull()
                if (mapped != null) {
                    removedTraktEpisode = mapped.season to mapped.episode
                    matches = numbered(mapped.season to mapped.episode)
                }
            }
            matches
        }
        val episodeIds = matchingEpisodes.mapNotNull { it.id }

        (movieIds + episodeIds).forEach { playbackId ->
            runCatching {
                httpRequestRaw(
                    method = "DELETE",
                    url = "$BASE_URL/sync/playback/$playbackId",
                    headers = headers,
                    body = "",
                )
            }.onFailure { error ->
                if (error is CancellationException) throw error
                log.w { "Failed to delete Trakt playback $playbackId: ${error.message}" }
            }
        }

        // A sync already running read the playback list before the delete, so it must not be joined.
        invalidateInFlightRefreshes()
        applyOptimisticRemoval(normalizedContentId, seasonNumber, episodeNumber)
        removedTraktEpisode?.let { (season, episode) ->
            applyOptimisticRemoval(normalizedContentId, season, episode)
        }
        invalidateAndRefresh()
    }

    /** Null when a page fails, so the caller keeps the last hidden set instead of a partial one. */
    private suspend fun fetchHiddenShowIds(headers: Map<String, String>): Set<String>? {
        val items = readAllTraktPages(
            pageLimit = 1000,
            fetchPage = { page, limit ->
                httpGetTextWithHeaders(
                    url = "$BASE_URL/users/hidden/dropped?type=show&page=$page&limit=$limit",
                    headers = headers,
                )
            },
            decodePage = { payload -> json.decodeFromString<List<TraktHiddenItem>>(payload) },
        ) ?: return null

        val allIds = mutableSetOf<String>()
        for (item in items) {
            val ids = item.show?.ids ?: continue
            ids.imdb?.takeIf { it.isNotBlank() }?.let { allIds.add(it) }
            ids.tmdb?.let { allIds.add("tmdb:$it") }
            ids.trakt?.let { allIds.add("trakt:$it") }
        }
        return allIds
    }

    private suspend fun fetchPlaybackItems(
        headers: Map<String, String>,
    ): Pair<List<TraktPlaybackItem>, List<TraktPlaybackItem>> = withContext(Dispatchers.Default) {
        val (moviesPayload, episodesPayload) = coroutineScope {
            val movies = async {
                httpGetTextWithHeaders(
                    url = "$BASE_URL/sync/playback/movies",
                    headers = headers,
                )
            }
            val episodes = async {
                httpGetTextWithHeaders(
                    url = "$BASE_URL/sync/playback/episodes",
                    headers = headers,
                )
            }
            movies.await() to episodes.await()
        }

        json.decodeFromString<List<TraktPlaybackItem>>(moviesPayload) to
            json.decodeFromString<List<TraktPlaybackItem>>(episodesPayload)
    }

    private fun mapPlaybackItems(
        items: Pair<List<TraktPlaybackItem>, List<TraktPlaybackItem>>,
    ): List<WatchProgressEntry> {
        val (moviePlayback, episodePlayback) = items

        val inProgressMovies = moviePlayback.mapIndexedNotNull { index, item ->
            mapPlaybackMovie(item = item, fallbackIndex = index)
        }

        val inProgressEpisodes = episodePlayback.mapIndexedNotNull { index, item ->
            mapPlaybackEpisode(item = item, fallbackIndex = index)
        }

        return mergeNewestByVideoId(inProgressMovies + inProgressEpisodes)
    }

    private suspend fun fetchHistoryEntries(headers: Map<String, String>): List<WatchProgressEntry> = withContext(Dispatchers.Default) {
        val (episodeHistory, movieHistory) = coroutineScope {
            val episodeHistory = async {
                fetchRecentEpisodeHistoryEntries(headers) ?: error("Trakt episode history request failed")
            }
            val movieHistory = async { fetchRecentMovieHistoryEntries(headers) }
            episodeHistory.await() to movieHistory.await()
        }

        mergeNewestByVideoId(episodeHistory + movieHistory)
    }

    private suspend fun fetchRecentEpisodeHistoryEntries(
        headers: Map<String, String>,
    ): List<WatchProgressEntry>? {
        val cutoffMs = recentWatchCutoffMs()
        return collectRecentTraktEpisodeHistory(
            maxPages = if (cutoffMs == null) HISTORY_MAX_PAGES_ALL else HISTORY_MAX_PAGES,
            cutoffMs = cutoffMs,
            fetchPage = { page ->
                val url = buildString {
                    append("$BASE_URL/sync/history/episodes?page=$page&limit=$HISTORY_PAGE_LIMIT")
                    cutoffMs?.let { append("&start_at=").append(epochMsToTraktIso(it)) }
                }
                httpRequestRaw(
                    method = "GET",
                    url = url,
                    headers = headers,
                    body = "",
                )
            },
            decodePage = { body -> json.decodeFromString<List<TraktHistoryEpisodeItem>>(body) },
            mapItem = { item, fallbackIndex -> mapHistoryEpisode(item = item, fallbackIndex = fallbackIndex) },
        )
    }

    private suspend fun fetchRecentMovieHistoryEntries(
        headers: Map<String, String>,
    ): List<WatchProgressEntry> {
        val cutoffMs = recentWatchCutoffMs()
        val url = buildString {
            append("$BASE_URL/sync/history/movies?limit=$HISTORY_PAGE_LIMIT")
            cutoffMs?.let { append("&start_at=").append(epochMsToTraktIso(it)) }
        }
        val payload = httpGetTextWithHeaders(url = url, headers = headers)
        val mapped = json.decodeFromString<List<TraktHistoryMovieItem>>(payload)
            .mapIndexedNotNull { index, item -> mapHistoryMovie(item = item, fallbackIndex = index) }
            .filter { entry -> cutoffMs == null || entry.lastUpdatedEpochMs >= cutoffMs }
            .distinctBy { entry -> entry.videoId }
        return mapped
    }

    private suspend fun fetchWatchedShowSeedEntries(
        headers: Map<String, String>,
    ): List<WatchProgressEntry> = withContext(Dispatchers.Default) {
        ContinueWatchingPreferencesRepository.ensureLoaded()
        val useFurthestEpisode = ContinueWatchingPreferencesRepository.uiState.value.upNextFromFurthestEpisode
        val watchedShows = TraktWatchedShowSnapshotRepository.get(headers)
        updateWatchedShowCaches(watchedShows)
        watchedShows.mapNotNull { item ->
            mapWatchedShowSeed(
                item = item,
                useFurthestEpisode = useFurthestEpisode,
            )
        }
            .sortedByDescending { entry -> entry.lastUpdatedEpochMs }
    }

    private fun updateWatchedShowCaches(items: List<TraktWatchedShowSnapshotItem>) {
        val siblingsMap = mutableMapOf<String, MutableSet<String>>()

        items.forEach { item ->
            val keys = watchedShowLookupKeys(item.show?.ids?.toExternalIds())
            if (keys.size <= 1) return@forEach
            for (key in keys) {
                val existing = siblingsMap[key]
                if (existing != null) {
                    existing.clear()
                    existing.add(AMBIGUOUS_ID_MARKER)
                } else {
                    siblingsMap[key] = (keys - key).toMutableSet()
                }
            }
        }

        sharedImdbIds = sharedTraktImdbIds(items.map { it.show?.ids?.imdb })
        showIdSiblingsMap = siblingsMap.mapValues { (_, siblings) -> siblings - sharedImdbIds }
    }

    private fun watchedShowLookupKeys(ids: TraktExternalIds?): List<String> {
        if (ids == null) return emptyList()
        return buildList {
            ids.imdb?.takeIf { it.isNotBlank() }?.let { add(it) }
            ids.tmdb?.let { add("tmdb:$it") }
            ids.trakt?.let { add("trakt:$it") }
            ids.slug?.takeIf { it.isNotBlank() }?.let { add(it) }
        }
    }

    private fun mergeNewestByVideoId(entries: List<WatchProgressEntry>): List<WatchProgressEntry> {
        val mergedByVideoId = linkedMapOf<String, WatchProgressEntry>()
        entries.forEach { rawEntry ->
            val entry = rawEntry.normalizedCompletion()
            val existing = mergedByVideoId[entry.videoId]
            if (existing == null || shouldReplaceProgressSnapshotEntry(existing = existing, candidate = entry)) {
                mergedByVideoId[entry.videoId] = entry
            }
        }

        return mergedByVideoId.values
            .toList()
            .sortedByDescending { it.lastUpdatedEpochMs }
    }

    private fun mergeEntriesPreferRichMetadata(
        current: List<WatchProgressEntry>,
        hydrated: List<WatchProgressEntry>,
    ): List<WatchProgressEntry> {
        val merged = current.associateBy { it.videoId }.toMutableMap()
        hydrated.forEach { candidate ->
            val existing = merged[candidate.videoId]
            if (existing == null || shouldReplaceEntry(existing = existing, candidate = candidate)) {
                merged[candidate.videoId] = candidate
            }
        }
        return merged.values.toList()
    }

    private fun shouldReplaceEntry(existing: WatchProgressEntry, candidate: WatchProgressEntry): Boolean {
        if (candidate.lastUpdatedEpochMs != existing.lastUpdatedEpochMs) {
            return candidate.lastUpdatedEpochMs > existing.lastUpdatedEpochMs
        }
        return metadataScore(candidate) > metadataScore(existing)
    }

    private fun metadataScore(entry: WatchProgressEntry): Int {
        var score = 0
        if (!entry.logo.isNullOrBlank()) score += 1
        if (!entry.poster.isNullOrBlank()) score += 1
        if (!entry.background.isNullOrBlank()) score += 1
        if (!entry.episodeTitle.isNullOrBlank()) score += 1
        if (!entry.episodeThumbnail.isNullOrBlank()) score += 1
        if (!entry.pauseDescription.isNullOrBlank()) score += 1
        return score
    }

    private fun nextRefreshRequestId(): Long {
        refreshRequestId += 1L
        return refreshRequestId
    }

    private fun invalidateInFlightRefreshes() {
        refreshRequestId += 1L
        inFlightRefresh?.cancel()
        inFlightRefresh = null
        metadataHydrationJob?.cancel()
        metadataHydrationJob = null
    }

    private fun isLatestRefreshRequest(requestId: Long): Boolean = refreshRequestId == requestId

    private suspend fun hydrateEntriesFromAddonMeta(
        requestId: Long,
        entries: List<WatchProgressEntry>,
    ) = coroutineScope {
        if (entries.isEmpty()) return@coroutineScope

        val entriesByContent = entries
            .groupBy { entry -> entry.parentMetaType to entry.parentMetaId }
            .entries
            .take(METADATA_HYDRATION_LIMIT)

        val semaphore = Semaphore(METADATA_FETCH_CONCURRENCY)
        val results = Channel<TraktMetadataHydrationResult>(Channel.UNLIMITED)
        entriesByContent.forEach { (key, contentEntries) ->
            launch {
                val (metaType, metaId) = key
                val meta = semaphore.withPermit {
                    fetchAddonMetaForHydration(
                        metaType = metaType,
                        metaId = metaId,
                    )
                }
                results.send(
                    TraktMetadataHydrationResult(
                        entries = contentEntries,
                        meta = meta,
                    ),
                )
            }
        }

        repeat(entriesByContent.size) {
            val result = results.receive()
            if (!isLatestRefreshRequest(requestId)) {
                throw CancellationException("Superseded Trakt metadata hydration request $requestId")
            }
            val meta = result.meta ?: return@repeat
            val hydrated = hydrateEntriesWithAddonMeta(
                entries = result.entries,
                meta = meta,
            )
            if (hydrated.isEmpty()) return@repeat

            val hydratedByVideoId = hydrated.associateBy { entry -> entry.videoId }
            val remoteVideoIds = remoteEntriesSnapshot.mapTo(mutableSetOf()) { entry -> entry.videoId }
            val remoteHydrated = hydrated.filter { entry -> entry.videoId in remoteVideoIds }
            var changed = false
            if (remoteHydrated.isNotEmpty()) {
                val merged = mergeEntriesPreferRichMetadata(
                    current = remoteEntriesSnapshot,
                    hydrated = remoteHydrated,
                )
                if (merged != remoteEntriesSnapshot) {
                    remoteEntriesSnapshot = merged
                    changed = true
                }
            }

            optimisticProgress.update { current ->
                val updated = current.mapValues { (videoId, optimistic) ->
                    val hydratedEntry = hydratedByVideoId[videoId] ?: return@mapValues optimistic
                    val normalizedHydrated = hydratedEntry.normalizedCompletion()
                    if (shouldReplaceEntry(existing = optimistic.progress, candidate = normalizedHydrated)) {
                        optimistic.copy(progress = normalizedHydrated)
                    } else {
                        optimistic
                    }
                }
                if (updated != current) {
                    changed = true
                }
                updated
            }

            if (changed) {
                publishProgressState(
                    isLoading = false,
                    errorMessage = null,
                )
            }
        }
        results.close()
    }

    private suspend fun fetchAddonMetaForHydration(
        metaType: String,
        metaId: String,
    ): MetaDetails? {
        val normalizedType = when (metaType.lowercase()) {
            "movie", "film" -> "movie"
            else -> "series"
        }
        return try {
            withTimeoutOrNull(METADATA_FETCH_TIMEOUT_MS) {
                MetaDetailsRepository.fetch(type = normalizedType, id = metaId)
            }
        } catch (error: CancellationException) {
            throw error
        } catch (_: Throwable) {
            null
        }
    }

    private suspend fun hydrateEntriesWithAddonMeta(
        entries: List<WatchProgressEntry>,
        meta: MetaDetails,
    ): List<WatchProgressEntry> =
        entries.map { entry ->
            var resolvedSeason = entry.seasonNumber
            var resolvedEpisode = entry.episodeNumber

            val episode = if (resolvedSeason != null && resolvedEpisode != null) {
                val directMatch = meta.videos.firstOrNull { video ->
                    video.season == resolvedSeason && video.episode == resolvedEpisode
                }
                if (directMatch != null) {
                    directMatch
                } else {
                    val remapped = runCatching {
                        TraktEpisodeMappingService.resolveAddonEpisodeMapping(
                            contentId = entry.parentMetaId,
                            contentType = "series",
                            season = resolvedSeason,
                            episode = resolvedEpisode,
                            episodeTitle = entry.episodeTitle,
                        )
                    }.onFailure { error ->
                        if (error is CancellationException) throw error
                    }.getOrNull()
                    if (remapped != null) {
                        resolvedSeason = remapped.season
                        resolvedEpisode = remapped.episode
                        meta.videos.firstOrNull { video ->
                            video.season == remapped.season && video.episode == remapped.episode
                        }
                    } else {
                        null
                    }
                }
            } else {
                null
            }

            entry.copy(
                title = entry.title.takeIf { it.isNotBlank() } ?: meta.name,
                logo = entry.logo?.takeIf(String::isNotBlank) ?: meta.logo,
                poster = entry.poster?.takeIf(String::isNotBlank) ?: meta.poster,
                background = entry.background?.takeIf(String::isNotBlank) ?: meta.background,
                seasonNumber = if (entry.isCompleted) entry.seasonNumber else (resolvedSeason ?: entry.seasonNumber),
                episodeNumber = if (entry.isCompleted) entry.episodeNumber else (resolvedEpisode ?: entry.episodeNumber),
                episodeTitle = entry.episodeTitle?.takeIf(String::isNotBlank) ?: episode?.title,
                episodeThumbnail = entry.episodeThumbnail?.takeIf(String::isNotBlank) ?: episode?.thumbnail,
                pauseDescription = entry.pauseDescription?.takeIf(String::isNotBlank)
                    ?: episode?.overview?.takeIf(String::isNotBlank)
                    ?: meta.description?.takeIf(String::isNotBlank),
            )
        }

    private fun mapPlaybackMovie(item: TraktPlaybackItem, fallbackIndex: Int): WatchProgressEntry? {
        val movie = item.movie ?: return null
        val parentMetaId = normalizeTraktContentId(movie.ids, fallback = movie.title)
        if (parentMetaId.isBlank()) return null

        val progressPercent = normalizeTraktProgressPercent(item.progress) ?: return null
        if (progressPercent <= 0f) return null

        return movieEntry(
            movie = movie,
            parentMetaId = parentMetaId,
            positionMs = 0L,
            updatedAtMs = rankedTimestamp(item.pausedAt, fallbackIndex),
            isCompleted = progressPercent >= TRAKT_COMPLETION_PERCENT_THRESHOLD,
            progressPercent = progressPercent,
            source = WatchProgressSourceTraktPlayback,
        ).normalizedCompletion()
    }

    private fun mapPlaybackEpisode(item: TraktPlaybackItem, fallbackIndex: Int): WatchProgressEntry? {
        val show = item.show ?: return null
        val episode = item.episode ?: return null
        val season = episode.season ?: return null
        val number = episode.number ?: return null

        val parentMetaId = traktShowContentId(show.ids, show.title, sharedImdbIds)
        if (parentMetaId.isBlank()) return null

        val progressPercent = normalizeTraktProgressPercent(item.progress) ?: return null
        if (progressPercent <= 0f) return null

        return episodeEntry(
            show = show,
            episode = episode,
            parentMetaId = parentMetaId,
            season = season,
            number = number,
            positionMs = 0L,
            updatedAtMs = rankedTimestamp(item.pausedAt, fallbackIndex),
            isCompleted = progressPercent >= TRAKT_COMPLETION_PERCENT_THRESHOLD,
            progressPercent = progressPercent,
            source = WatchProgressSourceTraktPlayback,
        ).normalizedCompletion()
    }

    private fun mapHistoryEpisode(item: TraktHistoryEpisodeItem, fallbackIndex: Int): WatchProgressEntry? {
        val show = item.show ?: return null
        val episode = item.episode ?: return null
        val season = episode.season ?: return null
        val number = episode.number ?: return null

        val parentMetaId = traktShowContentId(show.ids, show.title, sharedImdbIds)
        if (parentMetaId.isBlank()) return null

        return episodeEntry(
            show = show,
            episode = episode,
            parentMetaId = parentMetaId,
            season = season,
            number = number,
            positionMs = 1L,
            updatedAtMs = rankedTimestamp(item.watchedAt, fallbackIndex),
            isCompleted = true,
            progressPercent = 100f,
            source = WatchProgressSourceTraktHistory,
        )
    }

    private fun mapHistoryMovie(item: TraktHistoryMovieItem, fallbackIndex: Int): WatchProgressEntry? {
        val movie = item.movie ?: return null
        val parentMetaId = normalizeTraktContentId(movie.ids, fallback = movie.title)
        if (parentMetaId.isBlank()) return null

        return movieEntry(
            movie = movie,
            parentMetaId = parentMetaId,
            positionMs = 1L,
            updatedAtMs = rankedTimestamp(item.watchedAt, fallbackIndex),
            isCompleted = true,
            progressPercent = 100f,
            source = WatchProgressSourceTraktHistory,
        )
    }

    /** A movie from either the playback list or the history; position and duration are placeholders. */
    private fun movieEntry(
        movie: TraktMedia,
        parentMetaId: String,
        positionMs: Long,
        updatedAtMs: Long,
        isCompleted: Boolean,
        progressPercent: Float,
        source: String,
    ) = WatchProgressEntry(
        contentType = "movie",
        parentMetaId = parentMetaId,
        parentMetaType = "movie",
        videoId = parentMetaId,
        title = movie.title ?: parentMetaId,
        lastPositionMs = positionMs,
        durationMs = positionMs,
        lastUpdatedEpochMs = updatedAtMs,
        isCompleted = isCompleted,
        progressPercent = progressPercent,
        source = source,
    )

    private fun episodeEntry(
        show: TraktMedia,
        episode: TraktEpisode,
        parentMetaId: String,
        season: Int,
        number: Int,
        positionMs: Long,
        updatedAtMs: Long,
        isCompleted: Boolean,
        progressPercent: Float,
        source: String,
    ) = WatchProgressEntry(
        contentType = "series",
        parentMetaId = parentMetaId,
        parentMetaType = "series",
        videoId = buildPlaybackVideoId(
            parentMetaId = parentMetaId,
            seasonNumber = season,
            episodeNumber = number,
            fallbackVideoId = episode.ids?.trakt?.let { "trakt:$it" },
        ),
        title = show.title ?: parentMetaId,
        seasonNumber = season,
        episodeNumber = number,
        episodeTitle = episode.title,
        lastPositionMs = positionMs,
        durationMs = positionMs,
        lastUpdatedEpochMs = updatedAtMs,
        isCompleted = isCompleted,
        progressPercent = progressPercent,
        source = source,
    )

    private fun mapWatchedShowSeed(
        item: TraktWatchedShowSnapshotItem,
        useFurthestEpisode: Boolean,
    ): WatchProgressEntry? {
        val show = item.show ?: return null
        val parentMetaId = traktShowContentId(show.ids?.toExternalIds(), show.title, sharedImdbIds)
        if (parentMetaId.isBlank()) return null

        val completedEpisode = item.seasons.orEmpty()
            .asSequence()
            .filter { season -> (season.number ?: 0) > 0 }
            .flatMap { season ->
                val seasonNumber = season.number ?: return@flatMap emptySequence()
                season.episodes.orEmpty()
                    .asSequence()
                    .filter { episode -> (episode.number ?: 0) > 0 && (episode.plays ?: 1) > 0 }
                    .mapNotNull { episode ->
                        val episodeNumber = episode.number ?: return@mapNotNull null
                        TraktWatchedShowEpisodeSeed(
                            season = seasonNumber,
                            episode = episodeNumber,
                            watchedAt = rankedTimestamp(
                                isoDate = episode.lastWatchedAt ?: item.lastWatchedAt,
                                fallbackIndex = 0,
                            ),
                        )
                    }
            }
            .maxWithOrNull(
                if (useFurthestEpisode) {
                    compareBy<TraktWatchedShowEpisodeSeed>(
                        { it.season },
                        { it.episode },
                        { it.watchedAt },
                    )
                } else {
                    compareBy<TraktWatchedShowEpisodeSeed>(
                        { it.watchedAt },
                        { it.season },
                        { it.episode },
                    )
                },
            ) ?: return null

        return WatchProgressEntry(
            contentType = "series",
            parentMetaId = parentMetaId,
            parentMetaType = "series",
            videoId = buildPlaybackVideoId(
                parentMetaId = parentMetaId,
                seasonNumber = completedEpisode.season,
                episodeNumber = completedEpisode.episode,
                fallbackVideoId = null,
            ),
            title = show.title ?: parentMetaId,
            seasonNumber = completedEpisode.season,
            episodeNumber = completedEpisode.episode,
            episodeTitle = null,
            lastPositionMs = 1L,
            durationMs = 1L,
            lastUpdatedEpochMs = completedEpisode.watchedAt,
            isCompleted = true,
            progressPercent = 100f,
            source = WatchProgressSourceTraktShowProgress,
        )
    }

    private fun recentWatchCutoffMs(): Long? {
        val daysCap = normalizeTraktContinueWatchingDaysCap(
            TraktSettingsRepository.uiState.value.continueWatchingDaysCap,
        )
        if (daysCap == TRAKT_CONTINUE_WATCHING_DAYS_CAP_ALL) return null
        return TraktPlatformClock.nowEpochMs() - (daysCap.toLong() * MILLIS_PER_DAY)
    }

    private fun epochMsToTraktIso(epochMs: Long): String =
        Instant.fromEpochSeconds(epochMs.coerceAtLeast(0L) / 1000L).toString().replace("Z", ".000Z")

    private fun rankedTimestamp(isoDate: String?, fallbackIndex: Int): Long {
        isoDate
            ?.takeIf { it.isNotBlank() }
            ?.let(TraktPlatformClock::parseIsoDateTimeToEpochMs)
            ?.let { return it }
        return TraktPlatformClock.nowEpochMs() - (fallbackIndex * 1_000L)
    }
}

/** Trakt reports progress as a percentage, so 1 means one percent. */
internal fun normalizeTraktProgressPercent(rawProgress: Float?): Float? =
    rawProgress?.takeIf { it.isFinite() }?.coerceIn(0f, 100f)

internal fun sharedTraktImdbIds(imdbIds: List<String?>): Set<String> =
    imdbIds.filterNotNull()
        .filter { it.isNotBlank() }
        .groupingBy { it }
        .eachCount()
        .filterValues { it > 1 }
        .keys

/**
 * A show whose IMDb id another show also carries goes under its TMDB or Trakt id instead.
 * Known limit: a title an add-on opens under the shared IMDb id then finds no Trakt progress, since
 * that id does not say which of the shows is meant.
 */
internal fun traktShowContentId(
    ids: TraktExternalIds?,
    title: String?,
    sharedImdbIds: Set<String>,
): String {
    val usable = if (ids != null && ids.imdb in sharedImdbIds && (ids.tmdb != null || ids.trakt != null)) {
        ids.copy(imdb = null)
    } else {
        ids
    }
    return normalizeTraktContentId(usable, fallback = title)
}

/**
 * Trakt's own numbers for a paused episode. Its video id keeps them after the season and episode
 * are rewritten to the add-on's numbering.
 */
internal fun WatchProgressEntry.traktPlaybackEpisodeNumbers(): Pair<Int, Int>? {
    if (source != WatchProgressSourceTraktPlayback) return null
    val prefix = "$parentMetaId:"
    if (!videoId.startsWith(prefix)) return null
    val numbers = videoId.removePrefix(prefix).split(':').map { it.toIntOrNull() ?: return null }
    return if (numbers.size == 2) numbers[0] to numbers[1] else null
}

/** A refresh replaced by a newer one ends quietly; only the caller's own cancellation is thrown. */
internal suspend fun Deferred<Unit>.awaitUnlessSuperseded() {
    try {
        await()
    } catch (_: CancellationException) {
        currentCoroutineContext().ensureActive()
    }
}

/**
 * Reads every page of a paged Trakt list. Returns null as soon as a page fails or can't be decoded,
 * so a partial list is never taken for the full one.
 */
internal suspend fun <T> readAllTraktPages(
    pageLimit: Int,
    fetchPage: suspend (page: Int, limit: Int) -> String,
    decodePage: (String) -> List<T>,
): List<T>? {
    val items = mutableListOf<T>()
    var page = 1
    while (true) {
        val pageItems = try {
            decodePage(fetchPage(page, pageLimit))
        } catch (error: CancellationException) {
            throw error
        } catch (_: Exception) {
            return null
        }
        items += pageItems
        if (pageItems.size < pageLimit) return items
        page++
    }
}

/**
 * Walks the recent episode history pages and keeps the newest entry per show. Returns null when a
 * page answers with an error or can't be decoded, so a partial history is never taken for the full one.
 */
internal suspend fun <T> collectRecentTraktEpisodeHistory(
    maxPages: Int,
    cutoffMs: Long?,
    fetchPage: suspend (page: Int) -> RawHttpResponse,
    decodePage: (String) -> List<T>,
    mapItem: (item: T, fallbackIndex: Int) -> WatchProgressEntry?,
): List<WatchProgressEntry>? {
    val resultsByShow = linkedMapOf<String, WatchProgressEntry>()
    var fallbackIndex = 0
    var page = 1

    while (page <= maxPages && resultsByShow.size < MAX_RECENT_EPISODE_HISTORY_ENTRIES) {
        val response = fetchPage(page)
        if (response.status !in 200..299) return null

        val items = runCatching { decodePage(response.body) }.getOrNull() ?: return null
        if (items.isEmpty()) break

        var shouldStop = false
        for (item in items) {
            val entry = mapItem(item, fallbackIndex++) ?: continue
            if (cutoffMs != null && entry.lastUpdatedEpochMs < cutoffMs) {
                shouldStop = true
                continue
            }
            if (!resultsByShow.containsKey(entry.parentMetaId)) {
                resultsByShow[entry.parentMetaId] = entry
            }
            if (resultsByShow.size >= MAX_RECENT_EPISODE_HISTORY_ENTRIES) {
                shouldStop = true
                break
            }
        }

        val pageCount = response.headerInt("x-pagination-page-count")
        if (items.size < HISTORY_PAGE_LIMIT || shouldStop || (pageCount != null && page >= pageCount)) break
        page += 1
    }

    return resultsByShow.values.toList()
}

internal fun hasCompleteTraktEpisodeContext(
    seasonNumber: Int?,
    episodeNumber: Int?,
): Boolean = (seasonNumber == null) == (episodeNumber == null)

internal fun WatchProgressEntry.matchesTraktRemovalContext(
    contentId: String,
    seasonNumber: Int? = null,
    episodeNumber: Int? = null,
): Boolean {
    val normalizedContentId = contentId.trim()
    if (normalizedContentId.isBlank()) return false
    if (!hasCompleteTraktEpisodeContext(seasonNumber, episodeNumber)) return false
    if (parentMetaId != normalizedContentId) return false
    return seasonNumber == null || (
        this.seasonNumber == seasonNumber && this.episodeNumber == episodeNumber
    )
}

@Serializable
private data class TraktPlaybackItem(
    @SerialName("id") val id: Long? = null,
    @SerialName("progress") val progress: Float? = null,
    @SerialName("paused_at") val pausedAt: String? = null,
    @SerialName("movie") val movie: TraktMedia? = null,
    @SerialName("show") val show: TraktMedia? = null,
    @SerialName("episode") val episode: TraktEpisode? = null,
)

@Serializable
private data class TraktLastActivitiesResponse(
    @SerialName("movies") val movies: TraktLastActivitiesMedia? = null,
    @SerialName("episodes") val episodes: TraktLastActivitiesMedia? = null,
)

@Serializable
private data class TraktLastActivitiesMedia(
    @SerialName("watched_at") val watchedAt: String? = null,
    @SerialName("paused_at") val pausedAt: String? = null,
)

@Serializable
private data class TraktHistoryEpisodeItem(
    @SerialName("watched_at") val watchedAt: String? = null,
    @SerialName("show") val show: TraktMedia? = null,
    @SerialName("episode") val episode: TraktEpisode? = null,
)

@Serializable
private data class TraktHistoryMovieItem(
    @SerialName("watched_at") val watchedAt: String? = null,
    @SerialName("movie") val movie: TraktMedia? = null,
)

private data class TraktWatchedShowEpisodeSeed(
    val season: Int,
    val episode: Int,
    val watchedAt: Long,
)

@Serializable
private data class TraktMedia(
    @SerialName("title") val title: String? = null,
    @SerialName("ids") val ids: TraktExternalIds? = null,
)

@Serializable
private data class TraktEpisode(
    @SerialName("title") val title: String? = null,
    @SerialName("season") val season: Int? = null,
    @SerialName("number") val number: Int? = null,
    @SerialName("ids") val ids: TraktExternalIds? = null,
)

@Serializable
private data class TraktHiddenItem(
    @SerialName("show") val show: TraktMedia? = null,
)
