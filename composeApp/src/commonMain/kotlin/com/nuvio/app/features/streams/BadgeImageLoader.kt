package com.nuvio.app.features.streams

import coil3.ImageLoader
import coil3.PlatformContext
import com.nuvio.app.core.ui.addPlatformDecoders
import kotlin.concurrent.Volatile
import kotlinx.atomicfu.locks.SynchronizedObject
import kotlinx.atomicfu.locks.synchronized

/**
 * Separate ImageLoader for badge images without CacheControlCacheStrategy.
 * Badges should stay cached indefinitely. Animated badges (GIFs) are decoded by the platform hook.
 */
internal object BadgeImageLoader {

    private val lock = SynchronizedObject()

    @Volatile
    private var instance: ImageLoader? = null

    fun get(context: PlatformContext): ImageLoader {
        instance?.let { return it }
        synchronized(lock) {
            instance?.let { return it }
            val loader = ImageLoader.Builder(context)
                .components { addPlatformDecoders() }
                .build()
            instance = loader
            return loader
        }
    }
}
