package com.nuvio.app.core.sync

import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.floatOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put

private const val TYPE_KEY = "type"
private const val VALUE_KEY = "value"
private const val TYPE_STRING = "string"
private const val TYPE_BOOLEAN = "boolean"
private const val TYPE_INT = "int"
private const val TYPE_FLOAT = "float"
private const val TYPE_STRING_SET = "string_set"

internal fun encodeSyncString(value: String): JsonObject = buildJsonObject {
    put(TYPE_KEY, TYPE_STRING)
    put(VALUE_KEY, value)
}

internal fun encodeSyncBoolean(value: Boolean): JsonObject = buildJsonObject {
    put(TYPE_KEY, TYPE_BOOLEAN)
    put(VALUE_KEY, value)
}

internal fun encodeSyncInt(value: Int): JsonObject = buildJsonObject {
    put(TYPE_KEY, TYPE_INT)
    put(VALUE_KEY, value)
}

internal fun encodeSyncFloat(value: Float): JsonObject = buildJsonObject {
    put(TYPE_KEY, TYPE_FLOAT)
    put(VALUE_KEY, value)
}

internal fun encodeSyncStringSet(values: Set<String>): JsonObject = buildJsonObject {
    put(TYPE_KEY, TYPE_STRING_SET)
    put(VALUE_KEY, JsonArray(values.sorted().map(::JsonPrimitive)))
}

private fun JsonObject.syncValue(key: String, type: String): JsonElement? =
    get(key)
        ?.jsonObject
        ?.takeIf { it[TYPE_KEY]?.jsonPrimitive?.contentOrNull == type }
        ?.get(VALUE_KEY)

internal fun JsonObject.decodeSyncString(key: String): String? =
    syncValue(key, TYPE_STRING)?.jsonPrimitive?.contentOrNull

internal fun JsonObject.decodeSyncBoolean(key: String): Boolean? =
    syncValue(key, TYPE_BOOLEAN)?.jsonPrimitive?.booleanOrNull

internal fun JsonObject.decodeSyncInt(key: String): Int? =
    syncValue(key, TYPE_INT)?.jsonPrimitive?.intOrNull

internal fun JsonObject.decodeSyncFloat(key: String): Float? =
    syncValue(key, TYPE_FLOAT)?.jsonPrimitive?.floatOrNull

internal fun JsonObject.decodeSyncStringSet(key: String): Set<String>? =
    syncValue(key, TYPE_STRING_SET)
        ?.jsonArray
        ?.mapNotNull { it.jsonPrimitive.contentOrNull?.trim() }
        ?.filter(String::isNotBlank)
        ?.toSet()
