package com.noma4i.medialayer.ui

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.net.Uri
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.noma4i.medialayer.BodyReader
import com.noma4i.medialayer.CropFractions
import com.noma4i.medialayer.FetchRequest
import com.noma4i.medialayer.FetchResponse
import com.noma4i.medialayer.Fetcher
import com.noma4i.medialayer.ImageFormat
import com.noma4i.medialayer.Kind
import com.noma4i.medialayer.MediaLayer
import com.noma4i.medialayer.MediaPrepareIntent
import com.noma4i.medialayer.MediaPrepareJob
import com.noma4i.medialayer.MediaPrepareOutcome
import com.noma4i.medialayer.MediaSourceValue
import com.noma4i.medialayer.PhotoEdit
import com.noma4i.medialayer.PixelSize
import com.noma4i.medialayer.mediaPrepareDescriptor
import java.io.File
import java.io.InputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.atomic.AtomicInteger
import kotlin.math.abs
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/**
 * A HEIC 10-bit still of 800x600, red at the top and blue at the bottom, through every still path on a real phone.
 * A Galaxy A16 refuses its pixels in the platform decoder, a phone that decodes it takes the same paths through the platform.
 */
@RunWith(AndroidJUnit4::class)
class HeicStillDeviceTest {
  private val instrumentation = InstrumentationRegistry.getInstrumentation()
  private val context = instrumentation.targetContext
  private val directory = File(context.cacheDir, "heic-still-test")
  private val fixture = File(directory, ASSET)
  private lateinit var bytes: ByteArray
  private lateinit var media: MediaLayer

  /** The holds of the decode budget taken and given back. */
  private class Holds {
    val opened = AtomicInteger()
    val closed = AtomicInteger()
    val admit: DecodeAdmit = {
      opened.incrementAndGet()
      AutoCloseable { closed.incrementAndGet() }
    }
  }

  /** An input that fails the test when anything reads it. */
  private class Untouched(private val size: Long? = null) : ImageInput {
    override fun open(): InputStream = throw AssertionError("the input was opened")

    override fun byteCount(): Long? = size
  }

  private class FixtureFetcher(private val data: ByteArray) : Fetcher {
    override suspend fun fetch(request: FetchRequest): FetchResponse {
      var sent = false
      val body = object : BodyReader {
        override suspend fun nextChunk(): ByteArray? = if (sent) null else data.also { sent = true }

        override fun release() = Unit
      }
      return FetchResponse(200u, mapOf("Content-Length" to data.size.toString(), "Content-Type" to "image/heic"), body)
    }
  }

  @Before
  fun open() {
    directory.deleteRecursively()
    check(directory.mkdirs())
    bytes = instrumentation.context.assets.open(ASSET).use(InputStream::readBytes)
    fixture.writeBytes(bytes)
    media = runBlocking { withTimeout(TIMEOUT_MS) { MediaLayer.open(context).await() } }
  }

  @After
  fun close() {
    try {
      if (::media.isInitialized) runBlocking { withTimeout(TIMEOUT_MS) { media.close() } }
    } finally {
      directory.deleteRecursively()
    }
  }

  private fun assertNear(expected: Int, actual: Int, where: String) {
    val far = maxOf(abs(Color.red(expected) - Color.red(actual)), abs(Color.green(expected) - Color.green(actual)), abs(Color.blue(expected) - Color.blue(actual)))
    assertTrue("$where: ${Integer.toHexString(actual)} is not ${Integer.toHexString(expected)}", far <= TOLERANCE)
  }

  /** The size and two points of the gradient, which also tell that the picture is upright. */
  private fun assertPicture(bitmap: Bitmap, width: Int, height: Int, where: String) {
    assertEquals(where, width to height, bitmap.width to bitmap.height)
    assertNear(UPPER, bitmap.getPixel(width / 2, height / 6), "$where upper")
    assertNear(LOWER, bitmap.getPixel(width / 2, height * 5 / 6), "$where lower")
  }

  private fun decoded(file: File): Bitmap = requireNotNull(BitmapFactory.decodeFile(file.path)) { "${file.name} does not decode" }

  private fun header(width: Int, height: Int) =
    BitmapFactory.Options().apply {
      outWidth = width
      outHeight = height
      outMimeType = "image/heic"
    }

  @Test
  fun inv_image_124_heicDecodesFromFileUriAndBytesWithSampling() = runBlocking<Unit> {
    // `MediaLayer.open` alone installs no process layer, `MediaLayerProvider` does.
    try {
      ProcessMediaEnvironment.install(MediaEnvironment(media, null, checkNotNull(media.binding).imageLoader, media.imageStats()))
      assertPicture(MediaImageDecode.decode(fixture), 800, 600, "file")
      assertPicture(MediaImageDecode.decode(Uri.fromFile(fixture)), 800, 600, "uri")
      assertPicture(MediaImageDecode.decode(bytes), 800, 600, "bytes")
      assertPicture(MediaImageDecode.decode(fixture, 400), 400, 300, "sampled file")
      assertPicture(MediaImageDecode.decode(Uri.fromFile(fixture), 400), 400, 300, "sampled uri")
      assertPicture(MediaImageDecode.decode(bytes, 200), 200, 150, "sampled bytes")
    } finally {
      ProcessMediaEnvironment.reset()
    }
  }

