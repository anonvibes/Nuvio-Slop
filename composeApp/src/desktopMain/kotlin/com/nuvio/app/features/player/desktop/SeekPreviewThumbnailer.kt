package com.nuvio.app.features.player.desktop

import co.touchlab.kermit.Logger
import java.io.File
import java.nio.file.Files
import java.util.Base64
import java.util.concurrent.ScheduledFuture
import java.util.concurrent.ScheduledThreadPoolExecutor
import java.util.concurrent.ThreadFactory
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference

/** One decoded seek-bar thumbnail; [bucketMs] is the controls page's key for it. */
internal class SeekPreviewThumbnail(val bucketMs: Long, val jpeg: ByteArray) {
    fun dataUrl(): String = "data:image/jpeg;base64," + Base64.getEncoder().encodeToString(jpeg)
}

/**
 * A headless decoder for one stream. [frame] blocks and is only called from the thumbnailer thread; [close] may be
 * called from any thread, also while [frame] runs (the running grab then ends early with [RETRY_LATER]).
 */
internal interface SeekPreviewFrameSource {
    /** Returns the frame position (ms), [UNAVAILABLE] or [RETRY_LATER]. */
    fun frame(positionMs: Long, output: File, timeoutMs: Long): Long
    fun close()

    companion object {
        const val UNAVAILABLE = -1L
        const val RETRY_LATER = -2L
    }
}

/** The bridge's second mpv (native/windows/seek_thumbnailer.h). */
internal class NativeSeekPreviewFrameSource private constructor(handle: Long) : SeekPreviewFrameSource {
    private val handle = AtomicLong(handle)

    override fun frame(positionMs: Long, output: File, timeoutMs: Long): Long {
        val current = handle.get().takeIf { it != 0L } ?: return SeekPreviewFrameSource.RETRY_LATER
        val result = NativePlayerBridge.seekThumbnailerFrame(current, positionMs, output.absolutePath, timeoutMs)
        // Closed from another thread mid-grab: the native side answers -1 or -2; neither says the stream is bad.
        return if (handle.get() == 0L && result < 0L) SeekPreviewFrameSource.RETRY_LATER else result
    }

    override fun close() {
        val current = handle.getAndSet(0L)
        if (current != 0L) NativePlayerBridge.seekThumbnailerDestroy(current)
    }

    companion object {
        /** Null when the bridge cannot open [url] for thumbnails. */
        fun open(url: String, headerLines: List<String>): SeekPreviewFrameSource? =
            runCatching { NativePlayerBridge.seekThumbnailerCreate(url, headerLines.toTypedArray()) }
                .getOrDefault(0L)
                .takeIf { it != 0L }
                ?.let(::NativeSeekPreviewFrameSource)
    }
}

/**
 * Hover-only seek-bar thumbnails: the stream is opened by the first [request] and only requested positions are
 * decoded, the latest one first (no warm-up, no prefetch; the controls page debounces and caches). The connection
 * is closed [idleReleaseMs] after the last request and on [dispose]. Gives up after [maxInitialFailures] failures
 * without a first frame.
 */
internal class SeekPreviewThumbnailer(
    private val openSource: () -> SeekPreviewFrameSource?,
    private val onThumbnail: (SeekPreviewThumbnail) -> Unit,
    private val onUnavailable: () -> Unit,
    private val idleReleaseMs: Long = 20_000L,
    private val frameTimeoutMs: Long = 15_000L,
    private val maxInitialFailures: Int = 3,
) {
    private val log = Logger.withTag("SeekPreviewThumbs")
    private val executor = ScheduledThreadPoolExecutor(
        1,
        ThreadFactory { task ->
            Thread(task, "nuvio-seek-thumbnails").apply {
                isDaemon = true
                priority = Thread.MIN_PRIORITY
            }
        },
    ).apply {
        executeExistingDelayedTasksAfterShutdownPolicy = false
        removeOnCancelPolicy = true
    }

    // Any thread.
    private val source = AtomicReference<SeekPreviewFrameSource?>(null)
    private val wanted = AtomicLong(NONE)
    private val decodeQueued = AtomicBoolean(false)

    @Volatile
    private var disposed = false

    // Thumbnailer thread only.
    private var workDirectory: File? = null
    private var releaseTask: ScheduledFuture<*>? = null
    private var hasSucceeded = false
    private var failures = 0
    private var unavailable = false

    fun request(positionMs: Long) {
        if (disposed) return
        wanted.set(positionMs.coerceAtLeast(0L))
        if (decodeQueued.compareAndSet(false, true)) {
            runCatching { executor.execute { decodeWanted() } }
        }
    }

    /** The pointer left the timeline: drop a position that has not started decoding. */
    fun cancelRequest() {
        wanted.set(NONE)
    }

    fun dispose() {
        if (disposed) return
        disposed = true
        wanted.set(NONE)
        // Closing waits for a grab in flight, so never on the caller's thread.
        source.getAndSet(null)?.let { active ->
            Thread({ runCatching { active.close() } }, "nuvio-seek-thumbnails-close").apply {
                isDaemon = true
                start()
            }
        }
        runCatching {
            executor.execute {
                closeSource()
                workDirectory?.let { directory -> runCatching { directory.deleteRecursively() } }
            }
        }
        executor.shutdown()
    }

    private fun decodeWanted() {
        decodeQueued.set(false)
        val position = wanted.getAndSet(NONE)
        if (position == NONE || disposed || unavailable) return
        releaseTask?.cancel(false)
        runCatching { decode(position) }.onFailure { error -> log.w(error) { "thumbnail task failed" } }
        if (!disposed && source.get() != null) {
            releaseTask = runCatching {
                executor.schedule(Runnable { closeSource() }, idleReleaseMs, TimeUnit.MILLISECONDS)
            }.getOrNull()
        }
    }

    private fun decode(positionMs: Long) {
        val active = source.get() ?: openSource()?.also { source.set(it) }
        if (active == null) {
            markUnavailable("could not open the stream")
            return
        }
        // dispose() may have run while opening: it saw no source, so close it here.
        if (disposed) {
            closeSource()
            return
        }
        val directory = workDirectory
            ?: Files.createTempDirectory("nuvio-seek-thumbs").toFile().also { workDirectory = it }
        val output = File(directory, "frame.jpg")
        val result = active.frame(positionMs, output, frameTimeoutMs)
        val jpeg = if (result >= 0L && output.isFile) output.readBytes() else null
        output.delete()
        if (disposed) return
        if (jpeg == null || jpeg.isEmpty()) {
            if (result != SeekPreviewFrameSource.RETRY_LATER && !hasSucceeded) {
                failures += 1
                if (failures >= maxInitialFailures) markUnavailable("no frame after $failures attempts")
            }
            return
        }
        hasSucceeded = true
        onThumbnail(SeekPreviewThumbnail(bucketMs = positionMs, jpeg = jpeg))
    }

    private fun markUnavailable(reason: String) {
        unavailable = true
        log.i { "seek thumbnails unavailable: $reason" }
        closeSource()
        onUnavailable()
    }

    private fun closeSource() {
        source.getAndSet(null)?.let { active -> runCatching { active.close() } }
    }

    private companion object {
        const val NONE = -1L
    }
}
