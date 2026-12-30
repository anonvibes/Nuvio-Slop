package com.nuvio.app.features.player

import com.nuvio.app.features.addons.AddonResource
import com.nuvio.app.features.addons.ManagedAddon
import com.nuvio.app.features.addons.enabledAddons

internal fun buildAddonSubtitleFetchKey(
    addons: List<ManagedAddon>,
    type: String?,
    videoId: String?,
): String? {
    val normalizedType = type?.takeIf { it.isNotBlank() } ?: return null
    val normalizedVideoId = videoId?.takeIf { it.isNotBlank() } ?: return null
    val compatibleSubtitleAddons = addons.enabledAddons().mapNotNull { addon ->
        val manifest = addon.manifest ?: return@mapNotNull null
        val supportsSubtitles = manifest.resources.any { resource ->
            resource.isCompatibleSubtitleResource(
                type = normalizedType,
                videoId = normalizedVideoId,
            )
        }
        if (!supportsSubtitles) return@mapNotNull null
        "${manifest.id}:${manifest.transportUrl}"
    }

    if (compatibleSubtitleAddons.isEmpty()) return null
    return buildString {
        append(normalizedType)
        append('|')
        append(normalizedVideoId)
        append('|')
        append(compatibleSubtitleAddons.sorted().joinToString("|"))
    }
}

internal fun AddonResource.isCompatibleSubtitleResource(type: String, videoId: String): Boolean {
    val isSubtitleResource = name.equals("subtitles", ignoreCase = true) ||
        name.equals("subtitle", ignoreCase = true)
    if (!isSubtitleResource) return false

    val requestType = if (type.equals("tv", ignoreCase = true)) "series" else type
    val typeMatches = types.isEmpty() || types.any { it.equals(requestType, ignoreCase = true) }
    if (!typeMatches) return false

    return idPrefixes.isEmpty() || idPrefixes.any { prefix -> videoId.startsWith(prefix) }
}

internal enum class SubtitleAutoSelectionMode {
    FORCED_ONLY,
    NORMAL_ONLY,
}

internal data class SubtitleAutoSelectionPlan(
    val targets: List<String>,
    val mode: SubtitleAutoSelectionMode,
)

internal fun resolveSubtitleAutoSelectionPlan(
    selectedAudioTrack: AudioTrack?,
    preferredAudioTargets: List<String>,
    preferredSubtitleTargets: List<String>,
    useForcedSubtitles: Boolean,
): SubtitleAutoSelectionPlan? {
    if (useForcedSubtitles && selectedAudioTrack == null) return null

    val subtitleTargets = preferredSubtitleTargets
        .map { target -> SubtitleLanguageMatching.normalizeLanguageCode(target) }
        .filter { target ->
            target.isNotBlank() &&
                target != SubtitleLanguageOption.NONE &&
                target != SubtitleLanguageOption.FORCED &&
                target != AudioLanguageOption.DEFAULT
        }
        .distinct()
    val primarySubtitleTarget = subtitleTargets.firstOrNull()
    val forcedTarget = when {
        !useForcedSubtitles -> null
        primarySubtitleTarget != null &&
            selectedAudioTrack != null &&
            audioMatchesSubtitleTargetForForced(selectedAudioTrack, primarySubtitleTarget) ->
            primarySubtitleTarget
        primarySubtitleTarget == null &&
            selectedAudioTrack != null &&
            preferredAudioTargets.any { target ->
                audioTrackMatchesLanguage(selectedAudioTrack, target)
            } -> selectedAudioLanguageTarget(selectedAudioTrack)
        else -> null
    }

    return SubtitleAutoSelectionPlan(
        targets = forcedTarget?.let(::listOf) ?: subtitleTargets,
        mode = if (forcedTarget != null) {
            SubtitleAutoSelectionMode.FORCED_ONLY
        } else {
            SubtitleAutoSelectionMode.NORMAL_ONLY
        },
    )
}

