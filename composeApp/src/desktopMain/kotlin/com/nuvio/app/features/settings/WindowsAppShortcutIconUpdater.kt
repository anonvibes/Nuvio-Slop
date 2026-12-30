package com.nuvio.app.features.settings

import com.nuvio.app.features.player.desktop.DesktopHostOs
import java.nio.file.Files
import java.nio.file.Path
import java.nio.file.StandardCopyOption
import java.util.concurrent.TimeUnit

internal object WindowsAppShortcutIconUpdater {
    fun updateAsync(icon: AppIconOption) {
        Thread({ update(icon) }, "Nuvio Windows app icon updater").apply { isDaemon = false }.start()
    }

    private fun update(icon: AppIconOption) {
        if (DesktopHostOs.current != DesktopHostOs.WINDOWS) return
        runCatching {
            val resource = "icons/app-icon-${icon.key}-transparent.ico"
            val localAppData = knownFolder("LocalApplicationData") ?: return@runCatching
            val iconDirectory = localAppData.resolve("Nuvio/icons")
            Files.createDirectories(iconDirectory)
            val iconFile = iconDirectory.resolve("app-icon-${icon.key}-transparent.ico")
            Thread.currentThread().contextClassLoader.getResourceAsStream(resource)?.use { input ->
                Files.copy(input, iconFile, StandardCopyOption.REPLACE_EXISTING)
            } ?: return@runCatching

            setOwnShortcutIcons(iconFile)
        }
    }

    /** Only shortcuts that point into this app's folder; another Nuvio may be installed too. */
    private fun setOwnShortcutIcons(iconFile: Path) {
        val shell = ProcessHandle.current().parent().flatMap { it.info().command() }.orElse(null) ?: return
        val appFolder = Path.of(shell).parent ?: return
        val applicationData = knownFolder("ApplicationData")
        val folders = listOfNotNull(
            knownFolder("Desktop"),
            knownFolder("Programs"),
            applicationData?.resolve("Microsoft/Internet Explorer/Quick Launch/User Pinned/TaskBar"),
        )
        fun quoted(value: String) = "'" + value.replace("'", "''") + "'"
        val dollar = '$'
        val script = listOf(
            "${dollar}shell = New-Object -ComObject WScript.Shell",
            "Get-ChildItem -LiteralPath ${folders.joinToString(",") { quoted(it.toString()) }} -Filter *.lnk | ForEach-Object {",
            "    ${dollar}shortcut = ${dollar}shell.CreateShortcut(${dollar}_.FullName)",
            "    if (${dollar}shortcut.TargetPath.StartsWith(${quoted("$appFolder\\")}, [StringComparison]::OrdinalIgnoreCase)) {",
            "        ${dollar}shortcut.IconLocation = ${quoted("$iconFile,0")}",
            "        ${dollar}shortcut.Save()",
            "    }",
            "}",
        ).joinToString("\n")
        runPowerShell(ProcessBuilder("powershell.exe", "-WindowStyle", "Hidden", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script).start(), 15)
    }

    private fun knownFolder(name: String): Path? {
        val command = "[Environment]::GetFolderPath([Environment+SpecialFolder]::$name)"
        val process = ProcessBuilder(
            "powershell.exe", "-WindowStyle", "Hidden", "-NoProfile", "-NonInteractive",
            "-ExecutionPolicy", "Bypass", "-Command", command,
        ).redirectErrorStream(true).start()
        val value = process.inputStream.bufferedReader().use { it.readText().trim() }
        if (!process.waitFor(3, TimeUnit.SECONDS)) process.destroyForcibly()
        return value.takeIf { it.isNotBlank() }?.let(Path::of)
    }

    private fun runPowerShell(process: Process, timeoutSeconds: Long) {
        if (!process.waitFor(timeoutSeconds, TimeUnit.SECONDS)) process.destroyForcibly()
    }
}