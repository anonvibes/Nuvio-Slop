package com.nuvio.app.core.sync

import com.nuvio.app.core.auth.AuthRepository
import com.nuvio.app.core.auth.AuthState
import com.nuvio.app.features.collection.Collection
import com.nuvio.app.features.collection.CollectionRepository
import com.nuvio.app.features.collection.CollectionStorage
import com.nuvio.app.features.library.LibraryItem
import com.nuvio.app.features.library.LibraryRepository
import com.nuvio.app.features.library.sync.LibraryDeltaEvent
import com.nuvio.app.features.library.sync.LibrarySyncAdapter
import com.nuvio.app.features.library.sync.LibrarySyncKey
import com.nuvio.app.features.player.PlayerPlaybackSnapshot
import com.nuvio.app.features.profiles.ProfileRepository
import com.nuvio.app.features.profiles.ProfileState
import com.nuvio.app.features.watched.WatchedItem
import com.nuvio.app.features.watched.WatchedRepository
import com.nuvio.app.features.watching.sync.ProgressSyncAdapter
import com.nuvio.app.features.watching.sync.ProgressSyncRecord
import com.nuvio.app.features.watching.sync.WatchedSyncAdapter
import com.nuvio.app.features.watchprogress.WatchProgressEntry
import com.nuvio.app.features.watchprogress.WatchProgressPlaybackSession
import com.nuvio.app.features.watchprogress.WatchProgressRepository
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlin.test.AfterTest
import kotlin.test.BeforeTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** Changes made while the account cannot be reached must be sent later and must not be undone. */
class OfflineSyncRetryTest {
    private val auth = privateFlow<AuthState>(AuthRepository::class.java)
    private val profiles = privateFlow<ProfileState>(ProfileRepository::class.java)
    private val loadedUser = ProfileRepository::class.java.getDeclaredField("loadedCacheForUserId")
        .apply { isAccessible = true }
    private val previousAuth = auth.value
    private val previousProfiles = profiles.value
    private val previousUser = loadedUser.get(ProfileRepository)

    @BeforeTest
    fun signIn() {
        auth.value = AuthState.Authenticated(userId = USER, email = null, isAnonymous = false)
        profiles.value = ProfileState(isLoaded = true)
        loadedUser.set(ProfileRepository, USER)
    }

    @AfterTest
    fun signOut() {
        auth.value = previousAuth
        profiles.value = previousProfiles
        loadedUser.set(ProfileRepository, previousUser)
    }

    @Test
    fun watchedUnmarkSurvivesAFailedDeleteAndServerTitlesStayLocal() = runBlocking<Unit> {
        val previous = WatchedRepository.syncAdapter
        var online = false
        val pushed = CopyOnWriteArrayList<String>()
        val deleted = CopyOnWriteArrayList<String>()
        val movie = WatchedItem(id = "tt-offline-watched", type = "movie", name = "Movie", markedAtEpochMs = 1L)
        WatchedRepository.syncAdapter = object : WatchedSyncAdapter {
            override suspend fun pull(profileId: Int, pageSize: Int) = listOf(movie)
            override suspend fun push(profileId: Int, items: kotlin.collections.Collection<WatchedItem>) {
                pushed += items.map { it.id }
            }
            override suspend fun delete(profileId: Int, items: kotlin.collections.Collection<WatchedItem>) {
                check(online) { "offline" }
                deleted += items.map { it.id }
            }
        }
        try {
            WatchedRepository.clearLocalState()
            WatchedRepository.markWatchedLocally(
                listOf(movie, movie.copy(id = "srv1:private")),
            )
            assertEquals(
                listOf(movie.markedAtEpochMs, movie.markedAtEpochMs),
                WatchedRepository.uiState.value.items
                    .filter { it.id == movie.id || it.id == "srv1:private" }
                    .map { it.markedAtEpochMs },
            )
            WatchedRepository.pushPendingToCloud(1, USER)
            assertFalse("srv1:private" in pushed)
            assertTrue(movie.id in pushed)

            WatchedRepository.unmarkWatched(movie)
            WatchedRepository.forceSnapshotRefreshFromServer(1)
            assertFalse(WatchedRepository.isWatched(movie.id, movie.type))

            online = true
            WatchedRepository.pushPendingToCloud(1, USER)
            assertTrue(movie.id in deleted)
        } finally {
            WatchedRepository.syncAdapter = previous
            WatchedRepository.clearLocalState()
        }
    }