internal fun audioMatchesSubtitleTargetForForced(
    audioTrack: AudioTrack,
    target: String,
): Boolean {
    if (audioTrackMatchesLanguage(audioTrack, target)) return true

    val normalizedTarget = SubtitleLanguageMatching.normalizeLanguageCode(target)
    val baseTarget = normalizedTarget.substringBefore('-')
    if (baseTarget == normalizedTarget) return false

    val audioVariant = SubtitleLanguageMatching.detectTrackLanguageVariant(
        language = audioTrack.language,
        name = audioTrack.label,
        trackId = audioTrack.id,
    )
    return audioVariant == baseTarget || audioVariant == normalizedTarget
}

internal fun findPreferredSubtitleTrackIndex(
    tracks: List<SubtitleTrack>,
    targets: List<String>,
    mode: SubtitleAutoSelectionMode,
    selectedAudioTrack: AudioTrack? = null,
): Int {
    for ((targetPosition, target) in targets.withIndex()) {
        if (mode == SubtitleAutoSelectionMode.FORCED_ONLY) {
            val forcedIndex = findBestForcedSubtitleTrackIndex(
                tracks = tracks,
                target = target,
                selectedAudioTrack = selectedAudioTrack,
            )
            if (forcedIndex >= 0) return forcedIndex
            if (targetPosition == 0) return -1
            continue
        }

        val normalizedTarget = SubtitleLanguageMatching.normalizeLanguageCode(target)
        val candidateIndexes = tracks.indices.filter { index ->
            val track = tracks[index]
            !track.isForced && subtitleTrackMatchesLanguage(track, target)
        }
        if (candidateIndexes.isEmpty()) {
            if (normalizedTarget == "pt-br") {
                val brazilianFromGenericPt = findRegionalInGenericTracks(
                    tracks, "pt", SubtitleLanguageMatching.BRAZILIAN_TAGS, SubtitleLanguageMatching.EUROPEAN_PT_TAGS,
                )
                if (brazilianFromGenericPt >= 0) return brazilianFromGenericPt
                if (targetPosition == 0) return -1
            }
            if (normalizedTarget == "es-419") {
                val latinoFromGenericEs = findRegionalInGenericTracks(
                    tracks, "es", SubtitleLanguageMatching.LATINO_TAGS, SubtitleLanguageMatching.CASTILIAN_TAGS,
                )
                if (latinoFromGenericEs >= 0) return latinoFromGenericEs
                if (targetPosition == 0) return -1
            }
            continue
        }

        if (candidateIndexes.size == 1) {
            if (normalizedTarget == "pt" || normalizedTarget == "es") {
                val track = tracks[candidateIndexes.first()]
                val variant = SubtitleLanguageMatching.detectTrackLanguageVariant(
                    language = track.language,
                    name = track.label,
                    trackId = track.id,
                )
                if (variant != normalizedTarget && variant != track.language?.lowercase()) {
                    continue
                }
            }
            return candidateIndexes.first()
        }

        when (normalizedTarget) {
            "pt-br" -> return breakRegionalSubtitleTie(
                tracks, candidateIndexes,
                wanted = SubtitleLanguageMatching.BRAZILIAN_TAGS,
                other = SubtitleLanguageMatching.EUROPEAN_PT_TAGS,
                avoidOther = false,
            )
            "pt" -> return breakRegionalSubtitleTie(
                tracks, candidateIndexes,
                wanted = SubtitleLanguageMatching.EUROPEAN_PT_TAGS,
                other = SubtitleLanguageMatching.BRAZILIAN_TAGS,
                avoidOther = true,
            )
            "es-419" -> return breakRegionalSubtitleTie(
                tracks, candidateIndexes,
                wanted = SubtitleLanguageMatching.LATINO_TAGS,
                other = SubtitleLanguageMatching.CASTILIAN_TAGS,
                avoidOther = false,
            )
            "es" -> return breakRegionalSubtitleTie(
                tracks, candidateIndexes,
                wanted = SubtitleLanguageMatching.CASTILIAN_TAGS,
                other = SubtitleLanguageMatching.LATINO_TAGS,
                avoidOther = true,
            )
        }
        return candidateIndexes.first()
    }
    return -1
}

