package com.noma4i.medialayer.ui

import android.content.Context
import android.graphics.Bitmap
import android.graphics.drawable.Animatable
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.runtime.produceState
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.draw.blur
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import coil3.DrawableImage
import coil3.Extras
import coil3.compose.AsyncImage
import coil3.compose.AsyncImagePainter
import coil3.compose.rememberAsyncImagePainter
import coil3.compose.rememberConstraintsSizeResolver
import coil3.ImageLoader
import coil3.decode.BitmapFactoryDecoder
import coil3.gif.repeatCount
import coil3.request.ImageResult
import coil3.request.ImageRequest
import coil3.size.Scale
import com.noma4i.medialayer.MediaItem
import com.noma4i.medialayer.MediaLayer
import com.noma4i.medialayer.MediaSource
import com.noma4i.medialayer.ImageWork
import com.noma4i.medialayer.MediaState
import com.noma4i.medialayer.Placeholder
import com.noma4i.medialayer.PixelSize
import com.noma4i.medialayer.decodeBlurhash
import com.noma4i.medialayer.toItem
import java.nio.ByteBuffer
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.onStart
import kotlinx.coroutines.flow.onCompletion
import kotlinx.coroutines.flow.transformLatest
import androidx.compose.runtime.setValue
import kotlinx.coroutines.withContext

sealed interface ImageBackdrop {
  data class Blurred(val radius: Dp) : ImageBackdrop
}

/**
 * Declares an image place.
 *
 * `alignment` and `colorFilter` mean what they mean on Compose `Image`: `alignment` positions the picture (and the interim, preview and blurhash layers) inside the bounds, `colorFilter` tints the picture, the interim and the preview (not the blurred backdrop or the blurhash).
 */
@Composable
fun MediaImage(
  source: MediaSource,
  modifier: Modifier = Modifier,
  contentScale: ContentScale = ContentScale.Crop,
  backdrop: ImageBackdrop? = null,
  preview: MediaSource? = null,
  playbackRate: Double = 1.0,
  animation: ImageAnimation = ImageAnimation(),
  alignment: Alignment = Alignment.Center,
  colorFilter: ColorFilter? = null,
  content: @Composable (MediaState) -> Unit = {}
) {
  if (currentEnvironmentOrNull() == null) {
    Box(modifier) { content(MediaState.Idle) }
    return
  }
  val screen = rememberScreenVisibility(source.url, LocalMediaEnvironment.current.stats)
  val item = source.toItem()
  val failure = remember { mutableStateOf<ScopedFailure?>(null) }
  val attempt = remember(item.loadIdentity()) { mutableStateOf(0uL) }
  val mount = claimImage(source, item, screen, failure, attempt)
  if (source.size != null) {
    Box(modifier.then(screen.modifier)) { ImageBody(source, preview, item, mount, attempt, failure, null, 0L, screen, contentScale, backdrop, animation, playbackRate, alignment, colorFilter, content) }
    return
  }
  val density = LocalDensity.current.density
  BoxWithConstraints(modifier.then(screen.modifier)) {
    val placementPixels = if (constraints.hasBoundedWidth && constraints.hasBoundedHeight) constraints.maxWidth.toLong() * constraints.maxHeight else 0L
    val decode = remember(source.url, source.headers, contentScale) { GrownDecode() }.of(placementPixels, decodeInput(constraints, density, source, contentScale))
    ImageBody(source, preview, item, mount, attempt, failure, null, decode.placementPixels, screen, contentScale, backdrop, animation, playbackRate, alignment, colorFilter, content, decode.dimensions)
  }
}

/** The largest frame decoded so far: a frame that fits inside it keeps the request, so a resize animation loads once. */
private class GrownDecode {
  data class Frame(val placementPixels: Long, val dimensions: PixelSizeMemo.Args)
  private var held: Frame? = null

  fun of(placementPixels: Long, dimensions: PixelSizeMemo.Args): Frame {
    val current = held
    if (current != null && dimensions.width <= current.dimensions.width && dimensions.height <= current.dimensions.height && dimensions.copy(width = 0.0, height = 0.0) == current.dimensions.copy(width = 0.0, height = 0.0)) return current
    return Frame(placementPixels, dimensions).also { held = it }
  }
}

@Composable
private fun claimImage(source: MediaSource, item: MediaItem, screen: ScreenVisibility, failure: MutableState<ScopedFailure?>, attempt: MutableState<ULong>): PlaceMount {
  val environment = LocalMediaEnvironment.current
  val media = environment.media
  val stats = environment.stats
  val mount = remember(media, item) { PlaceMount(media, item, playback = { attempt.value = it.attempt }) { failure.value = ScopedFailure(item, MediaState.Failed(it.toString())) } }
  DisposableEffect(mount) { onDispose { mount.close() } }
  LaunchedEffect(mount, screen) {
    snapshotFlow { screen.visible }.onStart { stats.recordLater(ImageWork.Observe) }.onCompletion { stats.recordLater(ImageWork.Unobserve) }.collect { visible ->
      mount.update(placeInput(visible = visible))
    }
  }
  return mount
}

