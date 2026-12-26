package com.noma4i.medialayer.ui

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.media.ExifInterface
import coil3.ImageLoader
import coil3.annotation.ExperimentalCoilApi
import coil3.asImage
import coil3.decode.DecodeResult
import coil3.decode.DecodeUtils
import coil3.decode.Decoder
import coil3.decode.ImageSource
import coil3.fetch.SourceFetchResult
import coil3.request.Options
import coil3.request.maxBitmapSize
import coil3.size.Dimension
import com.noma4i.medialayer.decodeCost
import com.noma4i.medialayer.photoTurn
import kotlin.math.roundToInt
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive

/** The bytes behind an image source, to read them again after the platform decoder closed its stream. */
internal class InputMetadata(val input: ImageInput) : ImageSource.Metadata()

/** [bytes] is null when the platform gives no size for a HEIC still and Coil asked for none: it is read at decode time. */
internal class AdmittedDecoder(private val inner: Decoder, private val admit: DecodeAdmit, private val bytes: Long?, private val source: ImageSource, private val options: Options) : Decoder {
  private var recovered: BitmapFactory.Options? = null

  override suspend fun decode(): DecodeResult? {
    val paid = bytes ?: recoveredBytes()
    return DecodeGrant(admit).use { grant ->
      grant.take(paid)
      var refusal: Exception? = null
      val decoded = try {
        inner.decode()
      } catch (cancelled: CancellationException) {
        throw cancelled
      } catch (refused: IllegalStateException) {
        refusal = refused
        null
      } catch (refused: ImageDecoder.DecodeException) {
        refusal = refused
        null
      }
      // Outside the catches: a failure of the software decoder never starts it again.
      decoded ?: run {
        grant.close()
        decodeSoftware(grant, paid) ?: refusal?.let { throw it }
      }
    }
  }

  @OptIn(ExperimentalCoilApi::class)
  private suspend fun recoveredBytes(): Long {
    val input = (source.metadata as? InputMetadata)?.input
    val bounds = input?.let { recoverBounds(it, probeBounds(it), admit) }
    recovered = bounds
    return imageBytes(bounds?.outWidth ?: 0, bounds?.outHeight ?: 0)
  }

  /** The software still in the size Coil asked for, upright; null when it is not for this source. [grant] is empty on entry, [paid] is what Coil's raster costs. */
  @OptIn(ExperimentalCoilApi::class)
  private suspend fun decodeSoftware(grant: DecodeGrant, paid: Long): DecodeResult? {
    val input = (source.metadata as? InputMetadata)?.input ?: return null
    val probe = recovered ?: try {
      probeBounds(input)
    } catch (cancelled: CancellationException) {
      throw cancelled
    } catch (failed: Exception) {
      return null
    }
    // Outside the catches: a refusal of the budget stays typed.
    val bounds = recoverBounds(input, probe, admit)
    if (bounds.outMimeType != "image/heic" && bounds.outMimeType != "image/heif") return null
    val tag = try {
      input.open().use { ExifInterface(it).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL) }
    } catch (cancelled: CancellationException) {
      throw cancelled
    } catch (failed: Exception) {
      return null
    }
    val storedWidth = bounds.outWidth
    val storedHeight = bounds.outHeight
    if (storedWidth <= 0 || storedHeight <= 0) return null
    val sideways = photoTurn(tag.toUInt()).rotationDegrees % 180u == 90u
    val uprightWidth = if (sideways) storedHeight else storedWidth
    val uprightHeight = if (sideways) storedWidth else storedHeight
    val target = DecodeUtils.computeDstSize(uprightWidth, uprightHeight, options.size, options.scale, options.maxBitmapSize)
    // The software decoder never enlarges.
    val multiplier = DecodeUtils.computeSizeMultiplier(uprightWidth, uprightHeight, target.first, target.second, options.scale, options.maxBitmapSize).coerceAtMost(1.0)
    val width = (storedWidth * multiplier).roundToInt().coerceIn(1, storedWidth)
    val height = (storedHeight * multiplier).roundToInt().coerceIn(1, storedHeight)
    // FILL keeps the aspect, so the raster may be larger than the box of [paid]: the software grant counts the raster it draws.
    val still = drawSoftwareStill(input, bounds, 1, width, height, grant, RasterUse(paid, !turnMatrix(tag).isIdentity)) ?: return null
    var upright: Bitmap? = null
    try {
      currentCoroutineContext().ensureActive()
      val matrix = turnMatrix(still.orientation.takeIf { it != ExifInterface.ORIENTATION_NORMAL } ?: tag)
      upright = if (matrix.isIdentity) still.bitmap else Bitmap.createBitmap(still.bitmap, 0, 0, width, height, matrix, true)
      return DecodeResult(upright.asImage(), isSampled = multiplier < 1.0)
    } finally {
      if (upright !== still.bitmap) still.bitmap.recycle()
    }
  }
}

internal class AdmittedDecoders(private val admit: DecodeAdmit, private val inner: Decoder.Factory? = null) : Decoder.Factory {
  override fun create(result: SourceFetchResult, options: Options, imageLoader: ImageLoader): Decoder? {
    val decoder = inner?.create(result, options, imageLoader) ?: imageLoader.components.newDecoder(result, options, imageLoader, 1)?.first ?: return null
    return AdmittedDecoder(decoder, admit, decodeBytes(result, options), result.source, options)
  }
}

@OptIn(ExperimentalCoilApi::class)
internal fun decodeBytes(result: SourceFetchResult, options: Options): Long? {
  val width = (options.size.width as? Dimension.Pixels)?.px
  val height = (options.size.height as? Dimension.Pixels)?.px
  val (w, h) = if (width != null && height != null) width to height else {
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeStream(result.source.source().peek().inputStream(), null, bounds)
    val input = (result.source.metadata as? InputMetadata)?.input
    if (!bounds.isSized && input != null && isHeifInput(input)) return null
    bounds.outWidth to bounds.outHeight
  }
  return imageBytes(w, h)
}

private fun imageBytes(width: Int, height: Int): Long =
  decodeCost(width.coerceAtLeast(0).toUInt(), height.coerceAtLeast(0).toUInt())?.toLong()
    ?: throw IllegalArgumentException("the image size cannot be read or is above the pixel limit")
