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

    @Test
    fun screensGetALocalAddressForCatalogProfileBackgrounds() {
        val original = buildJsonObject { put("url", "nuvio-profile-background:3:aurora") }

        val shown = proxy.forScreens(original) as kotlinx.serialization.json.JsonObject

        assertTrue(shown.getValue("url").jsonPrimitive.content.startsWith("http://127.0.0.1:4321/profile-background?key="))
        assertEquals(original, proxy.fromScreens(shown))
    }

    @Test
    fun screensGetALocalAddressForExpiredSiloPicturesOnly() {
        val expired = "https://silo.example/a.jpg?exp=1#nuvio-silo=c1.movie-1.poster"
        val current = "https://silo.example/b.jpg?exp=99999999999#nuvio-silo=c1.movie-2.poster"
        val original = buildJsonObject {
            put("poster", expired)
            put("background", current)
        }

        val shown = proxy.forScreens(original) as kotlinx.serialization.json.JsonObject

        assertTrue(shown.getValue("poster").jsonPrimitive.content.startsWith("http://127.0.0.1:4321/silo-art?key="))
        assertEquals(original.getValue("background"), shown.getValue("background"))
        assertEquals(original, proxy.fromScreens(shown))
    }
}
