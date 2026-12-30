package com.nuvio.app.core.sync

import kotlinx.serialization.json.JsonObject

/** A setting this app no longer uses, carried through sync so other Nuvio apps keep it. */
internal expect object RetiredCommentsStorage {
    fun exportToSyncPayload(): JsonObject
    fun replaceFromSyncPayload(payload: JsonObject)
}
