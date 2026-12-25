package com.noma4i.medialayer.ui

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import com.noma4i.medialayer.decodeCost
import java.nio.ByteBuffer
import java.util.concurrent.atomic.AtomicInteger
import kotlin.coroutines.CoroutineContext
import kotlin.coroutines.EmptyCoroutineContext
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext

private const val MAXIMUM_INPUT = 16 * 1024 * 1024
private const val MAXIMUM_TILE_PIXELS = 16L * 1024 * 1024
private const val SCRATCH_BYTES_PER_PIXEL = 4L
private const val READ_CHUNK = 64 * 1024
private const val MAXIMUM_BRANDS_BOX = 256

/** `libmlheic.so`, loaded on first use. */
internal object HeicNative {
  init {
    System.loadLibrary("mlheic")
  }

  /**
   * Draws the HEIF still in the first [length] bytes of [input] into [output]: 0 is a refusal, 1..8 is the orientation the file asks for, the pixels are not turned.
   * [width] and [height] are the stored size of the source, [output] has the target size.
   */
  external fun decode(input: ByteBuffer, length: Int, width: Int, height: Int, output: Bitmap): Int

  /** The stored size of the HEIF still in the first [length] bytes of [input], width in the high 32 bits and height in the low ones; 0 is a refusal. */
  external fun dimensions(input: ByteBuffer, length: Int): Long
}

/** A decoded still as the file stores it, with the orientation that still has to be applied. */
internal class StillRaster(val bitmap: Bitmap, val orientation: Int = 1)

private val softwareAttempts = AtomicInteger()

internal val softwareStillAttempts: Int
  get() = softwareAttempts.get()

/**
 * The platform decoder first. Only when it gives no pixels for a HEVC still, the software decoder is tried once.
 * [bounds] is the header probe the caller already made, [sample] sizes the raster when no target is given.
 * The caller holds the budget of the returned raster. Null leaves the caller with its own pixel failure.
 */
internal suspend inline fun decodeStill(
  input: ImageInput,
  bounds: BitmapFactory.Options?,
  sample: Int,
  targetWidth: Int = 0,
  targetHeight: Int = 0,
  noinline admit: DecodeAdmit?,
  platform: () -> Bitmap?,
): StillRaster? {
  val decoded = platform()
  return if (decoded != null) StillRaster(decoded) else decodeSoftwareStill(input, bounds, sample, targetWidth, targetHeight, admit)
}

internal suspend fun decodeSoftwareStill(input: ImageInput, bounds: BitmapFactory.Options?, sample: Int, targetWidth: Int, targetHeight: Int, admit: DecodeAdmit?): StillRaster? {
  var produced: StillRaster? = null
  try {
    return withContext(prepareDispatcher) {
      val context = currentCoroutineContext()
      val header = bounds ?: refusable { probeBounds(input) }?.let { recoverBounds(input, it, admit) } ?: return@withContext null
      if (header.outMimeType != "image/heic" && header.outMimeType != "image/heif") return@withContext null
      val sourceWidth = header.outWidth
      val sourceHeight = header.outHeight
      if (sourceWidth <= 0 || sourceHeight <= 0 || decodeCost(sourceWidth.toUInt(), sourceHeight.toUInt()) == null) return@withContext null
      val targeted = targetWidth > 0 && targetHeight > 0
      val step = sample.coerceAtLeast(1)
      val width = if (targeted) targetWidth else (sourceWidth + step - 1) / step
      val height = if (targeted) targetHeight else (sourceHeight + step - 1) / step
      if (decodeCost(width.toUInt(), height.toUInt()) == null) return@withContext null
      val length = refusable { stillLength(input, context) } ?: return@withContext null
      // The compressed input, up to twice its size in packets, and the planes and tables of the largest coded picture.
      val scratch = minOf(sourceWidth.toLong() * sourceHeight, MAXIMUM_TILE_PIXELS) * SCRATCH_BYTES_PER_PIXEL
      val hold = admit?.invoke(length * 3L + scratch)
      try {
        produced = refusable { decodeNative(input, length, sourceWidth, sourceHeight, width, height, context) }
        context.ensureActive()
        MediaTrace.emit("heic") { "software ${sourceWidth}x$sourceHeight to ${width}x$height bytes=$length orientation=${produced?.orientation ?: 0}" }
        produced
      } finally {
        hold?.close()
      }
    }
  } catch (cancelled: CancellationException) {
    // A drawn raster is lost both by the check above and by a cancellation on the way back from the dispatcher.
    produced?.bitmap?.recycle()
    throw cancelled
  }
}

private inline fun <T> refusable(block: () -> T?): T? =
  try {
    block()
  } catch (cancelled: CancellationException) {
    throw cancelled
  } catch (failed: Exception) {
    null
  } catch (unlinked: LinkageError) {
    null
  } catch (exhausted: OutOfMemoryError) {
    null
  }

internal fun probeBounds(input: ImageInput): BitmapFactory.Options =
  BitmapFactory.Options().apply { inJustDecodeBounds = true }.also { options -> input.open().use { BitmapFactory.decodeStream(it, null, options) } }

