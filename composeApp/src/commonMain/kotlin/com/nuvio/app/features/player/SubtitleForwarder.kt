package com.nuvio.app.features.player

import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withTimeoutOrNull

object SubtitleForwarder {

    /**
     * Fetches addon subtitles for the given content and filters them by the user's
     * preferred and secondary language. Returns null on failure or timeout for
     * graceful degradation (external player launches without subtitles).
     *
     * Note: this path does **not** trigger lazy hash computation. The caller passes
     * whatever extras are already available (from [StreamBehaviorHints]). Computing
     * the hash would add latency that is unacceptable for the external-player launch
     * flow, which is already bounded by [timeoutMs].
     */
    suspend fun fetchForExternalPlayer(
        type: String,
        videoId: String,
        preferredLanguage: String,
        secondaryLanguage: String?,
        extras: SubtitleRequestExtras? = null,
        timeoutMs: Long = 10_000L,
    ): List<SubtitleInput>? {
        return try {
            SubtitleRepository.fetchAddonSubtitles(type, videoId, extras)

            // An add-on that never answers must not cost the subtitles the others have delivered.
            withTimeoutOrNull(timeoutMs) {
                // Give the internal coroutine a chance to start and set isLoading = true
                kotlinx.coroutines.delay(50)

                // Wait for loading to complete (isLoading goes from true back to false)
                // If it's already false (fetch completed very quickly or never started), skip waiting
                if (SubtitleRepository.isLoading.value) {
                    SubtitleRepository.isLoading.first { !it }
                }
            }

            val targets = forwardedSubtitleLanguages(preferredLanguage, secondaryLanguage)
            SubtitleRepository.addonSubtitles.value
                .filter { subtitle -> targets.any { languageMatchesPreference(subtitle.language, it) } }
                .map { subtitle ->
                    SubtitleInput(
                        url = subtitle.url,
                        name = subtitle.display,
                        lang = subtitle.language,
                    )
                }
        } catch (_: Exception) {
            null
        }
    }
}

/** The languages to forward, with "Device language" turned into the device's own. */
internal fun forwardedSubtitleLanguages(preferredLanguage: String, secondaryLanguage: String?): List<String> =
    resolvePreferredSubtitleLanguageTargets(
        preferredSubtitleLanguage = preferredLanguage,
        secondaryPreferredSubtitleLanguage = secondaryLanguage,
        deviceLanguages = DeviceLanguagePreferences.preferredLanguageCodes(),
    )
