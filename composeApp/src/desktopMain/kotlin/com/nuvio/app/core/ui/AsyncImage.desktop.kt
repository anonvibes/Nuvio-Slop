package com.nuvio.app.core.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.layout.ContentScale
import coil3.ImageLoader
import coil3.PlatformContext
import coil3.SingletonImageLoader
import coil3.compose.AsyncImage
import coil3.compose.AsyncImagePainter
import coil3.compose.LocalPlatformContext
import coil3.request.ImageRequest
import coil3.size.Precision
import coil3.size.Scale

private const val DesktopHeroMaxDecodeSizePx = 2048

@Composable
internal actual fun NuvioAsyncImage(
    model: Any?,
    contentDescription: String?,
    modifier: Modifier,
    onSuccess: ((AsyncImagePainter.State.Success) -> Unit)?,
    onError: ((AsyncImagePainter.State.Error) -> Unit)?,
    alignment: Alignment,
    contentScale: ContentScale,
    alpha: Float,
    filterQuality: FilterQuality?,
    clipToBounds: Boolean,
    desktopImageScaling: NuvioDesktopImageScaling,
    imageLoader: ImageLoader?,
    desktopAnimation: NuvioDesktopAnimation,
) {
    val context = LocalPlatformContext.current
    val requestModel = remember(context, model, desktopImageScaling) {
        model.withDesktopImageOptions(
            context = context,
            desktopImageScaling = desktopImageScaling,
        )
    }
    val onState: ((AsyncImagePainter.State) -> Unit)? = remember(onSuccess, onError) {
        if (onSuccess == null && onError == null) {
            null
        } else {
            { state ->
                when (state) {
                    is AsyncImagePainter.State.Success -> onSuccess?.invoke(state)
                    is AsyncImagePainter.State.Error -> onError?.invoke(state)
                    else -> Unit
                }
            }
        }
    }

    AsyncImage(
        model = requestModel,
        imageLoader = imageLoader ?: SingletonImageLoader.get(context),
        contentDescription = contentDescription,
        modifier = modifier,
        onState = onState,
        alignment = alignment,
        contentScale = contentScale,
        alpha = alpha,
        filterQuality = filterQuality ?: FilterQuality.Medium,
        clipToBounds = clipToBounds,
    )
}

private fun Any?.withDesktopImageOptions(
    context: PlatformContext,
    desktopImageScaling: NuvioDesktopImageScaling,
): Any? {
    if (this == null) return null

    val builder = if (this is ImageRequest) {
        newBuilder()
    } else {
        ImageRequest.Builder(context).data(this)
    }
    builder.apply {
        // Use Scale.FIT so the target bounds the LONG edge (640px for cards, max 2048px for
        // backdrops/Auto, unresized when Disabled) instead of Scale.FILL exploding card RAM or
        // uploading uncompressed 4K 33MB textures on scroll.
        when (desktopImageScaling) {
            NuvioDesktopImageScaling.Card -> {
                size(DesktopCardDecodeSizePx)
                scale(Scale.FIT)
                precision(Precision.INEXACT)
            }
            NuvioDesktopImageScaling.Auto -> {
                size(DesktopHeroMaxDecodeSizePx)
                scale(Scale.FIT)
                precision(Precision.INEXACT)
            }
            NuvioDesktopImageScaling.Disabled -> Unit
        }
    }
    return builder.build()
}
