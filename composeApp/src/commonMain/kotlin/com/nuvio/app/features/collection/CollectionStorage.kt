package com.nuvio.app.features.collection

internal expect object CollectionStorage {
    fun loadPayload(): String?
    fun savePayload(payload: String)
    /** Whether the saved collections hold a change the account has not received. */
    fun loadUnsent(): Boolean
    fun saveUnsent(unsent: Boolean)
}
