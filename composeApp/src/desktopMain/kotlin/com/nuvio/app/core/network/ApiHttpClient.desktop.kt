package com.nuvio.app.core.network

import io.ktor.client.HttpClient
import io.ktor.client.HttpClientConfig
import io.ktor.client.engine.cio.CIO
import io.ktor.client.engine.okhttp.OkHttp
import io.ktor.client.plugins.HttpTimeout

internal actual fun createApiHttpClient(): HttpClient {
    val resolver = DesktopDnsSettings.resolver ?: return HttpClient(CIO) { configureApiClient() }
    return HttpClient(OkHttp) {
        configureApiClient()
        engine { config { dns(resolver) } }
    }
}

private fun HttpClientConfig<*>.configureApiClient() {
    followRedirects = false
    expectSuccess = false
    install(HttpTimeout) {
        requestTimeoutMillis = 30_000
        connectTimeoutMillis = 15_000
        socketTimeoutMillis = 30_000
    }
}
