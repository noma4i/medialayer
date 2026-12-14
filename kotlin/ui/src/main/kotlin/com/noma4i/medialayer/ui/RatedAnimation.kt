package com.noma4i.medialayer.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ColorFilter
import android.graphics.Paint
import android.graphics.PixelFormat
import android.graphics.drawable.Drawable
import android.os.SystemClock
import coil3.ImageLoader
import coil3.asImage
import coil3.decode.DecodeResult
import coil3.decode.Decoder
import coil3.fetch.SourceFetchResult
import coil3.request.Options
import coil3.size.Dimension
import java.util.concurrent.Executor
import kotlin.coroutines.coroutineContext
import kotlin.math.ceil
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.asExecutor
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import okio.ByteString.Companion.encodeUtf8

internal fun playbackRateOf(rate: Double): Double = if (rate > 0 && rate.isFinite()) rate else 1.0

internal fun playsAtRate(rate: Double, resting: RestFrame?): Boolean = resting == null && playbackRateOf(rate) != 1.0

internal fun frameDelayMs(delayMs: Int): Int = if (delayMs < MINIMUM_DELAY_MS) DEFAULT_DELAY_MS else delayMs

private const val MINIMUM_DELAY_MS = 20
private const val DEFAULT_DELAY_MS = 100

internal class AnimationTimeline(delaysMs: IntArray) {
  val frameCount = delaysMs.size
  val frameStarts = IntArray(frameCount)
  val frameEnds = LongArray(frameCount)
  val durationMs: Long

  /** The delay that every frame has, or `null` when the delays differ. */
  val uniformDelayMs: Long? = delaysMs.firstOrNull()?.takeIf { first -> delaysMs.all { it == first } }?.toLong()

  init {
    var sum = 0L
    delaysMs.forEachIndexed { index, delay ->
      frameStarts[index] = sum.toInt()
      sum += delay
      frameEnds[index] = sum
    }
    durationMs = sum
  }

  fun tickAt(positionMs: Double): Long {
    val position = maxOf(0.0, positionMs)
    val round = (position / durationMs).toLong()
    val offset = position - round * durationMs
    var low = 0
    var high = frameCount
    while (low < high) {
      val middle = (low + high) / 2
      if (offset < frameEnds[middle]) high = middle else low = middle + 1
    }
    return round * frameCount + minOf(low, frameCount - 1)
  }

  fun endOf(tick: Long): Double = (tick / frameCount) * durationMs.toDouble() + frameEnds[(tick % frameCount).toInt()]
}

internal fun interface FramePainter {
  fun paint(index: Int, into: Bitmap)
}

internal class RatedAnimation(
  private val timeline: AnimationTimeline,
  private val painter: FramePainter,
  first: Bitmap,
  spare: Bitmap,
  rate: Double,
  private val repeats: Repeats,
  private val clock: () -> Long = SystemClock::uptimeMillis,
  private val executor: Executor = Dispatchers.Default.asExecutor()
) : Drawable(), RepeatingAnimation {
  var rate = playbackRateOf(rate)
    private set
  var shownFrame = 0
    private set
  private var shown = first
  private var spare = spare
  private var rendering = false
  private var running = false
  private var finished = false
  private var anchorAt = 0L
  private var anchorPosition = 0.0
  private var onFinished: (() -> Unit)? = null
  private val paint = Paint(Paint.FILTER_BITMAP_FLAG)
  private val step = Runnable { advance() }

  override fun onFinished(callback: () -> Unit) {
    onFinished = callback
  }

  fun rateTo(value: Double) {
    val next = playbackRateOf(value)
    if (next == rate) return
    if (running) {
      val now = clock()
      anchorPosition = positionAt(now)
      anchorAt = now
    }
    rate = next
    if (running) advance()
  }

  override fun start() {
    if (running) return
    if (finished) {
      finished = false
      anchorPosition = 0.0
    }
    running = true
    anchorAt = clock()
    advance()
  }

  override fun stop() {
    if (!running) return
    anchorPosition = positionAt(clock())
    running = false
    unscheduleSelf(step)
  }

  override fun isRunning() = running

  private fun positionAt(now: Long): Double = if (running) anchorPosition + (now - anchorAt) * rate else anchorPosition

  private fun advance() {
    if (!running) return
    unscheduleSelf(step)
    val now = clock()
    val position = positionAt(now)
    val plays = (repeats as? Repeats.Times)?.let { maxOf(it.count, 1) }
    if (plays != null && position >= plays * timeline.durationMs) {
      finish()
      return
    }
    val tick = timeline.tickAt(position)
    show((tick % timeline.frameCount).toInt())
    scheduleSelf(step, now + ceil((timeline.endOf(tick) - position) / rate).toLong().coerceAtLeast(1))
  }

  private fun finish() {
    running = false
    finished = true
    show(timeline.frameCount - 1)
    onFinished?.invoke()
  }

  private fun show(index: Int) {
    if (index == shownFrame || rendering) return
    rendering = true
    val target = spare
    executor.execute {
      painter.paint(index, target)
      scheduleSelf(Runnable { present(target, index) }, clock())
    }
  }

  private fun present(target: Bitmap, index: Int) {
    spare = shown
    shown = target
    shownFrame = index
    rendering = false
    invalidateSelf()
    if (running) advance() else if (finished) show(timeline.frameCount - 1)
  }

  override fun draw(canvas: Canvas) {
    canvas.drawBitmap(shown, null, bounds, paint)
  }

  override fun setAlpha(alpha: Int) {
    paint.alpha = alpha
  }

  override fun setColorFilter(colorFilter: ColorFilter?) {
    paint.colorFilter = colorFilter
  }

  @Deprecated("Deprecated in Java")
  override fun getOpacity() = PixelFormat.TRANSLUCENT

  override fun getIntrinsicWidth() = shown.width

  override fun getIntrinsicHeight() = shown.height
}