internal val BitmapFactory.Options.isSized: Boolean
  get() = outWidth > 0 && outHeight > 0

/**
 * [probe] itself when the platform gave a size. A platform without HEVC gives none for a HEIC still: the size is then read by `libmlheic`,
 * and the compressed input is taken from the budget first. A refused read leaves [probe] to the caller.
 */
internal suspend fun recoverBounds(input: ImageInput, probe: BitmapFactory.Options, admit: DecodeAdmit?): BitmapFactory.Options {
  if (probe.isSized || !isHeifInput(input)) return probe
  val context = currentCoroutineContext()
  val length = refusable { stillLength(input, context) } ?: return probe
  val hold = admit?.invoke(length.toLong())
  try {
    return nativeBounds(input, length, context) ?: probe
  } finally {
    hold?.close()
  }
}

/** [recoverBounds] for a caller that cannot suspend and has no budget. */
internal fun recoverBoundsNow(input: ImageInput, probe: BitmapFactory.Options): BitmapFactory.Options {
  if (probe.isSized || !isHeifInput(input)) return probe
  val length = refusable { stillLength(input, EmptyCoroutineContext) } ?: return probe
  return nativeBounds(input, length, EmptyCoroutineContext) ?: probe
}

/** Whether the `ftyp` box at the start of [input] names a HEIF still; only the start of the input is read. */
internal fun isHeifInput(input: ImageInput): Boolean =
  refusable {
    val head = ByteArray(MAXIMUM_BRANDS_BOX)
    var total = 0
    input.open().use { stream ->
      while (total < head.size) {
        val count = stream.read(head, total, head.size - total)
        if (count <= 0) break
        total += count
      }
    }
    isHeif(ByteBuffer.wrap(head, 0, total))
  } ?: false

private fun nativeBounds(input: ImageInput, length: Int, context: CoroutineContext): BitmapFactory.Options? =
  refusable {
    val bytes = readStill(input, length, context)?.takeIf(::isHeif) ?: return@refusable null
    val size = HeicNative.dimensions(bytes, length)
    val width = (size ushr 32).toInt()
    val height = size.toInt()
    if (width <= 0 || height <= 0 || decodeCost(width.toUInt(), height.toUInt()) == null) return@refusable null
    BitmapFactory.Options().apply {
      outWidth = width
      outHeight = height
      outMimeType = "image/heic"
    }
  }

/** The size of the source when it is within the input limit; an unknown size is counted by a read that stops at the limit. */
private fun stillLength(input: ImageInput, context: CoroutineContext): Int? {
  input.byteCount()?.let { known -> return if (known in 1..MAXIMUM_INPUT) known.toInt() else null }
  val chunk = ByteArray(READ_CHUNK)
  var total = 0
  input.open().use { stream ->
    while (true) {
      context.ensureActive()
      val count = stream.read(chunk)
      if (count < 0) break
      if (count == 0) return null
      total += count
      if (total > MAXIMUM_INPUT) return null
    }
  }
  return total.takeIf { it > 0 }
}

/** Exactly [length] bytes from the start of a direct buffer; a shorter or longer source is refused. */
private fun readStill(input: ImageInput, length: Int, context: CoroutineContext): ByteBuffer? {
  val bytes = ByteBuffer.allocateDirect(length)
  val chunk = ByteArray(READ_CHUNK)
  input.open().use { stream ->
    while (true) {
      context.ensureActive()
      val count = stream.read(chunk)
      if (count < 0) break
      if (count == 0 || count > bytes.remaining()) return null
      bytes.put(chunk, 0, count)
    }
  }
  if (bytes.hasRemaining()) return null
  bytes.flip()
  return bytes
}

/** An AVIF file may carry the `mif1` major brand, so an AVIF brand anywhere in the box refuses. */
private fun isHeif(bytes: ByteBuffer): Boolean {
  if (bytes.limit() < 16 || bytes.getInt(0) !in 16..bytes.limit() || bytes.getInt(4) != fourCc("ftyp")) return false
  val brand = bytes.getInt(8)
  if (brand != fourCc("heic") && brand != fourCc("heix") && brand != fourCc("heim") && brand != fourCc("heis") && brand != fourCc("mif1")) return false
  return (16..bytes.getInt(0) - 4 step 4).none { bytes.getInt(it) == fourCc("avif") || bytes.getInt(it) == fourCc("avis") }
}

private fun fourCc(name: String): Int = name.fold(0) { code, letter -> (code shl 8) or letter.code }

private fun decodeNative(input: ImageInput, length: Int, sourceWidth: Int, sourceHeight: Int, width: Int, height: Int, context: CoroutineContext): StillRaster? {
  val bytes = readStill(input, length, context) ?: return null
  if (!isHeif(bytes)) return null
  val output = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
  var drawn = false
  try {
    context.ensureActive()
    softwareAttempts.incrementAndGet()
    val orientation = HeicNative.decode(bytes, length, sourceWidth, sourceHeight, output)
    if (orientation !in 1..8) return null
    drawn = true
    return StillRaster(output, orientation)
  } finally {
    if (!drawn) output.recycle()
  }
}