internal fun findBestForcedSubtitleTrackIndex(
    tracks: List<SubtitleTrack>,
    target: String,
    selectedAudioTrack: AudioTrack?,
): Int {
    val directMatch = tracks.indexOfFirst { track ->
        track.isForced &&
            subtitleTrackMatchesLanguage(track, target) &&
            selectedAudioTrack != null &&
            subtitleTrackMatchesSelectedAudioLanguage(track, selectedAudioTrack)
    }
    if (directMatch >= 0) return directMatch

    val normalizedTarget = SubtitleLanguageMatching.normalizeLanguageCode(target)
    if (normalizedTarget == "pt-br" || normalizedTarget == "es-419") {
        return tracks.indexOfFirst { track ->
            track.isForced &&
                selectedAudioTrack != null &&
                subtitleTrackMatchesSelectedAudioLanguage(track, selectedAudioTrack) &&
                SubtitleLanguageMatching.detectTrackLanguageVariant(
                    language = track.language,
                    name = track.label,
                    trackId = track.id,
                ) == normalizedTarget
        }
    }
    return -1
}

internal fun subtitleTrackMatchesLanguage(track: SubtitleTrack, target: String): Boolean {
    return SubtitleLanguageMatching.trackMatchesLanguage(
        name = track.label,
        language = track.language,
        trackId = track.id,
        target = target,
    )
}

internal fun audioTrackMatchesLanguage(track: AudioTrack, target: String): Boolean {
    return SubtitleLanguageMatching.trackMatchesLanguage(
        name = track.label,
        language = track.language,
        trackId = track.id,
        target = target,
    )
}

internal fun selectedAudioLanguageTarget(track: AudioTrack): String? {
    track.language
        ?.takeIf { it.isNotBlank() && !it.equals("und", ignoreCase = true) }
        ?.let { return it }

    val haystack = listOf(track.label, track.id).joinToString(" ").lowercase()
    return AvailableLanguageOptions.firstOrNull { language ->
        val code = language.code.lowercase()
        val name = SubtitleLanguageMatching.languageCodeToName(language.code)
        SubtitleLanguageMatching.languageCodeAppearsInHaystack(haystack, code) ||
            (name.isNotBlank() && haystack.contains(name))
    }?.code
}

internal fun subtitleTrackMatchesSelectedAudioLanguage(
    track: SubtitleTrack,
    selectedAudioTrack: AudioTrack,
): Boolean {
    selectedAudioLanguageTarget(selectedAudioTrack)?.let { audioLanguage ->
        if (subtitleTrackMatchesLanguage(track, audioLanguage)) return true
    }

    return audioNamesLanguage(selectedAudioTrack, track.language)
}

private fun audioNamesLanguage(audioTrack: AudioTrack, subtitleLanguage: String?): Boolean {
    val subtitleLanguageName = subtitleLanguage
        ?.takeIf { it.isNotBlank() && !it.equals("und", ignoreCase = true) }
        ?.let { SubtitleLanguageMatching.languageCodeToName(it) }
    val audioHaystack = listOfNotNull(
        audioTrack.label,
        audioTrack.language,
        audioTrack.id,
    ).joinToString(" ").lowercase()
    return !subtitleLanguageName.isNullOrBlank() && audioHaystack.contains(subtitleLanguageName)
}

internal fun addonSubtitleIsForced(subtitle: AddonSubtitle): Boolean {
    return listOfNotNull(subtitle.id, subtitle.url, subtitle.addonName)
        .any { value -> value.contains("forced", ignoreCase = true) }
}

