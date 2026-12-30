package com.nuvio.desktop.bridge

import com.nuvio.app.features.membership.ProfileBackgroundRepository
import com.nuvio.app.features.servers.plex.PlexArtwork
import com.nuvio.app.features.servers.silo.SiloScreenArtwork
import com.nuvio.desktop.bridge.features.ProfilesBridge.PROFILE_BACKGROUND_LINK
import io.ktor.http.ContentType
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpStatusCode
import io.ktor.http.decodeURLQueryComponent
import io.ktor.http.encodeURLParameter
import io.ktor.server.application.ApplicationCall
import io.ktor.server.response.header
import io.ktor.server.response.respond
import io.ktor.server.response.respondBytes
import io.ktor.server.response.respondRedirect
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import java.io.IOException
import java.net.URI
import java.net.http.HttpClient
import java.net.http.HttpRequest
import java.net.http.HttpResponse
import java.time.Duration
import java.util.UUID

/**
 * Plex pictures need the server token, which the app's links do not carry, and Silo's signed picture links run
 * out after a few hours. The screens get an address on this backend instead, and it is turned back into the plain
 * link when they send it here, so neither the token nor this run's address is saved or synced.
 * Supporter profile backgrounds need the signed-in account to download, so they are served the same way.
 */
internal class PlexArtProxy(port: Int) {
    private val key = UUID.randomUUID().toString()
    private val prefix = "http://127.0.0.1:$port/plex-art?key=$key&url="
    private val siloPrefix = "http://127.0.0.1:$port/silo-art?key=$key&url="
    private val backgroundPrefix = "http://127.0.0.1:$port/profile-background?key=$key&link="
    private val client by lazy {
        HttpClient.newBuilder()
            .connectTimeout(Duration.ofSeconds(10))
            .followRedirects(HttpClient.Redirect.NORMAL)
            .build()
    }

    fun forScreens(value: JsonElement): JsonElement = value.mapStrings {
        when {
            PlexArtwork.needsToken(it) -> prefix + it.encodeURLParameter()
            SiloScreenArtwork.isExpired(it) -> siloPrefix + it.encodeURLParameter()
            it.startsWith(PROFILE_BACKGROUND_LINK) -> backgroundPrefix + it.encodeURLParameter()
            else -> it
        }
    }

    fun fromScreens(value: JsonObject): JsonObject = value.mapStrings {
        when {
            it.startsWith(prefix) -> it.removePrefix(prefix).decodeURLQueryComponent()
            it.startsWith(siloPrefix) -> it.removePrefix(siloPrefix).decodeURLQueryComponent()
            it.startsWith(backgroundPrefix) -> it.removePrefix(backgroundPrefix).decodeURLQueryComponent()
            else -> it
        }
    } as JsonObject

    /** Sends the screen on to a fresh Silo link, or to the old one when there is none. */
    suspend fun serveSilo(call: ApplicationCall) {
        if (call.request.queryParameters["key"] != key) return call.respond(HttpStatusCode.Forbidden)
        val stale = call.request.queryParameters["url"]?.takeIf(SiloScreenArtwork::isExpired)
            ?: return call.respond(HttpStatusCode.NotFound)
        call.response.header(HttpHeaders.AccessControlAllowOrigin, "*")
        call.respondRedirect(SiloScreenArtwork.freshLink(stale))
    }

    suspend fun serveProfileBackground(
        call: ApplicationCall,
        picture: suspend (id: String) -> ByteArray? = ProfileBackgroundRepository::landscapeImage,
    ) {
        if (call.request.queryParameters["key"] != key) return call.respond(HttpStatusCode.Forbidden)
        // The link is "<prefix><version>:<id>"; the version only makes a changed picture a new address.
        val id = call.request.queryParameters["link"]?.removePrefix(PROFILE_BACKGROUND_LINK)?.substringAfter(':')
        val bytes = id?.let { picture(it) } ?: return call.respond(HttpStatusCode.NotFound)
        call.response.header(HttpHeaders.CacheControl, "private, max-age=86400")
        call.respondBytes(bytes, ContentType.Image.PNG) // The web view goes by the bytes, not this label.
    }

    suspend fun serve(call: ApplicationCall) {
        if (call.request.queryParameters["key"] != key) return call.respond(HttpStatusCode.Forbidden)
        val target = call.request.queryParameters["url"]?.let(PlexArtwork::signedUrl)
            ?: return call.respond(HttpStatusCode.NotFound)
        val response = try {
            withContext(Dispatchers.IO) {
                client.send(
                    HttpRequest.newBuilder(URI(target)).timeout(Duration.ofSeconds(30)).build(),
                    HttpResponse.BodyHandlers.ofByteArray(),
                )
            }
        } catch (_: IOException) {
            return call.respond(HttpStatusCode.BadGateway)
        }
        val type = response.headers().firstValue(HttpHeaders.ContentType).map { ContentType.parse(it) }.orElse(null)
        if (response.statusCode() != 200 || type?.contentType != "image") return call.respond(HttpStatusCode.BadGateway)
        call.response.header(HttpHeaders.AccessControlAllowOrigin, "*")
        call.response.header(HttpHeaders.CacheControl, "private, max-age=86400")
        call.respondBytes(response.body(), type)
    }

    private fun JsonElement.mapStrings(transform: (String) -> String): JsonElement = when (this) {
        is JsonObject -> JsonObject(mapValues { it.value.mapStrings(transform) })
        is JsonArray -> JsonArray(map { it.mapStrings(transform) })
        is JsonPrimitive -> if (!isString) this else transform(content).let { if (it === content) this else JsonPrimitive(it) }
    }
}
