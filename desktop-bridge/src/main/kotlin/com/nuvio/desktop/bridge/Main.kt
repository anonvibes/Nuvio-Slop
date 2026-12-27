package com.nuvio.desktop.bridge

import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.window.Window
import androidx.compose.ui.window.application
import kotlinx.coroutines.CancellationException
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/** Child process entry point. The one-time bearer secret arrives on stdin, never argv. */
fun main() {
    StartupMarks.mark("main")
    val token = System.`in`.bufferedReader().readLine()?.trim()
    require(!token.isNullOrBlank()) { "Missing bridge token on stdin" }
    // The shell persists stderr to bridge-diagnostics.log. Record stream phases,
    // never request URLs, payloads, credentials, or exception messages.
    co.touchlab.kermit.Logger.addLogWriter(object : co.touchlab.kermit.LogWriter() {
        override fun isLoggable(tag: String, severity: co.touchlab.kermit.Severity) =
            tag == "StreamsRepo" && severity >= co.touchlab.kermit.Severity.Info

        override fun log(severity: co.touchlab.kermit.Severity, message: String, tag: String, throwable: Throwable?) {
            val safe = message.replace(Regex("https?://\\S+"), "[URL redacted]")
                .replace(token, "[redacted]")
                .replace(Regex("[\\r\\n]+"), " ")
            System.err.println("[$tag] $safe")
        }
    })
    // Start the backend at once on a worker thread. Setting up the Compose application below takes
    // more than a second and used to come first; the screens only need the backend, so the two now
    // run side by side. Player windows still wait for the application (composeApplicationReady).
    val runtimeRef = java.util.concurrent.atomic.AtomicReference<DesktopBridgeRuntime?>()
    val started = CoroutineScope(Dispatchers.Default).async {
        try {
            val runtime = DesktopBridgeRuntime().also(runtimeRef::set)
            val port = runtime.start(token)
            StartupMarks.mark("ready")
            val handshake = buildJsonObject {
                put("protocol", 1)
                put("port", port)
                put("token", token)
            }
            println("NUVIO_BRIDGE_READY $handshake")
            System.out.flush()
            Runtime.getRuntime().addShutdownHook(Thread {
                runCatching { kotlinx.coroutines.runBlocking { runtime.stop() } }
            })
        } catch (failure: CancellationException) {
            throw failure
        } catch (failure: Throwable) {
            System.err.println("Nuvio bridge failed to start: ${failure.message ?: failure::class.simpleName}")
            throw failure
        }
    }
    application(exitProcessOnExit = false) {
        // Keep a Compose Desktop application scope alive for native player windows.
        // ComposeWindow.setContent from the bridge's plain AWT event loop leaves the
        // upstream player surface without its application/window lifecycle.
        Window(onCloseRequest = {}, visible = false) {}
        LaunchedEffect(token) {
            StartupMarks.mark("compose-ready")
            composeApplicationReady.complete(Unit)
            try {
                started.await()
                awaitCancellation()
            } finally {
                runtimeRef.get()?.stop()
            }
        }
    }
}

/** Completed once the Compose application exists; native player windows need it. */
internal val composeApplicationReady = CompletableDeferred<Unit>()
