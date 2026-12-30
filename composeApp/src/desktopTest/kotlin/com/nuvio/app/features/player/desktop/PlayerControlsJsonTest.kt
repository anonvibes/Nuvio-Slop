package com.nuvio.app.features.player.desktop

import com.nuvio.app.features.player.ParentalWarning
import com.nuvio.app.features.player.PlayerControlEpisodeItem
import com.nuvio.app.features.player.PlayerControlFilterItem
import com.nuvio.app.features.player.PlayerControlSeasonItem
import com.nuvio.app.features.player.PlayerControlSourceItem
import com.nuvio.app.features.player.PlayerControlSubtitleFont
import com.nuvio.app.features.player.PlayerControlSubtitleLanguageItem
import com.nuvio.app.features.player.PlayerControlSubtitleOptionItem
import com.nuvio.app.features.player.PlayerControlsState
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import kotlin.test.Test
import kotlin.test.assertTrue

class PlayerControlsJsonTest {
    // The player screen is handed this text as is. One stray comma leaves it on "building player".
    @Test
    fun controlsStateIsValidJson() {
        listOf(
            PlayerControlsState(),
            PlayerControlsState(
                parentalWarnings = List(2) { ParentalWarning("a", "b") },
                sourceFilters = List(2) { PlayerControlFilterItem() },
                sourceItems = List(2) { PlayerControlSourceItem() },
                episodeItems = List(2) { PlayerControlEpisodeItem() },
                episodeSeasons = List(2) { PlayerControlSeasonItem() },
                subtitleFonts = List(2) { PlayerControlSubtitleFont("a", "b") },
                subtitleLanguageItems = List(2) { PlayerControlSubtitleLanguageItem() },
                subtitleOptionItems = List(2) { PlayerControlSubtitleOptionItem() },
            ),
        ).forEach { state ->
            val text = state.toControlsJson(isFullscreen = false, onImageReady = {})
            // The parser used here forgives a doubled comma; the screen's does not.
            assertTrue(Regex("[,{\\[]\\s*,|,\\s*[}\\]]").find(text) == null, text)
            Json.parseToJsonElement(text).jsonObject
        }
    }
}
