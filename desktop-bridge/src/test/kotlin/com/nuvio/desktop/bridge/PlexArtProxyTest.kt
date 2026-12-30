package com.nuvio.desktop.bridge

import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class PlexArtProxyTest {
    private val proxy = PlexArtProxy(4321)

    @Test
    fun screensGetALocalAddressForPlexPicturesAndSendThePlainLinkBack() {
        val plex = "http://192.168.1.20:32400/photo/:/transcode?width=400&url=%2Fa%2Fthumb#nuvio-plex=c1"
        val original = buildJsonObject {
            put("poster", plex)
            put("background", "https://image.tmdb.org/a.jpg")
            put("year", 2001)
            put("more", JsonArray(listOf(JsonPrimitive(plex))))
        }

        val shown = proxy.forScreens(original) as kotlinx.serialization.json.JsonObject

        assertTrue(shown.getValue("poster").jsonPrimitive.content.startsWith("http://127.0.0.1:4321/plex-art?key="))
        assertEquals(original.getValue("background"), shown.getValue("background"))
        assertEquals(original, proxy.fromScreens(shown))
    }
}