@Composable
@OptIn(ExperimentalCoroutinesApi::class)
private fun ImageBody(source: MediaSource, preview: MediaSource?, item: MediaItem, mount: PlaceMount, attempt: State<ULong>, failure: State<ScopedFailure?>, pixels: PixelSize?, placementPixels: Long, screen: ScreenVisibility, contentScale: ContentScale, backdrop: ImageBackdrop?, animation: ImageAnimation, playbackRate: Double, alignment: Alignment, colorFilter: ColorFilter?, content: @Composable (MediaState) -> Unit, dimensions: PixelSizeMemo.Args? = null) {
  val context = LocalContext.current
  val environment = LocalMediaEnvironment.current
  val media = environment.media
  val scale = contentScale.toScale()
  val stats = environment.stats
  val reduceMotion by SystemReduceMotion.state
  val finished = remember(source.url, animation.repeats, animation.playing) { mutableStateOf(false) }
  val rests = animation.rests(reduceMotion) || finished.value
  val resting = if (rests) animation.rest else null
  val rate = playbackRateOf(playbackRate)
  val rated = playsAtRate(rate, resting)
  val loadTurn by attempt
  val interim = remember(environment.imageLoader, source, pixels, dimensions, scale, resting, animation.repeats, rated, preview) {
    if (preview == null && resting == null && animation.repeats == Repeats.Forever && !rated) environment.imageLoader.interim(source.url, source.headers, pixels, dimensions, scale, includeExact = true) else null
  }
  val request = remember(media, source, pixels, scale, placementPixels, resting, animation.repeats, dimensions, rated, loadTurn) {
    val request = imageRequest(context, source, pixels, scale, media, placementPixels, resting, animation.repeats, media.viewDecodeAdmit(), dimensions, rate, playback = true)
    if (loadTurn == 0uL) request else request.newBuilder().memoryCacheKeyExtra("retry", loadTurn.toString()).build()
  }
  // The shown image belongs to the load identity: a blurHash that only arrives later changes the item, not the picture.
  val state = remember(item.loadIdentity()) { mutableStateOf<MediaState>(MediaState.Idle) }
  // The place that last heard the state; a new place for the same load hears the held state once, the first report is never repeated.
  val heardBy = remember(item.loadIdentity()) { mutableStateOf<Any?>(null) }
  LaunchedEffect(mount) {
    val held = state.value
    if (heardBy.value != null && heardBy.value !== mount && held != MediaState.Idle) { mount.report(held); heardBy.value = mount }
  }
  val animated = remember { mutableStateOf<Animatable?>(null) }
  LaunchedEffect(failure.value, item) {
    failure.value.of(item)?.let { state.value = it }
  }
  // The load the animated drawable belongs to: after an item swap the old drawable reports nothing.
  val drawnLoad = remember { mutableStateOf<List<Any?>?>(null) }
  val currentRate by rememberUpdatedState(rate)
  LaunchedEffect(animated.value, rate) {
    (animated.value as? RatedAnimation)?.rateTo(rate)
    (animated.value as? GifPlayback)?.rateTo(rate)
  }
  LaunchedEffect(screen, mount, state, finished) {
    val load = item.loadIdentity()
    snapshotFlow { animated.value to screen.visible }.onStart { stats.recordLater(ImageWork.Observe) }.onCompletion { stats.recordLater(ImageWork.Unobserve) }.collectLatest { (drawable, visible) ->
      val gif = drawable as? GifPlayback
      if (visible) {
        if (gif != null && drawnLoad.value == load) {
          gif.onFailure { error ->
            imageFailure(error)?.let {
              state.value = it
              mount.report(it)
              heardBy.value = mount
            }
          }
          gif.rateTo(currentRate)
        }
        drawable?.repeating()?.onFinished { finished.value = true }
        drawable?.start()
      } else {
        drawable?.stop()
      }
      try {
        awaitCancellation()
      } finally {
        gif?.onFailure(null)
        drawable?.stop()
      }
    }
  }
  val loader = remember(environment.imageLoader, screen) {
    object : ImageLoader by environment.imageLoader {
      override suspend fun execute(request: ImageRequest): ImageResult =
        // Visibility cancels in-flight decoding without invalidating the image composition.
        snapshotFlow { screen.visible }.onStart { stats.recordLater(ImageWork.Observe) }.onCompletion { stats.recordLater(ImageWork.Unobserve) }.transformLatest { visible ->
          if (visible) {
            MediaTrace.emit("image") { "load ${screen.url.takeLast(24)} start" }
            val result = environment.imageLoader.execute(request)
            MediaTrace.emit("image") { "load ${screen.url.takeLast(24)} ${if (result is coil3.request.ErrorResult) "failed" else "done"}" }
            emit(result)
          }
        }.first()
    }
  }
  val drawsImage = remember { mutableStateOf(false) }
  val previewDimensions = dimensions?.copy(declared = preview?.size?.let { PixelSize(it.first.toUInt(), it.second.toUInt()) })
  val previewInterim = remember(environment.imageLoader, preview, pixels, previewDimensions, scale) {
    preview?.let { environment.imageLoader.interim(it.url, it.headers, pixels, previewDimensions, scale) }
  }
  val previewReady = remember(preview, previewDimensions, pixels, scale) { mutableStateOf(false) }
  val showPreview = preview != null && state.value != MediaState.Ready
  val shownInterim = if (!drawsImage.value) interim ?: if (showPreview && !previewReady.value) previewInterim else null else null
  if (shownInterim == null) ImageBlur(item, screen, state, contentScale, alignment)
  shownInterim?.let { Image(it, null, Modifier.fillMaxSize().testTag(INTERIM_TAG), alignment = alignment, contentScale = contentScale, colorFilter = colorFilter) }
  if (preview != null && screen.visible && state.value != MediaState.Ready) {
    val previewRequest = remember(media, preview, pixels, scale, placementPixels, previewDimensions) {
      imageRequest(context, preview, pixels, scale, media, placementPixels, admit = media.viewDecodeAdmit(), dimensions = previewDimensions)
    }
    AsyncImage(model = previewRequest, contentDescription = null, imageLoader = loader, alignment = alignment, contentScale = contentScale, colorFilter = colorFilter, onState = { previewReady.value = it is AsyncImagePainter.State.Success }, modifier = Modifier.fillMaxSize().testTag(PREVIEW_TAG))
  }
  val onState: (AsyncImagePainter.State) -> Unit = { painterState ->
      drawnLoad.value = item.loadIdentity()
      animated.value = ((painterState as? AsyncImagePainter.State.Success)?.result?.image as? DrawableImage)?.drawable as? Animatable
      painterState.toMediaState()?.let { reached ->
        state.value = reached
        mount.report(reached)
        heardBy.value = mount
      }
  }
  if (backdrop is ImageBackdrop.Blurred) {
    val sizeResolver = rememberConstraintsSizeResolver()
    val sizedRequest = remember(request, sizeResolver) { if (pixels != null) request else request.newBuilder().size(sizeResolver).build() }
    val painter = rememberAsyncImagePainter(model = sizedRequest, imageLoader = loader, onState = onState, contentScale = contentScale)
    Box(Modifier.fillMaxSize().clipToBounds()) {
      if (state.value == MediaState.Ready && animated.value == null) {
        Image(painter, null, Modifier.matchParentSize().blur(backdrop.radius).clipToBounds().testTag("media-image.backdrop"), alignment = alignment, contentScale = ContentScale.Crop)
      }
      Image(painter, null, Modifier.fillMaxSize().then(sizeResolver).drawWithContent { if (drawsImage.value) drawContent() }, alignment = alignment, contentScale = contentScale, colorFilter = colorFilter)
    }
  } else {
    AsyncImage(model = request, contentDescription = null, imageLoader = loader, alignment = alignment, contentScale = contentScale, colorFilter = colorFilter, onState = onState, modifier = Modifier.fillMaxSize().drawWithContent { if (drawsImage.value) drawContent() })
  }
  ImageContent(screen, state, drawsImage, shownInterim != null, content)
}

