package com.nuvio.app.features.player

enum class VodCacheSizeMode {
    AUTO,
    MANUAL,
}

internal object VodCacheSizing {
    const val MIN_SIZE_MB = 100
    const val MAX_SIZE_MB = 65_536
    const val DEFAULT_SIZE_MB = 500
}