internal fun addonSubtitleMatchesLanguage(subtitle: AddonSubtitle, target: String): Boolean {
    if (SubtitleLanguageMatching.matchesLanguageCode(subtitle.language, target)) return true
    val normalizedTarget = SubtitleLanguageMatching.normalizeLanguageCode(target)
    val targetName = SubtitleLanguageMatching.languageCodeToName(target)
    val haystack = listOfNotNull(subtitle.language, subtitle.id, subtitle.url, subtitle.addonName)
        .joinToString(" ")
        .lowercase()
    return SubtitleLanguageMatching.languageCodeAppearsInHaystack(haystack, normalizedTarget) ||
        (targetName.isNotBlank() && haystack.contains(targetName))
}

internal fun addonSubtitleMatchesSelectedAudioLanguage(
    subtitle: AddonSubtitle,
    selectedAudioTrack: AudioTrack,
): Boolean {
    selectedAudioLanguageTarget(selectedAudioTrack)?.let { audioLanguage ->
        if (addonSubtitleMatchesLanguage(subtitle, audioLanguage)) return true
    }

    return audioNamesLanguage(selectedAudioTrack, subtitle.language)
}

/** The first regular track tagged only plain [base] whose name says it is the [wanted] regional variant. */
private fun findRegionalInGenericTracks(
    tracks: List<SubtitleTrack>,
    base: String,
    wanted: List<String>,
    other: List<String>,
): Int {
    val generic = tracks.indices.filter { index ->
        if (tracks[index].isForced) return@filter false
        val trackLanguage = tracks[index].language ?: return@filter false
        SubtitleLanguageMatching.normalizeLanguageCode(trackLanguage) == base
    }
    return generic.firstOrNull { subtitleHasAnyTag(tracks[it], wanted) && !subtitleHasAnyTag(tracks[it], other) }
        ?: generic.firstOrNull { subtitleHasAnyTag(tracks[it], wanted) }
        ?: -1
}

/** [avoidOther]: with no [wanted] track, take one that is not tagged [other] (plain "pt" and "es"). */
private fun breakRegionalSubtitleTie(
    tracks: List<SubtitleTrack>,
    candidateIndexes: List<Int>,
    wanted: List<String>,
    other: List<String>,
    avoidOther: Boolean,
): Int =
    candidateIndexes.firstOrNull { subtitleHasAnyTag(tracks[it], wanted) && !subtitleHasAnyTag(tracks[it], other) }
        ?: candidateIndexes.firstOrNull { subtitleHasAnyTag(tracks[it], wanted) }
        ?: (if (avoidOther) candidateIndexes.firstOrNull { !subtitleHasAnyTag(tracks[it], other) } else null)
        ?: candidateIndexes.first()

private fun subtitleHasAnyTag(track: SubtitleTrack, tags: List<String>): Boolean {
    return SubtitleLanguageMatching.subtitleHasAnyTag(
        name = track.label,
        language = track.language,
        trackId = track.id,
        tags = tags,
    )
}

internal fun filterAddonSubtitlesForSettings(
    subtitles: List<AddonSubtitle>,
    settings: PlayerSettingsUiState,
): List<AddonSubtitle> {
    if (!settings.subtitleStyle.showOnlyPreferredLanguages) return subtitles

    val targets = preferredSubtitleTargetsForSettings(settings)
    if (targets.isEmpty()) return subtitles

    return subtitles.filter { subtitle ->
        subtitleLanguageKey(subtitle.language) == SubtitleUnknownLanguageKey ||
            targets.any { target ->
                SubtitleLanguageMatching.matchesLanguageCode(subtitle.language, target)
            }
    }
}

internal fun preferredSubtitleTargetsForSettings(settings: PlayerSettingsUiState): List<String> =
    preferredSubtitleTargets(
        preferredSubtitleLanguage = settings.preferredSubtitleLanguage,
        secondaryPreferredSubtitleLanguage = settings.secondaryPreferredSubtitleLanguage,
    )

