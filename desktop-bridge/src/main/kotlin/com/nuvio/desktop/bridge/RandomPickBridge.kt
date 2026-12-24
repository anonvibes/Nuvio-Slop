package com.nuvio.desktop.bridge

import com.nuvio.app.features.addons.ManagedAddon
import com.nuvio.app.features.catalog.fetchCatalogPage
import com.nuvio.app.features.home.MetaPreview
import kotlinx.coroutines.CancellationException

private val pickableTypes = setOf("movie", "series")

/** A catalog that can be read without first choosing a genre or typing a search. */
internal data class PickableCatalog(val manifestUrl: String, val type: String, val catalogId: String)

internal fun pickableCatalogs(addons: List<ManagedAddon>, type: String?): List<PickableCatalog> =
    addons.flatMap { addon ->
        addon.manifest?.catalogs.orEmpty()
            .filter { it.type in pickableTypes && (type == null || it.type == type) && it.extra.none { extra -> extra.isRequired } }
            .map { PickableCatalog(addon.manifestUrl, it.type, it.id) }
    }

/**
 * One random title from the installed catalogs: random catalogs are read until one has a title that was not
 * shown yet. A catalog that fails to load is skipped.
 */
internal suspend fun pickRandomTitle(
    catalogs: List<PickableCatalog>,
    shown: Set<String>,
    attempts: Int = 5,
    load: suspend (PickableCatalog) -> List<MetaPreview> = { fetchCatalogPage(it.manifestUrl, it.type, it.catalogId).items },
): MetaPreview? {
    for (catalog in catalogs.shuffled().take(attempts)) {
        val items = try {
            load(catalog)
        } catch (error: Exception) {
            if (error is CancellationException) throw error
            continue
        }
        items.filter { it.type in pickableTypes && "${it.type}:${it.id}" !in shown }.randomOrNull()?.let { return it }
    }
    return null
}
