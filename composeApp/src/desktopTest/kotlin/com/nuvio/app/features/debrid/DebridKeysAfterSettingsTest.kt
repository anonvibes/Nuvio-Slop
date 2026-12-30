package com.nuvio.app.features.debrid

import com.nuvio.app.core.storage.DesktopStorage
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class DebridKeysAfterSettingsTest {
    @Test fun savedSwitchAndPreferredServiceSurviveKeysArrivingAfterSettings() {
        DesktopStorage.wipe()
        DebridSettingsStorage.saveEnabled(true)
        DebridSettingsStorage.savePreferredResolverProviderId(DebridProviders.PREMIUMIZE_ID)
        DebridSettingsRepository.onProfileChanged()

        DebridSettingsRepository.setProviderApiKey(DebridProviders.TORBOX_ID, "torbox")
        DebridSettingsRepository.setProviderApiKey(DebridProviders.PREMIUMIZE_ID, "premiumize")

        val settings = DebridSettingsRepository.snapshot()
        assertTrue(settings.enabled)
        assertEquals(DebridProviders.PREMIUMIZE_ID, settings.preferredResolverProviderId)
        DesktopStorage.wipe()
        DebridSettingsRepository.clearLocalState()
    }
}
