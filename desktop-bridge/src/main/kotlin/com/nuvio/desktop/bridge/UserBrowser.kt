package com.nuvio.desktop.bridge

import java.net.URI

/**
 * Opens a web page in the user's browser.
 *
 * A launcher that gives the app its own APPDATA/LOCALAPPDATA passes the user's real folders in
 * NUVIO_USER_APPDATA and NUVIO_USER_LOCALAPPDATA. The browser inherits our environment, so without
 * restoring them it would start with an empty profile. Callers validate the URI first.
 */
internal object UserBrowser {
    fun open(uri: URI) {
        val roaming = System.getenv("NUVIO_USER_APPDATA")
        val local = System.getenv("NUVIO_USER_LOCALAPPDATA")
        if (roaming.isNullOrBlank() || local.isNullOrBlank()) {
            java.awt.Desktop.getDesktop().browse(uri)
            return
        }
        // No shell: the address is one argument, so characters such as & stay part of it.
        ProcessBuilder("rundll32.exe", "url.dll,FileProtocolHandler", uri.toString()).apply {
            environment()["APPDATA"] = roaming
            environment()["LOCALAPPDATA"] = local
        }.start()
    }
}
