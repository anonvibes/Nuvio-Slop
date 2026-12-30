package com.nuvio.app.features.trakt

import com.nuvio.app.features.addons.RawHttpResponse

/** A numeric response header such as a page count; the name is matched ignoring case. */
internal fun RawHttpResponse.headerInt(name: String): Int? =
    headers.entries.firstOrNull { (key, _) -> key.equals(name, ignoreCase = true) }
        ?.value
        ?.substringBefore(',')
        ?.trim()
        ?.toIntOrNull()
