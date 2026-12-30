package com.nuvio.app.features.debrid

import com.nuvio.app.features.addons.encodeAddonPathSegment

internal fun encodePathSegment(value: String): String =
    value.encodeAddonPathSegment()

internal fun encodeFormValue(value: String): String =
    value.encodeAddonPathSegment().replace("%20", "+")

internal fun queryString(vararg pairs: Pair<String, String?>): String =
    pairs
        .mapNotNull { (key, value) ->
            value?.let { "${encodePathSegment(key)}=${encodePathSegment(it)}" }
        }
        .joinToString("&")
