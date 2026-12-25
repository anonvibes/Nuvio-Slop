package com.nuvio.app.features.home

import com.nuvio.app.features.catalog.CatalogPage
import com.nuvio.app.features.catalog.mergeCatalogItems
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.asFlow
import kotlinx.coroutines.flow.channelFlow
import kotlinx.coroutines.flow.flatMapMerge
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit

// Keep a fixed number of fetches running and consume completed results serially.
// Unlike fixed batches, one slow catalog cannot prevent ready catalogs from loading.
@OptIn(ExperimentalCoroutinesApi::class)
internal suspend fun <T, R> forEachHomeCatalogResult(
    requests: List<T>,
    parallelism: Int,
    fetch: suspend (T) -> R,
    onResult: suspend (R) -> Unit,
) {
    forEachHomeCatalogUpdate(requests, parallelism, fetch = { request, publish ->
        publish(fetch(request))
    }, onResult = onResult)
}

/** Workers may publish a usable first page before finishing a larger preview. */
@OptIn(ExperimentalCoroutinesApi::class)
internal suspend fun <T, R> forEachHomeCatalogUpdate(
    requests: List<T>,
    parallelism: Int,
    fetch: suspend (T, suspend (R) -> Unit) -> Unit,
    onResult: suspend (R) -> Unit,
) {
    requests.asFlow()
        .flatMapMerge(concurrency = parallelism) { request -> flow { fetch(request) { emit(it) } } }
        .collect { onResult(it) }
}

/**
 * Like [forEachHomeCatalogUpdate], limited in total and per server. Every request is queued at once,
 * so one server's rows waiting their turn never hold back another server's.
 */
internal suspend fun <T, R> forEachHomeCatalogUpdateByServer(
    requests: List<T>,
    total: Int,
    perServer: Int,
    serverOf: (T) -> String,
    fetch: suspend (T, suspend (R) -> Unit) -> Unit,
    onResult: suspend (R) -> Unit,
) {
    channelFlow {
        val all = Semaphore(total)
        val servers = requests.map(serverOf).distinct().associateWith { Semaphore(perServer) }
        requests.forEach { request ->
            // Undispatched so that requests join the queues in the order given: top rows first.
            launch(start = CoroutineStart.UNDISPATCHED) {
                // The server's slot first: a row waiting for its server must not occupy a shared one.
                servers.getValue(serverOf(request)).withPermit {
                    all.withPermit {
                        // Loads are often replaced within moments of starting (add-ons arriving one by one).
                        // A row of a replaced load that has not started by now asks for nothing. Requests
                        // already under way (up to `total`) are not stopped: they run on to their end.
                        ensureActive()
                        fetch(request) { send(it) }
                    }
                }
            }
        }
    }.collect { onResult(it) }
}

/** Paint each usable page before requesting the rest of a desktop shelf. */
internal suspend fun loadHomeCatalogPreview(
    supportsPagination: Boolean,
    itemLimit: Int,
    maxPages: Int,
    fetch: suspend (skip: Int?, remaining: Int) -> CatalogPage,
    onPreview: suspend (CatalogPage) -> Unit,
): CatalogPage {
    var items = emptyList<MetaPreview>()
    var rawItemCount = 0
    var nextSkip: Int? = null
    var pagesFetched = 0
    do {
        val page = fetch(nextSkip, itemLimit - items.size)
        items = mergeCatalogItems(items, page.items).take(itemLimit)
        rawItemCount += page.rawItemCount
        nextSkip = page.nextSkip
        pagesFetched++
        val preview = CatalogPage(items, rawItemCount, nextSkip)
        if (!supportsPagination || nextSkip == null || items.size >= itemLimit || pagesFetched >= maxPages) return preview
        onPreview(preview)
    } while (true)
}