/** What the loaded picture depends on; the blurHash only feeds the placeholder. */
private fun MediaItem.loadIdentity(): List<Any?> = listOf(kind, url, headers, cover, strategy)

internal fun MediaState.drawsImage(): Boolean = this != MediaState.Idle && this != MediaState.Loading

@Composable
private fun ImageContent(screen: ScreenVisibility, state: State<MediaState>, drawsImage: MutableState<Boolean>, hasInterim: Boolean, content: @Composable (MediaState) -> Unit) {
  val composedState = state.value
  SideEffect { drawsImage.value = composedState.drawsImage() }
  if (screen.visible) content(if (hasInterim && (composedState == MediaState.Idle || composedState == MediaState.Loading)) MediaState.Ready else composedState)
}

@Composable
private fun ImageBlur(item: MediaItem, screen: ScreenVisibility, state: State<MediaState>, contentScale: ContentScale, alignment: Alignment) {
  if (!screen.visible || state.value == MediaState.Ready) return
  val media = LocalMediaEnvironment.current.media
  val decoder = LocalBlurDecoder.current
  val observer = LocalPlaceholderObserver.current
  key(media, item) {
    val blur by produceState<ImageBitmap?>(null) {
      val answer = withContext(Dispatchers.Default) { media.placeholder(item, false) as? Placeholder.BlurHash }
      value = answer?.let { decodeBlur(it.hash, decoder) }
      value?.let { observer?.invoke("blurhash", it.asAndroidBitmap()) }
    }
    blur?.let { Image(it, "blurhash", Modifier.fillMaxSize(), alignment = alignment, contentScale = contentScale) }
  }
}

