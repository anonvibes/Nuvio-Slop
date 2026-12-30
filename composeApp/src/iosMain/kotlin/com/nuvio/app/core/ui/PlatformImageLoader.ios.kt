package com.nuvio.app.core.ui

import coil3.ComponentRegistry
import coil3.ImageLoader


internal actual fun ComponentRegistry.Builder.addPlatformDecoders() = Unit

internal actual val platformProvidesImageLoader: Boolean = false
