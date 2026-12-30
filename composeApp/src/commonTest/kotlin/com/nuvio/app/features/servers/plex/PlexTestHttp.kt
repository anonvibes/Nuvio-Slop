package com.nuvio.app.features.servers.plex

import com.nuvio.app.features.servers.RecordingHttp

internal typealias PlexTestHttp = RecordingHttp

internal fun plexProvider(http: PlexTestHttp, now: () -> Long = { 1_000_000L }) =
    PlexProvider(http.client, now = now, clientId = { "device-1" })