private class WebpPainter(private val animation: WebpAnimation, private val surface: BitmapSurface) : FramePainter {
  private var composed = -1

  override fun paint(index: Int, into: Bitmap) {
    if (index <= composed) {
      surface.reset()
      composed = -1
    }
    while (composed < index) {
      composed += 1
      animation.composeFrame(surface, composed)
    }
    into.eraseColor(Color.TRANSPARENT)
    Canvas(into).drawBitmap(surface.bitmap, 0f, 0f, null)
  }
}

/** [independent] is true only when the walk proves that every frame covers the whole canvas opaquely and needs no earlier frame. */
internal class GifFrames(val delaysMs: IntArray, val bytes: ByteArray, val independent: Boolean)

/** The frame delays of an animated GIF, where a delay under 20 ms reads 100 ms, its bytes as they came, and whether its frames are [GifFrames.independent]. */
internal fun gifFrames(bytes: ByteArray): GifFrames? {
  if (bytes.size < 14) return null
  val delays = ArrayList<Int>()
  var position = 13 + colorTableSize(bytes[10].toInt())
  var delayAt = -1
  val canvasWidth = gifSide(bytes, 6)
  val canvasHeight = gifSide(bytes, 8)
  // Anything the walk does not prove clears `plain`; only the trailer then turns it into `independent`.
  var plain = GIF_SIGNATURES.any { signature -> signature.indices.all { bytes[it] == signature[it].code.toByte() } } && canvasWidth > 0 && canvasHeight > 0
  var complete = false
  while (position < bytes.size) {
    when (bytes[position].toInt() and 0xFF) {
      EXTENSION -> {
        val label = if (position + 1 < bytes.size) bytes[position + 1].toInt() and 0xFF else -1
        if (label == GRAPHIC_CONTROL) plain = plain && delayAt < 0 && isPlainControl(bytes, position)
        else if (label != COMMENT && label != APPLICATION) plain = false
        if (position + 6 <= bytes.size && label == GRAPHIC_CONTROL) delayAt = position + 4
        position = skipBlocks(bytes, position + 2)
      }
      IMAGE -> {
        if (position + 10 > bytes.size) break
        plain = plain && isFullFrame(bytes, position, canvasWidth, canvasHeight)
        val raw = if (delayAt >= 0) (bytes[delayAt].toInt() and 0xFF) or ((bytes[delayAt + 1].toInt() and 0xFF) shl 8) else 0
        delays.add(frameDelayMs(raw * 10))
        delayAt = -1
        position += 10 + colorTableSize(bytes[position + 9].toInt()) + 1
        position = skipBlocks(bytes, position)
      }
      TRAILER -> {
        // A control block with no image after it is ambiguous.
        complete = delayAt < 0
        break
      }
      else -> break
    }
  }
  return if (delays.size < 2) null else GifFrames(delays.toIntArray(), bytes, plain && complete)
}

private const val EXTENSION = 0x21
private const val IMAGE = 0x2C
private const val TRAILER = 0x3B
private const val GRAPHIC_CONTROL = 0xF9
private const val COMMENT = 0xFE
private const val APPLICATION = 0xFF
private val GIF_SIGNATURES = listOf("GIF87a", "GIF89a")

/** A graphic control block of 4 bytes with no transparency and disposal 0 or 1. */
private fun isPlainControl(bytes: ByteArray, at: Int): Boolean {
  if (at + 8 > bytes.size || bytes[at + 2].toInt() != 4 || bytes[at + 7].toInt() != 0) return false
  val flags = bytes[at + 3].toInt()
  return flags and 1 == 0 && ((flags shr 2) and 7) <= 1
}

