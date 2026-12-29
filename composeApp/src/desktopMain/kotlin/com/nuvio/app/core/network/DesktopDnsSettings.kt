package com.nuvio.app.core.network

import com.nuvio.app.core.storage.DesktopStorage
import okhttp3.Dns
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.OkHttpClient
import okhttp3.dnsoverhttps.DnsOverHttps
import java.util.concurrent.TimeUnit

internal object DesktopDnsSettings {
    private val store by lazy { DesktopStorage.store("nuvio_desktop_dns") }
    private val presets = mapOf(
        "cloudflare" to "https://cloudflare-dns.com/dns-query",
        "google" to "https://dns.google/dns-query",
        "quad9" to "https://dns.quad9.net/dns-query",
        "adguard" to "https://dns.adguard-dns.com/dns-query",
    )

    private data class Selection(val provider: String = "system", val endpoint: HttpUrl? = null)

    private fun savedSelection(): Selection {
        val provider = store.getString("provider") ?: "system"
        return if (provider == "system") Selection()
        else endpoint(provider, store.getString("customUrl").orEmpty())
            ?.let { Selection(provider, it) } ?: Selection()
    }

    private val startupSelection = savedSelection()
    val provider: String get() = savedSelection().provider
    val restartRequired: Boolean get() = startupSelection != savedSelection()

    fun save(provider: String, customUrl: String) {
        val endpoint = endpoint(provider, customUrl)
        require(provider == "system" || endpoint != null) {
            "Choose a DNS provider or enter a valid HTTPS URL for Custom DNS."
        }
        store.putStrings(mapOf(
            "provider" to provider,
            "customUrl" to endpoint?.toString()?.takeIf { provider == "custom" },
        ))
    }

    private fun endpoint(provider: String, customUrl: String): HttpUrl? {
        val url = (if (provider == "custom") customUrl.trim() else presets[provider])
            ?.takeIf { it.startsWith("https://", ignoreCase = true) && it.length <= 2048 }
            ?.toHttpUrlOrNull() ?: return null
        return url.takeIf { it.isHttps && it.username.isEmpty() && it.password.isEmpty() && it.fragment == null }
    }

    val resolver: Dns? by lazy {
        startupSelection.endpoint?.let { url ->
            val transport = OkHttpClient.Builder()
                .callTimeout(5, TimeUnit.SECONDS)
                .followRedirects(false)
                .build()
            DnsOverHttps.Builder()
                .client(transport)
                .url(url)
                .post(true)
                .resolvePrivateAddresses(true)
                .build()
        }
    }
}
