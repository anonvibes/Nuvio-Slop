package com.nuvio.app.features.calendar

import co.touchlab.kermit.Logger
import com.nuvio.app.core.auth.AuthRepository
import com.nuvio.app.core.auth.AuthState
import com.nuvio.app.core.time.EpisodeReleaseDatePlatform
import com.nuvio.app.core.time.parseEpisodeReleaseEpochMs
import com.nuvio.app.features.library.LibraryRepository
import com.nuvio.app.features.profiles.ProfileRepository
import com.nuvio.app.features.watched.WatchedRepository
import com.nuvio.app.features.watchprogress.ContinueWatchingEnrichmentCache
import com.nuvio.app.features.watchprogress.ContinueWatchingPreferencesRepository
import com.nuvio.app.features.watchprogress.CurrentDateProvider
import com.nuvio.app.features.watchprogress.WatchProgressRepository
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.serialization.json.Json

private const val CALENDAR_FETCH_CONCURRENCY = 3
private const val CALENDAR_FETCH_BATCH_SIZE = 6
private const val REFRESH_DEBOUNCE_MS = 500L

data class CalendarView(
    val today: Long,
    val days: List<CalendarDay>,
    val isRefreshing: Boolean,
    val hasRefreshed: Boolean,
    val isWatched: (CalendarEntry) -> Boolean,
)

/**
 * Which shows are followed and when their episodes air, ported from the official app.
 * Unlike the official app it only reads the account: the schedule is stored on this computer and
 * never uploaded. The view is built when asked for, and [changes] says when to ask again.
 */
@OptIn(FlowPreview::class)
object CalendarRepository {
    /** Whose schedule is loaded. A different account or profile never sees another's. */
    private data class Owner(val userId: String?, val profileId: Int)

