package com.nuvio.app.features.downloads

/** Bitrate choices offered for each resolution, in kbps, around what is usual for it. */
internal fun bitrateChoicesKbps(tier: StreamResolutionTier): List<Int> = when (tier) {
    StreamResolutionTier.UHD_4K -> (8..40 step 2).map { it * 1_000 } + listOf(25_000, 27_000)
    StreamResolutionTier.HD_720 -> (2..16).map { it * 500 }
    else -> (1..20).map { it * 1_000 }
}.distinct().sorted()
