package com.nuvio.app.features.updater

import com.nuvio.app.core.build.AppVersionConfig

actual object AppUpdaterPlatform {
    actual val hasSingleUpdateChannel: Boolean = true
    actual val isSupported: Boolean = true

    actual val releaseSource: AppUpdateReleaseSource = AppUpdateReleaseSource(
        owner = "MichaelCommitsAt3AM",
        repo = "NuvioDesktopButBetter",
        channelBranch = null,
        includePrereleases = true,
        userAgent = "NuvioDesktop",
    )

    actual val currentVersionName: String = AppVersionConfig.DESKTOP_VERSION_NAME
}