internal fun preferredSubtitleTargets(
    preferredSubtitleLanguage: String,
    secondaryPreferredSubtitleLanguage: String?,
): List<String> =
    resolvePreferredSubtitleLanguageTargets(
        preferredSubtitleLanguage = preferredSubtitleLanguage,
        secondaryPreferredSubtitleLanguage = secondaryPreferredSubtitleLanguage,
        deviceLanguages = DeviceLanguagePreferences.preferredLanguageCodes(),
    ).filterNot { it == SubtitleLanguageOption.FORCED }

internal fun hasPreferredSubtitleLanguage(
    preferredSubtitleLanguage: String,
    secondaryPreferredSubtitleLanguage: String?,
): Boolean = preferredSubtitleTargets(preferredSubtitleLanguage, secondaryPreferredSubtitleLanguage).isNotEmpty()

// Players report ISO 639-2 tags such as "cze" or "slo"; preferences are stored as ISO 639-1.
internal fun findPreferredAudioTrackIndex(
    tracks: List<AudioTrack>,
    languages: List<String>,
): Int {
    for (language in languages) {
        val index = tracks.indexOfFirst { languageMatchesPreference(it.language, language) }
        if (index >= 0) return index
        val byLabel = tracks.indexOfFirst {
            normalizeLanguageCode(it.language) == null && audioTrackMatchesLanguage(it, language)
        }
        if (byLabel >= 0) return byLabel
    }
    return -1
}

internal fun findPersistedAudioTrackIndex(
    tracks: List<AudioTrack>,
    preference: PersistedPlayerTrackPreference,
): Int {
    val targetId = preference.audioTrackId?.trim()?.lowercase()?.takeIf { it.isNotBlank() }
    val targetName = preference.audioName?.trim()?.lowercase()?.takeIf { it.isNotBlank() }
    val targetLanguage = normalizeLanguageCode(preference.audioLanguage)
    val strictCandidates = tracks.filter {
        targetLanguage == null || normalizeLanguageCode(it.language) == targetLanguage
    }
    if (targetId != null) {
        strictCandidates.firstOrNull {
            it.id.trim().lowercase() == targetId &&
                (targetName == null || it.label.trim().lowercase().contains(targetName))
        }?.let { return it.index }
    }
    if (targetName != null) {
        strictCandidates.firstOrNull { it.label.trim().lowercase() == targetName }
            ?.let { return it.index }
        strictCandidates.firstOrNull { it.label.trim().lowercase().contains(targetName) }
            ?.let { return it.index }
    }
    if (targetLanguage == null) return -1
    val languageCandidates = tracks.filter { languageMatchesPreference(it.language, targetLanguage) }
    val targetVariant = SubtitleLanguageMatching.detectTrackLanguageVariant(
        language = preference.audioLanguage,
        name = preference.audioName,
        trackId = preference.audioTrackId,
    )
    return languageCandidates.firstOrNull {
        SubtitleLanguageMatching.detectTrackLanguageVariant(
            language = it.language,
            name = it.label,
            trackId = it.id,
        ) == targetVariant
    }?.index ?: languageCandidates.firstOrNull()?.index ?: -1
}

internal fun findPersistedAddonSubtitle(
    subtitles: List<AddonSubtitle>,
    preference: PersistedPlayerTrackPreference,
): AddonSubtitle? {
    preference.addonSubtitleUrl?.takeIf { it.isNotBlank() }?.let { url ->
        subtitles.firstOrNull { it.url == url }?.let { return it }
    }
    // URLs usually change between episodes, but an addon may keep its ids stable: when it
    // offers several subtitles in one language, the id tells the one the user picked.
    preference.addonSubtitleId?.takeIf { it.isNotBlank() }?.let { id ->
        subtitles.firstOrNull { subtitle ->
            subtitle.id == id && (
                preference.addonSubtitleAddonName.isNullOrBlank() ||
                    subtitle.addonName.equals(preference.addonSubtitleAddonName, ignoreCase = true)
                )
        }?.let { return it }
    }
    val language = preference.subtitleLanguage?.takeIf { it.isNotBlank() } ?: return null
    val candidates = subtitles.filter { addonSubtitleMatchesLanguage(it, language) }
    val providerCandidates = preference.addonSubtitleAddonName?.takeIf { it.isNotBlank() }?.let { name ->
        candidates.filter { it.addonName.equals(name, ignoreCase = true) }
    }.orEmpty()
    val preferredCandidates = providerCandidates.ifEmpty { candidates }
    return preferredCandidates.firstOrNull {
        it.display.equals(preference.subtitleName, ignoreCase = true)
    } ?: preferredCandidates.firstOrNull()
}

