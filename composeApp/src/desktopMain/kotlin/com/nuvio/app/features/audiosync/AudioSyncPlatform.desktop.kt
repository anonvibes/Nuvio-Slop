package com.nuvio.app.features.audiosync

import com.nuvio.app.core.storage.DesktopStorage
import java.util.Locale
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

private val initialized = AtomicBoolean(false)

/** "english" -> "eng": subtitle sites also label languages by their English name. */
private val audioSyncLanguageNames: Map<String, String> by lazy {
    Locale.getISOLanguages().associateBy(
        { Locale.forLanguageTag(it).getDisplayLanguage(Locale.ENGLISH).lowercase() },
        { runCatching { Locale.forLanguageTag(it).isO3Language }.getOrDefault(it) },
    )
}

internal actual fun ensureAudioSyncInitialized() {
    if (!initialized.compareAndSet(false, true)) return
    val store = DesktopStorage.store("audio_sync_settings")
    AudioSyncSettings.installPersistence(
        load = store::getBoolean,
        save = store::putBoolean,
        loadString = store::getString,
        saveString = store::putString,
    )
    DesktopAsrModel.initialize()
}

internal actual fun startAudioSyncThread(name: String, body: () -> Unit) {
    thread(name = name, isDaemon = true, block = body)
}

internal actual fun audioSyncIso3Language(value: String, code: String): String? {
    runCatching { Locale.forLanguageTag(code).isO3Language }.getOrNull()?.takeIf { it.isNotEmpty() }?.let { return it }
    if (code.length == 3) return code
    val name = value.substringBefore('(').trim()
    return audioSyncLanguageNames[name]
        ?: audioSyncLanguageNames.entries.firstOrNull { it.key.length >= 4 && name.startsWith(it.key) }?.value
}