internal fun decodeInput(constraints: Constraints, density: Float, source: MediaSource, contentScale: ContentScale): PixelSizeMemo.Args {
  val declared = source.size?.let { PixelSize(it.first.toUInt(), it.second.toUInt()) }
  val width = if (constraints.hasBoundedWidth) constraints.maxWidth / density.toDouble() else 0.0
  val height = if (constraints.hasBoundedHeight) constraints.maxHeight / density.toDouble() else 0.0
  return PixelSizeMemo.Args(width, height, density.toDouble(), declared, contentScale.toScale() == Scale.FILL)
}

internal fun imageRequest(context: Context, source: MediaSource, pixels: PixelSize?, scale: Scale, media: MediaLayer, placementPixels: Long = 0, rest: RestFrame? = null, repeats: Repeats = Repeats.Forever, admit: DecodeAdmit, dimensions: PixelSizeMemo.Args? = null, rate: Double = 1.0, playback: Boolean = false): ImageRequest =
  ImageRequest.Builder(context)
    .data(MediaImageData(source.url, source.headers.toMap(), media, if (pixels == null) source.size?.let { PixelSize(it.first.toUInt(), it.second.toUInt()) } else null, pixels, rest, repeats, dimensions, playsAtRate(rate, rest)))
    .apply {
      when (rest) {
        RestFrame.First -> decoderFactory(AdmittedDecoders(admit, BitmapFactoryDecoder.Factory()))
        RestFrame.Last -> decoderFactory(RestFrameDecoder.Factory(admit))
        null -> {
          val rated = playsAtRate(rate, null)
          // At rate 1 the factory takes only a GIF; every other source keeps the Coil decoder and its repeat count.
          if (!rated) (repeats as? Repeats.Times)?.let { repeatCount(maxOf(it.count, 1) - 1) }
          if (rated || playback) decoderFactory(RatedAnimationDecoder.Factory(admit, playbackRateOf(rate), repeats))
        }
      }
    }
    .fetcherCoroutineContext(Dispatchers.IO)
    .decoderCoroutineContext(Dispatchers.Default)
    .scale(scale)
    .apply {
      extras[PLACEMENT_PIXELS] = placementPixels
      pixels?.let {
        size(it.width.toInt(), it.height.toInt())
      }
    }
    .build()

internal const val PREVIEW_TAG = "medialayer-preview"
internal const val INTERIM_TAG = "medialayer-interim"

internal val PLACEMENT_PIXELS = Extras.Key(default = 0L)

internal fun ContentScale.toScale(): Scale = when (this) {
  ContentScale.Fit, ContentScale.Inside, ContentScale.FillWidth, ContentScale.FillHeight -> Scale.FIT
  else -> Scale.FILL
}

internal val LocalPlaceholderObserver = staticCompositionLocalOf<((String, Any) -> Unit)?> { null }

internal val LocalBlurDecoder = staticCompositionLocalOf<(String) -> ByteArray> { { hash -> decodeBlurhash(hash, BLUR_SIZE.toUInt(), BLUR_SIZE.toUInt(), 1f) } }

internal suspend fun decodeBlur(hash: String, decode: (String) -> ByteArray): ImageBitmap? = withContext(Dispatchers.Default) {
  ensureActive()
  try {
    val pixels = decode(hash)
    Bitmap.createBitmap(BLUR_SIZE, BLUR_SIZE, Bitmap.Config.ARGB_8888).apply { copyPixelsFromBuffer(ByteBuffer.wrap(pixels)) }.asImageBitmap()
  } catch (error: CancellationException) {
    throw error
  } catch (error: Throwable) {
    null
  }
}

private const val BLUR_SIZE = 32

internal fun imageFailure(error: Throwable): MediaState? =
  if (error is CancellationException) null else MediaState.Failed(error.message ?: error.javaClass.simpleName)

private fun AsyncImagePainter.State.toMediaState(): MediaState? = when (this) {
  is AsyncImagePainter.State.Empty -> MediaState.Idle
  is AsyncImagePainter.State.Loading -> MediaState.Loading
  is AsyncImagePainter.State.Success -> MediaState.Ready
  is AsyncImagePainter.State.Error -> imageFailure(result.throwable)
}
