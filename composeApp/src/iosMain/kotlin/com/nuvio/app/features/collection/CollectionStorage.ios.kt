package com.nuvio.app.features.collection

import com.nuvio.app.core.storage.ProfileScopedKey
import platform.Foundation.NSUserDefaults

actual object CollectionStorage {
    private const val payloadKey = "collections_payload"

    actual fun loadPayload(): String? =
        NSUserDefaults.standardUserDefaults.stringForKey(ProfileScopedKey.of(payloadKey))

    actual fun savePayload(payload: String) {
        NSUserDefaults.standardUserDefaults.setObject(payload, forKey = ProfileScopedKey.of(payloadKey))
    }

    actual fun loadUnsent(): Boolean =
        NSUserDefaults.standardUserDefaults.boolForKey(ProfileScopedKey.of("collections_unsent"))

    actual fun saveUnsent(unsent: Boolean) {
        NSUserDefaults.standardUserDefaults.setBool(unsent, forKey = ProfileScopedKey.of("collections_unsent"))
    }
}
