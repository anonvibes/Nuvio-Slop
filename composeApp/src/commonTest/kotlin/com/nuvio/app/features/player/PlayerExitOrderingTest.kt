package com.nuvio.app.features.player

import kotlin.test.Test
import kotlin.test.assertEquals

class PlayerExitOrderingTest {

    @Test
    fun retainedControllerBarriersBackDuringActiveControllerGap() {
        val events = mutableListOf<String>()
        var complete: (() -> Unit)? = null
        val retained = testController { onReleased ->
            events += "release-started"
            complete = onReleased
        }

        releaseRetainedPlayerBeforeNavigation(
            controller = retained,
            navigateBack = { events += "navigate" },
        )

        assertEquals(listOf("release-started"), events)
        complete?.invoke()
        assertEquals(listOf("release-started", "navigate"), events)
    }

    private fun testController(release: (() -> Unit) -> Unit) = object : RecordingController() {
        override fun releaseBeforeNavigation(
            onReleased: () -> Unit,
            onReleaseFailed: (String) -> Unit,
        ) = release(onReleased)
    }
}
