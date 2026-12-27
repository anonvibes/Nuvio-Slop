package com.nuvio.desktop.bridge

/**
 * One line per startup step in bridge-diagnostics.log, with the time since the
 * Java process started, so a slow launch shows which step took the time.
 * Names only: never URLs, account data or messages.
 */
internal object StartupMarks {
    private val processStart: Long = runCatching {
        ProcessHandle.current().info().startInstant().map { it.toEpochMilli() }.orElse(null)
    }.getOrNull() ?: System.currentTimeMillis()
    private val seen = java.util.concurrent.ConcurrentHashMap.newKeySet<String>()

    fun mark(name: String) {
        System.err.println("[startup-mark] $name +${System.currentTimeMillis() - processStart}ms")
    }

    /** Marks a step only the first time it happens in this process. */
    fun once(name: String) {
        if (seen.add(name)) mark(name)
    }
}
