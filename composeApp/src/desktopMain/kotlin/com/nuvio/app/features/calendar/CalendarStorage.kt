package com.nuvio.app.features.calendar

import com.nuvio.app.core.storage.DesktopStorage
import com.nuvio.app.core.storage.ProfileScopedKey

/** Fetched episode schedules, kept on this computer only. Sign-out wipes it with the other stores. */
internal object CalendarStorage {
    private const val PAYLOAD_KEY = "calendar_payload"
    private val store by lazy { DesktopStorage.store("nuvio_calendar") }

    fun loadPayload(profileId: Int): String? = store.getString(ProfileScopedKey.of(PAYLOAD_KEY, profileId))

    fun savePayload(profileId: Int, payload: String) {
        store.putString(ProfileScopedKey.of(PAYLOAD_KEY, profileId), payload)
    }
}
