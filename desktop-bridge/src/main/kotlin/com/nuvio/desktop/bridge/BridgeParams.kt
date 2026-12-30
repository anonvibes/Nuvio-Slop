package com.nuvio.desktop.bridge

import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put

/** Request parameter readers and nullable JSON writers shared by the bridge adapters. */
internal fun JsonObject.str(key: String): String = this[key]?.jsonPrimitive?.contentOrNull ?: error("$key is required")

internal fun JsonObject.optionalStr(key: String): String? = this[key]?.takeUnless { it == JsonNull }?.jsonPrimitive?.contentOrNull

internal fun JsonObject.int(key: String): Int = this[key]?.jsonPrimitive?.intOrNull ?: error("$key must be an integer")

internal fun JsonObject.optionalInt(key: String): Int? = this[key]?.takeUnless { it == JsonNull }?.jsonPrimitive?.intOrNull

internal fun JsonObjectBuilder.putNullable(key: String, value: String?) {
    put(key, value?.let(::JsonPrimitive) ?: JsonNull)
}

internal fun JsonObjectBuilder.putNullable(key: String, value: Int?) {
    put(key, value?.let(::JsonPrimitive) ?: JsonNull)
}
