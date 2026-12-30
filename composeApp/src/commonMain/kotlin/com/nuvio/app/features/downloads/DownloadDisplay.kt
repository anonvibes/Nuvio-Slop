package com.nuvio.app.features.downloads

internal fun DownloadItem.posterArtwork(): String? =
    listOf(poster, background, episodeThumbnail).firstOrNull { !it.isNullOrBlank() }
