package com.nuvio.app.features.settings

import com.nuvio.app.core.storage.DesktopStorage
import com.nuvio.app.features.player.desktop.DesktopHostOs

internal actual object AppIconPlatform {
    actual val isSupported: Boolean = true
    actual val requiresCloseConfirmation: Boolean = true

    private val store = DesktopStorage.store("nuvio_app_icon")
    private const val selectedIconKey = "selected_icon"
    private const val selectedIconKeyKey = "selected_icon_key"

    actual fun loadSelectedIconKey(): String? = store.getString(selectedIconKeyKey)

    actual fun saveSelectedIconKey(key: String) = store.putString(selectedIconKeyKey, key)

    actual fun currentIconName(): String? = store.getString(selectedIconKey)

    actual suspend fun activateIcon(name: String?): Boolean {
        store.putString(selectedIconKey, name)
        when (DesktopHostOs.current) {
            DesktopHostOs.WINDOWS -> {
                // Only the shortcuts change. No restart: a second copy just focuses the running
                // one, and ending this process would leave the app without its backend.
                WindowsAppShortcutIconUpdater.updateAsync(AppIconOption.fromPlatformName(name))
            }
            DesktopHostOs.MACOS -> {
                MacAppIconUpdater.updateAsync(AppIconOption.fromPlatformName(name)) {
                    MacAppIconUpdater.restartAsync()
                }
            }
            else -> Unit
        }
        return true
    }
}
