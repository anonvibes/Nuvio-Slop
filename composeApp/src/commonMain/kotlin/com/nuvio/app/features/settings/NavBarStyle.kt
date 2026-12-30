package com.nuvio.app.features.settings

enum class NavBarStyle(
    val key: String,
) {
    ADAPTIVE("adaptive"),
    EXPANDED("expanded"),
    COMPACT("compact"),
    CLASSIC("classic"),
    ;

    companion object {
        fun fromKey(key: String?): NavBarStyle =
            entries.firstOrNull { it.key.equals(key, ignoreCase = true) } ?: ADAPTIVE
    }
}
