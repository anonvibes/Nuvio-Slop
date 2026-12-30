package com.nuvio.app.features.tracking

internal expect object TrackingSettingsStorage {
    fun loadPayload(): String?
    fun savePayload(payload: String)
}
