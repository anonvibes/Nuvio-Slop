package com.nuvio.app.features.tracking

import com.nuvio.app.core.storage.DesktopStorage
import com.nuvio.app.core.storage.ProfileScopedKey

internal actual object TrackingSettingsStorage {
    // The names on disk predate the removal of Trakt; changing them would lose the saved choices.
    private val store = DesktopStorage.store("nuvio_trakt_settings")

    actual fun loadPayload(): String? =
        store.getString(ProfileScopedKey.of("trakt_settings"))

    actual fun savePayload(payload: String) {
        store.putString(ProfileScopedKey.of("trakt_settings"), payload)
    }
}