  @Test
  fun inv_image_124_aLoadedHeicIsSampledAndCutToACircle() = runBlocking<Unit> {
    val loads = File(directory, "loads")
    val fetcher = FixtureFetcher(bytes)

    assertPicture(MediaImageLoad.loadBitmap(URL, loads, 400, fetcher = fetcher), 400, 300, "loaded")
    val circle = MediaImageLoad.loadBitmap(URL, loads, 200, circle = true, fetcher = fetcher)

    assertPicture(circle, 200, 200, "circle")
    assertEquals("the corner is outside the circle", 0, Color.alpha(circle.getPixel(0, 0)))
  }

  @Test
  fun inv_image_124_heicIsEncodedAgainAsJpegAndPng() = runBlocking<Unit> {
    val results = listOf(
      "layer jpeg" to media.encodeImage(bytes, ImageFormat.JPEG),
      "layer png" to media.encodeImage(bytes, ImageFormat.PNG),
      "outside jpeg" to MediaImageEncode.encode(bytes, ImageFormat.JPEG),
    )

    for ((name, result) in results) assertPicture(requireNotNull(BitmapFactory.decodeByteArray(result, 0, result.size)) { "$name does not decode" }, 800, 600, name)
  }

  @Test
  fun inv_image_124_aHeicFileIsMirrored() = runBlocking<Unit> {
    val photo = fixture.copyTo(File(directory, "mirrored.jpg"))

    mirrorJpeg(photo, 95)

    assertPicture(decoded(photo), 800, 600, "mirrored")
  }

  @Test
  fun inv_image_124_heicIsPreparedWithSizeCropAndMirror() = runBlocking<Unit> {
    val preparer = MediaPreparer(context)

    suspend fun prepared(name: String, attempt: ULong, edit: PhotoEdit): Bitmap {
      val destination = File(directory, "$name.jpg")
      val descriptor = mediaPrepareDescriptor(MediaPrepareIntent.Image(edit, 0.9, ImageFormat.JPEG))
      val outcome = preparer.run(MediaPrepareJob(attempt, fixture.path, destination.path, descriptor), {})
      assertTrue("$name: $outcome", outcome is MediaPrepareOutcome.Done)
      return decoded(destination)
    }

    assertPicture(prepared("sized", 1u, PhotoEdit(PixelSize(400u, 300u), false, null, null, false, 0u)), 400, 300, "sized")
    assertPicture(prepared("mirrored", 2u, PhotoEdit(null, false, null, null, true, 0u)), 800, 600, "mirrored")

    val upper = prepared("cropped", 3u, PhotoEdit(null, false, CropFractions(0.0, 0.0, 1.0, 0.5), null, false, 0u))
    assertEquals(800 to 300, upper.width to upper.height)
    // The middle row of the upper half is the upper quarter of the source.
    assertNear(QUARTER, upper.getPixel(400, 150), "cropped")
  }

  @Test
  fun inv_image_124_aPlaceImageOfAHeicFileLoadsThroughTheImageLoader() = runBlocking<Unit> {
    val bitmap = withTimeout(TIMEOUT_MS) { media.image(context, MediaSourceValue.file(fixture, Kind.IMAGE), 800f, 600f, 1f) }

    assertNotNull("the image loader gave no picture", bitmap)
    assertPicture(bitmap!!, 800, 600, "image loader")
  }

  @Test
  fun inv_image_124_theStillSizeIsReadFromTheMetadataWithoutDecodingPixels() {
    val attempts = softwareStillAttempts
    fun direct(data: ByteArray) = ByteBuffer.allocateDirect(data.size).also { it.put(data) }
    val whole = direct(bytes)

    assertEquals("800x600", (800L shl 32) or 600L, HeicNative.dimensions(whole, bytes.size))
    assertEquals("half of the file", 0L, HeicNative.dimensions(direct(bytes.copyOf(bytes.size / 2)), bytes.size / 2))
    assertEquals("length above the capacity", 0L, HeicNative.dimensions(whole, whole.capacity() + 1))
    assertEquals(attempts, softwareStillAttempts)
  }

  @Test
  fun inv_image_124_theSoftwareDecoderDrawsTheStillAndGivesItsBudgetBack() = runBlocking<Unit> {
    val holds = Holds()
    val attempts = softwareStillAttempts

    val raster = decodeSoftwareStill(BytesImage(bytes), null, 2, 0, 0, holds.admit)

    assertNotNull("the software decoder gave no picture", raster)
    assertEquals(1, raster!!.orientation)
    assertPicture(raster.bitmap, 400, 300, "software")
    assertEquals(attempts + 1, softwareStillAttempts)
    // A platform that refuses the header sends the size through the metadata, which takes a hold of its own.
    val platform = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    bytes.inputStream().use { BitmapFactory.decodeStream(it, null, platform) }
    val expected = if (platform.outWidth > 0 && platform.outHeight > 0) 1 else 2
    assertEquals(expected, holds.opened.get())
    assertEquals(expected, holds.closed.get())
  }

