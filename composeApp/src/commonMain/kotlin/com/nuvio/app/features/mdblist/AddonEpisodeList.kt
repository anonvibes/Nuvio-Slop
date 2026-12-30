package com.nuvio.app.features.mdblist

import com.nuvio.app.features.details.MetaDetailsRepository
import com.nuvio.app.features.details.MetaVideo
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

data class EpisodeMappingEntry(
    val season: Int,
    val episode: Int,
    val title: String? = null,
    val videoId: String? = null,
)

/** A show's episodes as the add-ons number them, without specials. */
internal object AddonEpisodeList {
    private val cacheMutex = Mutex()
    private val addonEpisodesCache = mutableMapOf<String, List<EpisodeMappingEntry>>()
    // In-flight dedup: prevents multiple concurrent coroutines from fetching
    // the same show's addon episodes simultaneously.
    private val addonEpisodesInFlight = mutableMapOf<String, CompletableDeferred<List<EpisodeMappingEntry>>>()

    suspend fun get(
        contentId: String,
        contentType: String,
    ): List<EpisodeMappingEntry> {
        val cacheKey = addonEpisodesCacheKey(contentId, contentType)

        // Fast path: cache hit
        cacheMutex.withLock {
            addonEpisodesCache[cacheKey]?.let { return it }
        }

        // Dedup: if another coroutine is already fetching this show, await its result.
        val existingDeferred = cacheMutex.withLock { addonEpisodesInFlight[cacheKey] }
        if (existingDeferred != null) {
            return try { existingDeferred.await() } catch (_: Exception) { emptyList() }
        }

        // Register ourselves as the in-flight fetcher.
        val deferred = CompletableDeferred<List<EpisodeMappingEntry>>()
        val weOwn = cacheMutex.withLock {
            // Double-check: cache or another flight may have appeared while we waited.
            addonEpisodesCache[cacheKey]?.let { return it }
            if (addonEpisodesInFlight.containsKey(cacheKey)) {
                false
            } else {
                addonEpisodesInFlight[cacheKey] = deferred
                true
            }
        }
        if (!weOwn) {
            val other = cacheMutex.withLock { addonEpisodesInFlight[cacheKey] }
            return try { other?.await() ?: emptyList() } catch (_: Exception) { emptyList() }
        }

        return try {
            val addonEpisodes = fetchAddonEpisodes(contentId, contentType)
            // An empty list is usually an add-on that failed or was slow: ask again next time.
            if (addonEpisodes.isNotEmpty()) cacheMutex.withLock { addonEpisodesCache[cacheKey] = addonEpisodes }
            deferred.complete(addonEpisodes)
            addonEpisodes
        } catch (e: Exception) {
            if (e is CancellationException) throw e
            deferred.completeExceptionally(e)
            emptyList()
        } finally {
            // Whoever is waiting must get an answer, also when this lookup is cancelled.
            deferred.complete(emptyList())
            withContext(NonCancellable) { cacheMutex.withLock { addonEpisodesInFlight.remove(cacheKey) } }
        }
    }

    private suspend fun fetchAddonEpisodes(
        contentId: String,
        contentType: String,
    ): List<EpisodeMappingEntry> {
        val typeCandidates = buildList {
            val normalized = contentType.lowercase()
            if (normalized.isNotBlank()) add(normalized)
            if (normalized in listOf("series", "tv")) {
                add("series")
                add("tv")
            }
        }.distinct()
        if (typeCandidates.isEmpty()) return emptyList()

        val idCandidates = buildList {
            add(contentId)
            if (contentId.startsWith("tmdb:")) add(contentId.substringAfter(':'))
            if (contentId.startsWith("trakt:")) add(contentId.substringAfter(':'))
        }.distinct()

        for (type in typeCandidates) {
            for (candidateId in idCandidates) {
                val meta = withTimeoutOrNull(3_500L) {
                    MetaDetailsRepository.fetch(type = type, id = candidateId)
                } ?: continue
                val episodes = meta.videos.toEpisodeMappingEntries()
                if (episodes.isNotEmpty()) return episodes
            }
        }
        return emptyList()
    }

    private fun addonEpisodesCacheKey(contentId: String, contentType: String): String {
        return "${contentType.trim().lowercase()}|${contentId.trim()}"
    }

    private fun List<MetaVideo>.toEpisodeMappingEntries(): List<EpisodeMappingEntry> {
        return asSequence()
            .mapNotNull { video ->
                val season = video.season ?: return@mapNotNull null
                val episode = video.episode ?: return@mapNotNull null
                if (season <= 0) return@mapNotNull null
                EpisodeMappingEntry(
                    season = season,
                    episode = episode,
                    title = video.title.takeIf { it.isNotBlank() },
                    videoId = video.id.takeIf { it.isNotBlank() },
                )
            }
            .distinctBy { it.videoId ?: "${it.season}:${it.episode}" }
            .sortedWith(compareBy(EpisodeMappingEntry::season, EpisodeMappingEntry::episode))
            .toList()
    }
}
