package com.nuvio.app.features.shuffle

import com.nuvio.app.features.details.MetaVideo
import com.nuvio.app.features.watching.application.WatchingState
import com.nuvio.app.features.watchprogress.WatchProgressEntry

internal fun watchedShuffleEpisodes(
    contentId: String,
    contentType: String,
    videos: List<MetaVideo>,
    watchedKeys: Set<String>,
): Set<Pair<Int, Int>> = videos.mapNotNull { video ->
    val season = video.season ?: return@mapNotNull null
    val episode = video.episode ?: return@mapNotNull null
    (season to episode).takeIf {
        WatchingState.isEpisodeWatched(watchedKeys, contentType, contentId, video)
    }
}.toSet()

internal fun shuffleEpisodeProgress(
    contentId: String,
    entries: Collection<WatchProgressEntry>,
): Map<Pair<Int, Int>, WatchProgressEntry> = entries
    .filter { it.parentMetaId == contentId && it.seasonNumber != null && it.episodeNumber != null }
    .groupBy { it.seasonNumber!! to it.episodeNumber!! }
    .mapValues { (_, progress) -> progress.maxBy { it.lastUpdatedEpochMs } }

