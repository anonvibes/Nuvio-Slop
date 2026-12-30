package com.nuvio.app.features.settings

enum class DesktopNavigationLayout {
    Sidebar,
    TopBar,
    ;

    companion object {
        val Default = TopBar

        fun fromName(name: String?): DesktopNavigationLayout =
            entries.firstOrNull { it.name.equals(name, ignoreCase = true) } ?: Default
    }
}