internal fun findPersistedSubtitleTrackIndex(
    tracks: List<SubtitleTrack>,
    preference: PersistedPlayerTrackPreference,
): Int {
    // Older desktop builds saved no forced flag; the name still says it (e.g. "English-FORCED-PGS").
    val wantsForced = preference.subtitleIsForced ?: inferForcedSubtitleTrack(
        label = preference.subtitleName,
        language = preference.subtitleLanguage,
        trackId = null,
    )
    // Track ids are positional (mpv "3"), so the same id can be another track in a later episode.
    val savedLanguage = preference.subtitleLanguage?.takeIf { it.isNotBlank() }
    preference.subtitleTrackId?.takeIf { it.isNotBlank() }?.let { trackId ->
        tracks.firstOrNull { track ->
            track.id == trackId &&
                (!wantsForced || track.isForced) &&
                (savedLanguage == null || track.language.isNullOrBlank() ||
                    SubtitleLanguageMatching.matchesLanguageCode(track.language, savedLanguage))
        }?.let { return it.index }
    }

    val languageCandidates = preference.subtitleLanguage?.takeIf { it.isNotBlank() }?.let { language ->
        tracks.indices.filter { index ->
            SubtitleLanguageMatching.matchesLanguageCode(tracks[index].language, language) ||
                subtitleTrackMatchesLanguage(tracks[index], language)
        }
    }.orEmpty()
    val forcedFiltered = if (wantsForced) {
        languageCandidates.filter { index -> tracks[index].isForced }
    } else {
        languageCandidates
    }
    if (forcedFiltered.size == 1) return tracks[forcedFiltered.first()].index
    if (forcedFiltered.size > 1) {
        val targetVariant = SubtitleLanguageMatching.detectTrackLanguageVariant(
            language = preference.subtitleLanguage,
            name = preference.subtitleName,
            trackId = preference.subtitleTrackId,
        )
        val variantMatch = forcedFiltered.firstOrNull { index ->
            SubtitleLanguageMatching.detectTrackLanguageVariant(
                language = tracks[index].language,
                name = tracks[index].label,
                trackId = tracks[index].id,
            ) == targetVariant
        }
        return tracks[variantMatch ?: forcedFiltered.first()].index
    }

    preference.subtitleName?.takeIf { it.isNotBlank() }?.let { name ->
        val nameMatches = tracks.filter { it.label.equals(name, ignoreCase = true) }
        val forcedNameMatches = if (wantsForced) {
            nameMatches.filter { it.isForced }
        } else {
            nameMatches
        }
        forcedNameMatches.firstOrNull()?.let { return it.index }
    }
    return -1
}

internal fun persistedAddonSubtitleUrlForItem(
    preference: PersistedPlayerTrackPreference,
    itemId: String,
): String? {
    if (preference.subtitleType != PersistedSubtitleSelectionType.ADDON) return null
    val currentItemId = itemId.trim().takeIf { it.isNotBlank() } ?: return null
    val storedItemId = preference.addonSubtitleItemId?.trim()?.takeIf { it.isNotBlank() } ?: return null
    if (storedItemId != currentItemId) return null
    return preference.addonSubtitleUrl?.trim()?.takeIf { it.isNotBlank() }
}
