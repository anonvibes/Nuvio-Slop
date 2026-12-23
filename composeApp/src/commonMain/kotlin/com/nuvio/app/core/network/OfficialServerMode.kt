package com.nuvio.app.core.network

/**
 * This build signs in to the official Nuvio service instead of the fork's own server.
 * The official service does not have the fork's server changes, so the fork-only
 * writes are switched off here: the shared TMDB settings bucket, copying the main
 * profile's settings or home layout onto another profile, the managed subtitles
 * add-on, and the default add-on for an empty signed-in profile. A profile that
 * uses the main profile's add-ons reads the main profile's list, as the official apps do.
 */
internal const val OFFICIAL_NUVIO_SERVER = true

/**
 * The home row layout is pulled from the account but never pushed back. The official
 * code this fork is built on can save a shortened or reordered layout at start-up,
 * and a push would spread that to every device.
 */
internal const val OFFICIAL_SERVER_HOME_LAYOUT_READ_ONLY = true
