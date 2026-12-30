package com.nuvio.app.features.addons

import com.nuvio.app.core.auth.AuthRepository
import com.nuvio.app.core.storage.DesktopStorage
import com.nuvio.app.features.profiles.ProfileRepository
import kotlinx.coroutines.runBlocking
import kotlin.test.Test
import kotlin.test.assertEquals

class GuestAddonsTest {
    @Test fun aGuestsAddonsAreReadFromThisComputer() = runBlocking {
        DesktopStorage.wipe()
        val profileId = ProfileRepository.activeProfileId
        val url = "http://127.0.0.1:1/manifest.json"
        AddonRepository.clearLocalState()
        AddonStorage.saveInstalledAddonUrls(profileId, listOf(url))
        AuthRepository.signInAnonymously()

        AddonRepository.pullFromServer(profileId)

        assertEquals(listOf(url), AddonRepository.uiState.value.addons.map { it.manifestUrl })
        assertEquals(null, AddonRepository.uiState.value.profileLoadError)
        AuthRepository.signOut()
        Unit
    }
}
