package com.nuvio.app.features.player

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.nuvio.app.core.ui.DialogButton
import com.nuvio.app.core.ui.DialogButtons
import com.nuvio.app.core.ui.DialogOption
import com.nuvio.app.core.ui.DialogSurface
import nuvio.composeapp.generated.resources.*
import org.jetbrains.compose.resources.stringResource

@Composable
internal fun subtitleFontLabel(id: String, fonts: List<SubtitleFont>? = null): String = when (id) {
    "sans" -> stringResource(Res.string.subtitle_font_sans)
    "serif" -> stringResource(Res.string.subtitle_font_serif)
    "mono" -> stringResource(Res.string.subtitle_font_mono)
    "default" -> stringResource(Res.string.subtitle_font_default)
    else -> (fonts ?: remember(id) { SubtitleFonts.installed() }).find { it.id == id }?.name
        ?: stringResource(Res.string.subtitle_font_default)
}

