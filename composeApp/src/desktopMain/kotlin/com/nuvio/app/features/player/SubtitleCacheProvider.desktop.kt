package com.nuvio.app.features.player

import com.nuvio.app.features.player.desktop.DesktopSubtitleFileCache
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import java.io.File

/** External players are only given subtitle files, so web links are downloaded first. */
actual object SubtitleCacheProvider {
    actual suspend fun cacheForExternalPlayer(subtitles: List<SubtitleInput>): List<SubtitleInput>? = coroutineScope {
        subtitles.map { subtitle ->
            async(Dispatchers.IO) {
                if (DesktopSubtitleFileCache.isLocalPath(subtitle.url)) return@async subtitle
                runCatching { File(DesktopSubtitleFileCache.resolve(subtitle.url)) }
                    .getOrNull()
                    ?.let { subtitle.copy(url = it.toURI().toString()) }
            }
        }.awaitAll().filterNotNull().ifEmpty { null }
    }
}
