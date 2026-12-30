package com.nuvio.app.features.collection

import kotlin.test.Test
import kotlin.test.assertEquals

class CollectionEditorRepositoryTest {
    @Test
    fun `saving a collection keeps the folder still open in the editor`() {
        CollectionEditorRepository.initialize(null)
        CollectionEditorRepository.setTitle("Editor save test")
        CollectionEditorRepository.addFolder("Open folder")
        val id = CollectionEditorRepository.uiState.value.collectionId

        try {
            CollectionEditorRepository.save()

            assertEquals(listOf("Open folder"), CollectionRepository.getCollection(id)?.folders?.map { it.title })
        } finally {
            CollectionRepository.removeCollection(id)
            CollectionEditorRepository.clear()
        }
    }
}
