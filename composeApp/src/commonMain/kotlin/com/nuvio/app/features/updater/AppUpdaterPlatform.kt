package com.nuvio.app.features.updater

data class AppUpdateReleaseSource(
    val owner: String,
    val repo: String,
    val channelBranch: String? = null,
    val includePrereleases: Boolean = false,
    val userAgent: String,
)

expect object AppUpdaterPlatform {
    val isSupported: Boolean
    val hasSingleUpdateChannel: Boolean

    val releaseSource: AppUpdateReleaseSource

    val currentVersionName: String
}