    @Test
    fun progressRemovalSurvivesAFailedDeleteAndServerTitlesStayLocal() = runBlocking<Unit> {
        val previous = WatchProgressRepository.syncAdapter
        var online = false
        val pushed = CopyOnWriteArrayList<String>()
        val deleted = CopyOnWriteArrayList<String>()
        val id = "tt-offline-progress"
        WatchProgressRepository.syncAdapter = object : ProgressSyncAdapter {
            override suspend fun pull(profileId: Int, sinceLastWatched: Long?, limit: Int?) = listOf(
                ProgressSyncRecord(
                    contentId = id,
                    contentType = "movie",
                    videoId = id,
                    position = 600_000L,
                    duration = 6_000_000L,
                    lastWatched = 1L,
                ),
            )
            override suspend fun push(profileId: Int, entries: kotlin.collections.Collection<WatchProgressEntry>) {
                pushed += entries.map { it.parentMetaId }
            }
            override suspend fun delete(profileId: Int, entries: kotlin.collections.Collection<WatchProgressEntry>) {
                check(online) { "offline" }
                deleted += entries.map { it.parentMetaId }
            }
        }
        try {
            WatchProgressRepository.clearLocalState()
            listOf(id, "srv1:private").forEach { contentId ->
                WatchProgressRepository.upsertPlaybackProgress(
                    session = WatchProgressPlaybackSession(
                        profileId = 1,
                        contentType = "movie",
                        parentMetaId = contentId,
                        parentMetaType = "movie",
                        videoId = contentId,
                        title = "Movie",
                    ),
                    snapshot = PlayerPlaybackSnapshot(positionMs = 600_000L, durationMs = 6_000_000L),
                    syncRemote = false,
                )
            }
            WatchProgressRepository.pushPendingToCloud(1, USER)
            assertFalse("srv1:private" in pushed)
            assertTrue(id in pushed)

            WatchProgressRepository.removeProgress(id)
            WatchProgressRepository.forceSnapshotRefreshFromServer(1)
            assertFalse(WatchProgressRepository.uiState.value.entries.any { it.parentMetaId == id })

            online = true
            WatchProgressRepository.pushPendingToCloud(1, USER)
            assertTrue(id in deleted)
        } finally {
            WatchProgressRepository.syncAdapter = previous
            WatchProgressRepository.clearLocalState()
        }
    }

    @Test
    fun aLibrarySaveThatFailedToUploadIsSentAfterTheNextPull() = runBlocking<Unit> {
        val previous = LibraryRepository.syncAdapter
        var online = false
        var attempts = 0
        val pushed = CopyOnWriteArrayList<String>()
        LibraryRepository.syncAdapter = object : LibrarySyncAdapter {
            override suspend fun pullSnapshot(profileId: Int, pageSize: Int) = emptyList<LibraryItem>()
            override suspend fun getDeltaCursor(profileId: Int) = 0L
            override suspend fun pullDelta(profileId: Int, sinceEventId: Long, limit: Int) =
                emptyList<LibraryDeltaEvent>()
            override suspend fun pushItems(profileId: Int, items: kotlin.collections.Collection<LibraryItem>) {
                attempts++
                check(online) { "offline" }
                pushed += items.map { it.id }
            }
            override suspend fun deleteItems(
                profileId: Int,
                keys: kotlin.collections.Collection<LibrarySyncKey>,
            ) = Unit
        }
        try {
            LibraryRepository.save(
                LibraryItem(id = "tt-offline-library", type = "movie", name = "Movie", savedAtEpochMs = 1L),
            )
            withTimeout(5_000) { while (attempts == 0) delay(20) }

            online = true
            LibraryRepository.pullFromServer(1)
            withTimeout(5_000) { while ("tt-offline-library" !in pushed) delay(20) }
        } finally {
            LibraryRepository.syncAdapter = previous
            LibraryRepository.clearLocalState()
        }
    }

    @Test
    fun aCollectionEditIsMarkedUnsentUntilUploaded() {
        CollectionRepository.clearLocalState()
        CollectionStorage.saveUnsent(false)
        try {
            CollectionRepository.addCollection(Collection(id = "offline-collection", title = "Offline"))
            assertEquals(true, CollectionStorage.loadUnsent())
        } finally {
            CollectionRepository.removeCollection("offline-collection")
            CollectionStorage.saveUnsent(false)
            CollectionRepository.clearLocalState()
        }
    }

    @Suppress("UNCHECKED_CAST")
    private fun <T> privateFlow(owner: Class<*>): MutableStateFlow<T> =
        owner.getDeclaredField("_state").apply { isAccessible = true }.get(null) as MutableStateFlow<T>

    private companion object {
        const val USER = "offline-sync-user"
    }
}