  @Test
  fun inv_image_124_theSoftwareDecoderRefusesATruncatedStill() = runBlocking<Unit> {
    val holds = Holds()

    // Half of the fixture ends inside the `mdat` box, so the coded picture is incomplete.
    assertNull(decodeSoftwareStill(BytesImage(bytes.copyOf(bytes.size / 2)), header(800, 600), 1, 0, 0, holds.admit))
    assertNull(decodeSoftwareStill(BytesImage(bytes.copyOf(12)), null, 1, 0, 0, holds.admit))

    assertEquals(holds.opened.get(), holds.closed.get())
  }

  @Test
  fun inv_image_124_onlyAnExactCameraTrailerMayFollowTheBoxes() = runBlocking<Unit> {
    val holds = Holds()

    suspend fun software(data: ByteArray) = decodeSoftwareStill(BytesImage(data), header(800, 600), 1, 0, 0, holds.admit)

    val plain = requireNotNull(software(bytes)) { "the fixture does not decode" }
    val trailer = cameraTrailer()
    val accepted = requireNotNull(software(bytes + trailer)) { "the camera trailer is refused" }
    assertTrue("the trailer changed the pixels", plain.bitmap.sameAs(accepted.bitmap))

    val refused = listOf(
      "short length" to bytes + cameraTrailer(lengthError = -1),
      "long length" to bytes + cameraTrailer(lengthError = 1),
      "cut payload" to bytes + trailer.copyOf(trailer.size - 1),
      "cut length" to bytes + trailer.copyOf(SIGNATURE.length + 2),
      "cut signature" to bytes + trailer.copyOf(SIGNATURE.length / 2),
      "unknown signature" to bytes + cameraTrailer(signature = "QTI Debug Metadatb\u0000"),
      "no NUL" to bytes + cameraTrailer(signature = SIGNATURE.dropLast(1) + " "),
      "bytes after the trailer" to bytes + trailer + byteArrayOf(0),
      "cut mdat" to bytes.copyOf(bytes.size - 1) + trailer,
    )
    for ((name, data) in refused) assertNull(name, software(data))
    assertEquals(holds.opened.get(), holds.closed.get())
  }

  /** The signature, the little-endian length of the whole trailer, then a payload. */
  private fun cameraTrailer(signature: String = SIGNATURE, lengthError: Int = 0): ByteArray {
    val name = signature.toByteArray(Charsets.US_ASCII)
    val payload = ByteArray(64) { it.toByte() }
    val length = name.size + Int.SIZE_BYTES + payload.size + lengthError
    return name + ByteBuffer.allocate(Int.SIZE_BYTES).order(ByteOrder.LITTLE_ENDIAN).putInt(length).array() + payload
  }

  @Test
  fun inv_image_124_theSoftwareDecoderRefusesInvalidAndOverLimitSizesBeforeItAllocates() = runBlocking<Unit> {
    val holds = Holds()
    val attempts = softwareStillAttempts

    for ((width, height) in listOf(0 to 600, 800 to -1, 20_000 to 600, 800 to 20_000)) {
      assertNull("${width}x$height", decodeSoftwareStill(Untouched(), header(width, height), 1, 0, 0, holds.admit))
    }
    assertNull("target over the limit", decodeSoftwareStill(Untouched(), header(800, 600), 1, 20_000, 20_000, holds.admit))
    assertNull("input over the limit", decodeSoftwareStill(Untouched(17L * 1024 * 1024), header(800, 600), 1, 0, 0, holds.admit))

    assertEquals(0, holds.opened.get())
    assertEquals(attempts, softwareStillAttempts)
  }

  @Test
  fun inv_image_124_aPlatformPictureNeverReopensTheInput() = runBlocking<Unit> {
    val holds = Holds()
    val attempts = softwareStillAttempts
    val platform = Bitmap.createBitmap(2, 2, Bitmap.Config.ARGB_8888)

    val raster = decodeStill(Untouched(), null, 1, admit = holds.admit) { platform }

    assertSame(platform, raster?.bitmap)
    assertEquals(1, raster?.orientation)
    assertEquals(0, holds.opened.get())
    assertEquals(attempts, softwareStillAttempts)
  }

  private companion object {
    const val ASSET = "heic10.heic"
    const val URL = "https://media.test/heic10.heic"
    const val SIGNATURE = "QTI Debug Metadata\u0000"
    const val TIMEOUT_MS = 30_000L
    const val TOLERANCE = 24
    // The source rows at 1/6, 1/4 and 5/6 of the height.
    val UPPER = Color.rgb(213, 0, 42)
    val QUARTER = Color.rgb(191, 0, 64)
    val LOWER = Color.rgb(42, 0, 213)
  }
}
