package com.nuvio.app.core.storage

import com.nuvio.app.features.debrid.DebridProviders
import com.nuvio.app.features.debrid.DebridSettingsRepository
import com.nuvio.app.features.mdblist.MdbListSettingsRepository
import com.nuvio.app.features.tmdb.TmdbSettingsRepository
import kotlin.test.Test
import kotlin.test.assertEquals

class LocalAccountWipeTest {
    @Test fun signingOutForgetsTheAccountsServiceKeys() {
        DebridSettingsRepository.setProviderApiKey(DebridProviders.TORBOX_ID, "old-debrid")
        TmdbSettingsRepository.setApiKey("old-tmdb")
        MdbListSettingsRepository.setApiKey("old-mdblist")

        LocalAccountDataCleaner.wipe()

        assertEquals("", DebridSettingsRepository.snapshot().apiKeyFor(DebridProviders.TORBOX_ID))
        assertEquals("", TmdbSettingsRepository.snapshot().apiKey)
        assertEquals("", MdbListSettingsRepository.snapshot().apiKey)
    }
}
