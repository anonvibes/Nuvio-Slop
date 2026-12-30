package com.nuvio.app.features.audiosync

import co.touchlab.kermit.Logger
import com.nuvio.app.core.storage.DesktopStorage
import com.nuvio.app.features.audiosync.asr.AsrModelFiles
import java.io.File

internal object DesktopAsrModel {
    class RecognizerFiles(
        val encoder: String,
        val decoder: String,
        val joiner: String,
        val tokens: String,
        val provider: String,
    )

    private val log = Logger.withTag("NuvioAsrModel")

    fun initialize() {
        publish()
    }

    fun isReady(): Boolean = readyDirectory() != null

    fun recognizerFiles(): RecognizerFiles? {
        val (directory, format) = readyDirectory() ?: return null
        return RecognizerFiles(
            encoder = File(directory, "encoder.int8.${format.extension}").absolutePath,
            decoder = File(directory, "decoder.int8.${format.extension}").absolutePath,
            joiner = File(directory, "joiner.int8.${format.extension}").absolutePath,
            tokens = File(directory, AsrModelFiles.TOKENS).absolutePath,
            provider = provider(directory, format),
        )
    }

    private fun baseDirectory(): File = DesktopStorage.rootDir.resolve("audiosync/asr").toFile()

    private fun ortDirectory(): File = File(baseDirectory(), AsrModelFiles.ORT_VERSION)

    private fun onnxDirectory(): File = File(baseDirectory(), AsrModelFiles.ONNX_VERSION)

    private fun readyDirectory(): Pair<File, AsrModelFiles.Format>? {
        ortDirectory().takeIf { isComplete(it, AsrModelFiles.optimized) }?.let { return it to AsrModelFiles.Format.ORT }
        onnxDirectory().takeIf { isComplete(it, AsrModelFiles.legacy) }?.let { return it to AsrModelFiles.Format.ONNX }
        return null
    }

    private fun isComplete(directory: File, assets: List<AsrModelFiles.Asset>): Boolean =
        assets.all { asset -> File(directory, asset.name).let { it.isFile && it.length() == asset.size } }

    private fun provider(directory: File, format: AsrModelFiles.Format): String {
        val settings = AsrModelFiles.providerSettings(format, lowMemory = false)
        if (settings.isEmpty()) return "cpu"
        val config = File(directory, "cpu.conf")
        val text = settings.joinToString(separator = "\n", postfix = "\n")
        if (!config.isFile || config.readText() != text) config.writeText(text)
        return "cpu:${config.absolutePath}"
    }

    private fun publish() {
        SubtitleSyncStatus.publishSpeechModel(
            SpeechModelState(
                supported = true,
                sizeMb = AsrModelFiles.DOWNLOAD_MB,
                downloaded = isReady(),
                downloading = false,
            ),
        )
    }
}