/** An image at offset 0 of the canvas size, with a color table and some LZW data. The caller has checked the 10 bytes of the descriptor. */
private fun isFullFrame(bytes: ByteArray, at: Int, canvasWidth: Int, canvasHeight: Int): Boolean {
  if (gifSide(bytes, at + 1) != 0 || gifSide(bytes, at + 3) != 0 || gifSide(bytes, at + 5) != canvasWidth || gifSide(bytes, at + 7) != canvasHeight) return false
  val flags = bytes[at + 9].toInt()
  if ((bytes[10].toInt() or flags) and 0x80 == 0) return false
  val codeSizeAt = at + 10 + colorTableSize(flags)
  return codeSizeAt + 1 < bytes.size && bytes[codeSizeAt].toInt() in 2..8 && bytes[codeSizeAt + 1].toInt() != 0
}

private fun colorTableSize(flags: Int): Int = if (flags and 0x80 != 0) 3 * (1 shl ((flags and 7) + 1)) else 0

private fun skipBlocks(bytes: ByteArray, from: Int): Int {
  var position = from
  while (position < bytes.size) {
    val length = bytes[position].toInt() and 0xFF
    position += 1 + length
    if (length == 0) break
  }
  return position
}

internal fun ratedAnimation(bytes: ByteArray, multiplier: Double, rate: Double, repeats: Repeats, executor: Executor = Dispatchers.Default.asExecutor(), check: () -> Unit = {}): RatedAnimation? {
  if (animatedFormat(bytes) != AnimatedFormat.Webp) return null
  val animation = WebpAnimation.parse(bytes)
  if (animation.frames.size < 2) return null
  val timeline = AnimationTimeline(IntArray(animation.frames.size) { frameDelayMs(animation.frames[it].durationMs) })
  val surface = BitmapSurface(animation.width, animation.height, multiplier)
  val painter = WebpPainter(animation, surface)
  check()
  val first = Bitmap.createBitmap(surface.bitmap.width, surface.bitmap.height, Bitmap.Config.ARGB_8888)
  val spare = Bitmap.createBitmap(surface.bitmap.width, surface.bitmap.height, Bitmap.Config.ARGB_8888)
  painter.paint(0, first)
  check()
  return RatedAnimation(timeline, painter, first, spare, rate, repeats, executor = executor)
}

internal fun gifPlayback(bytes: ByteArray, multiplier: Double, rate: Double, repeats: Repeats, check: () -> Unit): GifPlayback? {
  val gif = gifFrames(bytes) ?: return null
  val canvasWidth = gifSide(bytes, 6)
  val canvasHeight = gifSide(bytes, 8)
  if (canvasWidth == 0 || canvasHeight == 0) return null
  val width = scaledSide(canvasWidth, multiplier)
  val height = scaledSide(canvasHeight, multiplier)
  check()
  val painter = GifPixels(gif.bytes, width, height, gif.independent)
  // The painter opens again on its next paint, so a loaded image that never plays holds no native decoder.
  try {
    val first = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
    val spare = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
    painter.paint(0, first)
    check()
    return GifPlayback(AnimationTimeline(gif.delaysMs), painter, first, spare, rate, repeats)
  } finally {
    painter.close()
  }
}

private fun gifSide(bytes: ByteArray, at: Int): Int = (bytes[at].toInt() and 0xFF) or ((bytes[at + 1].toInt() and 0xFF) shl 8)

internal class RatedAnimationDecoder(private val result: SourceFetchResult, private val options: Options, private val admit: DecodeAdmit, private val rate: Double, private val repeats: Repeats) : Decoder {
  override suspend fun decode(): DecodeResult? {
    val bytes = result.source.source().peek().readByteArray()
    val width = (options.size.width as? Dimension.Pixels)?.px
    val height = (options.size.height as? Dimension.Pixels)?.px
    val plan = restFramePlan(bytes, width, height, options.scale) ?: return null
    val hold = admit(plan.bytes + 2 * plan.shown + bytes.size)
    try {
      val check = coroutineContext
      val animation: Drawable = withContext(Dispatchers.Default) {
        if (animatedFormat(bytes) == AnimatedFormat.Gif) gifPlayback(bytes, plan.multiplier, rate, repeats) { check.ensureActive() }
        else ratedAnimation(bytes, plan.multiplier, rate, repeats) { check.ensureActive() }
      } ?: return null
      return DecodeResult(animation.asImage(false), true)
    } finally {
      hold.close()
    }
  }

  class Factory(private val admit: DecodeAdmit, private val rate: Double, private val repeats: Repeats) : Decoder.Factory {
    override fun create(result: SourceFetchResult, options: Options, imageLoader: ImageLoader): Decoder? {
      if (rate == 1.0 && !result.source.source().peek().rangeEquals(0, GIF_MAGIC)) return null
      return RatedAnimationDecoder(result, options, admit, rate, repeats)
    }
  }
}

private val GIF_MAGIC = "GIF8".encodeUtf8()