    private val log = Logger.withTag("Calendar")
    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
    }
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val requests = Channel<Unit>(Channel.CONFLATED)
    private val updates = MutableSharedFlow<Unit>(extraBufferCapacity = 1, onBufferOverflow = BufferOverflow.DROP_OLDEST)
    val changes: SharedFlow<Unit> = updates.asSharedFlow()
    private val lock = Any()
    private var loaded: Pair<Owner, CalendarSnapshot>? = null
    private var started = false
    @Volatile private var refreshing = false
    @Volatile private var refreshedFor: Owner? = null

    /** Called when the screen opens: loads what the list is made from and fetches what is due. */
    fun open() {
        LibraryRepository.ensureLoaded()
        WatchProgressRepository.ensureLoaded()
        WatchedRepository.ensureLoaded()
        ContinueWatchingPreferencesRepository.ensureLoaded()
        start()
        requests.trySend(Unit)
    }

    fun view(): CalendarView {
        val owner = owner()
        val snapshot = load(owner)
        val byId = snapshot.series.associateBy { it.contentId }
        val series = targets(snapshot).mapNotNull { byId[it.contentId] }
        val today = calendarToday()
        val watched = CalendarWatched(
            WatchedRepository.uiState.value.watchedKeys,
            completedCalendarEpisodes(WatchProgressRepository.uiState.value.entries),
        )
        return CalendarView(
            today = today,
            days = buildCalendarDays(series, today - CALENDAR_PAST_DAYS, today + CALENDAR_FUTURE_DAYS),
            isRefreshing = refreshing,
            hasRefreshed = refreshedFor == owner,
            isWatched = watched::contains,
        )
    }

    private fun start() {
        synchronized(lock) {
            if (started) return
            started = true
        }
        scope.launch {
            for (request in requests) {
                try {
                    runRefresh()
                } catch (error: CancellationException) {
                    currentCoroutineContext().ensureActive()
                    log.w { "Calendar refresh cancelled: ${error.message}" }
                } catch (error: Exception) {
                    log.w { "Calendar refresh failed: ${error.message}" }
                    // Show what is stored rather than loading for ever.
                    refreshedFor = owner()
                } finally {
                    refreshing = false
                    updates.tryEmit(Unit)
                }
            }
        }
        // Saving, watching or marking a title changes which shows are followed.
        scope.launch {
            combine(
                LibraryRepository.uiState.map { it.items }.distinctUntilChanged(),
                WatchProgressRepository.uiState.map { state -> state.entries.mapTo(HashSet()) { it.parentMetaId to it.isEffectivelyCompleted } }
                    .distinctUntilChanged(),
                WatchedRepository.uiState.map { it.watchedKeys }.distinctUntilChanged(),
            ) { _, _, _ -> }
                .debounce(REFRESH_DEBOUNCE_MS)
                .collect { requests.trySend(Unit) }
        }
    }

    private suspend fun runRefresh() {
        val owner = owner()
        var snapshot = load(owner)
        val tracked = targets(snapshot)
        val startedAt = EpisodeReleaseDatePlatform.nowEpochMs()
        val byId = snapshot.series.associateBy { it.contentId }
        val due = tracked.filter { target ->
            isCalendarDue(byId[target.contentId], snapshot.retries[target.contentId]?.retryAt, startedAt)
        }
        if (due.isNotEmpty()) {
            refreshing = true
            updates.tryEmit(Unit)
        }
        val permits = Semaphore(CALENDAR_FETCH_CONCURRENCY)
        for (batch in due.chunked(CALENDAR_FETCH_BATCH_SIZE)) {
            val results = coroutineScope {
                batch.map { target ->
                    async { permits.withPermit { target to fetchEpisodeSchedule(target) } }
                }.awaitAll()
            }
            // Schedules come from the active profile's add-ons, so stop if that changed meanwhile.
            if (owner() != owner) return
            snapshot = snapshot.withResults(results, EpisodeReleaseDatePlatform.nowEpochMs())
            save(owner, snapshot)
            updates.tryEmit(Unit)
        }
        // Nothing followed can also mean the lists have not loaded yet; do not prune on that.
        if (tracked.isNotEmpty()) {
            val trackedIds = tracked.mapTo(HashSet()) { it.contentId }
            save(owner, snapshot.pruned(trackedIds, EpisodeReleaseDatePlatform.nowEpochMs()))
        }
        refreshedFor = owner
    }

    /** Recently watched and saved shows, plus saved shows that are about to premiere. */
    private fun targets(snapshot: CalendarSnapshot): List<CalendarTarget> {
        val library = LibraryRepository.uiState.value.items
        val progress = WatchProgressRepository.uiState.value.entries
        val watched = WatchedRepository.uiState.value.items
        val siblings = WatchProgressRepository.showIdSiblings()
        val nowMs = EpisodeReleaseDatePlatform.nowEpochMs()
        val upcomingIds = snapshot.series.asSequence()
            .filter { series -> series.episodes.any { (parseEpisodeReleaseEpochMs(it.released) ?: 0L) > nowMs } }
            .mapTo(HashSet()) { it.contentId }
        ContinueWatchingEnrichmentCache
            .getNextUpSnapshot(ProfileRepository.activeProfileId, WatchProgressRepository.activeSourceState.value)
            .filterNot { it.hasAired }
            .forEach { upcomingIds += it.contentId }
        val followed = calendarTargets(
            library,
            progress,
            nowMs,
            WatchProgressRepository::isDroppedShow,
            watched,
            siblings,
            upcomingIds,
        )
        val followedIds = followed.flatMapTo(HashSet()) { siblings.validSiblingIds(it.contentId) }
        val premieres = calendarPremiereCandidates(
            library = library,
            progressContentIds = progress.mapTo(HashSet()) { it.parentMetaId },
            progressSeriesIds = progress.mapNotNullTo(HashSet()) { videoSeriesId(it.videoId) },
            watchedContentIds = watched.asSequence().filter { it.season != null }.mapTo(HashSet()) { it.id },
            siblings = siblings,
            isDropped = WatchProgressRepository::isDroppedShow,
            currentYear = CurrentDateProvider.todayIsoDate().take(4).toIntOrNull() ?: 0,
        )
        return followed + premieres.filter { premiere ->
            siblings.validSiblingIds(premiere.contentId).none { it in followedIds }
        }
    }

    private fun owner() = Owner(
        (AuthRepository.state.value as? AuthState.Authenticated)?.userId,
        ProfileRepository.activeProfileId,
    )

    private fun load(owner: Owner): CalendarSnapshot = synchronized(lock) {
        loaded?.takeIf { it.first == owner }?.second
            ?: readSnapshot(owner.profileId).also { loaded = owner to it }
    }

    private fun readSnapshot(profileId: Int): CalendarSnapshot {
        val payload = CalendarStorage.loadPayload(profileId) ?: return CalendarSnapshot()
        return try {
            json.decodeFromString(CalendarSnapshot.serializer(), payload)
        } catch (error: Exception) {
            log.w { "Calendar snapshot unreadable: ${error.message}" }
            CalendarSnapshot()
        }
    }

    private fun save(owner: Owner, snapshot: CalendarSnapshot) = synchronized(lock) {
        // Signing out wipes the stores; a late result must not write the old account's shows back.
        if (owner() != owner || loaded?.first != owner || loaded?.second == snapshot) return@synchronized
        loaded = owner to snapshot
        CalendarStorage.savePayload(owner.profileId, json.encodeToString(CalendarSnapshot.serializer(), snapshot))
    }
}
