package com.noma4i.medialayer.ui

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.net.Uri
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import coil3.annotation.ExperimentalCoilApi
import coil3.decode.Decoder
import coil3.decode.ImageSource
import coil3.request.Options
import coil3.size.Size
import coil3.toBitmap
import com.noma4i.medialayer.BodyReader
import com.noma4i.medialayer.CropFractions
import com.noma4i.medialayer.FetchRequest
import com.noma4i.medialayer.FetchResponse
import com.noma4i.medialayer.Fetcher
import com.noma4i.medialayer.ImageFormat
import com.noma4i.medialayer.Kind
import com.noma4i.medialayer.MediaException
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
import java.util.Collections
import java.util.concurrent.atomic.AtomicInteger
import kotlin.math.abs
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import okio.Buffer
import okio.FileSystem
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

  /**
   * The holds of the decode budget taken and given back; a hold taken while another one is open fails the test.
   * A request above [ceiling] is refused and gives no hold.
   */
  private class Holds(private val ceiling: Long = Long.MAX_VALUE) {
    val opened = AtomicInteger()
    val closed = AtomicInteger()
    val requested: MutableList<Long> = Collections.synchronizedList(mutableListOf<Long>())
    val admit: DecodeAdmit = { bytes ->
      assertEquals("a hold of $bytes bytes overlaps another one after $requested", closed.get(), opened.get())
      requested.add(bytes)
      if (bytes > ceiling) throw MediaException.Overloaded("no room")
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

  private fun direct(data: ByteArray): ByteBuffer = ByteBuffer.allocateDirect(data.size).also { it.put(data) }

  /** Whether the platform of this device reads the size of the fixture; without it the size costs one more hold of the input. */
  private fun platformSizes(): Boolean {
    val probe = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    bytes.inputStream().use { BitmapFactory.decodeStream(it, null, probe) }
    return probe.outWidth > 0 && probe.outHeight > 0
  }

  private fun layout(): Long = HeicNative.layout(direct(bytes), bytes.size, 800, 600)

  /** The one hold of a software decode: the raster, three times the input and four bytes for every scratch pixel. */
  private fun softwareCost(raster: Long): Long {
    val scratch = layout() and 0xffff_ffffL
    assertTrue("the fixture has no layout", scratch > 0)
    return raster + 3L * bytes.size + 4L * scratch
  }

  /** The holds of a software decode after the platform refused the pixels: the size, the raster of the platform, the layout, the decode. */
  private fun refusedPlatformHolds(): List<Long> {
    val length = bytes.size.toLong()
    val size = if (platformSizes()) emptyList() else listOf(length)
    return listOf(FULL_RASTER) + size + listOf(length, softwareCost(FULL_RASTER))
  }

  /** The Coil decoder of the fixture over a platform decoder that runs [refusal] in place of a picture. */
  @OptIn(ExperimentalCoilApi::class)
  private fun admittedDecoder(holds: Holds, refusal: () -> Nothing?, calls: AtomicInteger): AdmittedDecoder {
    val source = ImageSource(Buffer().write(bytes), FileSystem.SYSTEM, InputMetadata(BytesImage(bytes)))
    val inner = Decoder {
      calls.incrementAndGet()
      refusal()
    }
    return AdmittedDecoder(inner, holds.admit, FULL_RASTER, source, Options(context, size = Size(800, 600)))
  }

  private val platformRefusals: List<Pair<String, () -> Nothing?>> =
    listOf("no picture" to { null }, "an exception" to { throw IllegalStateException("the platform refuses") })

  @Test
  fun inv_image_124_aSoftwareDecodeOfTheImageHoldsOneGrantAtATime() = runBlocking<Unit> {
    val holds = Holds()
    val attempts = softwareStillAttempts

    val picture = withTimeout(TIMEOUT_MS) { decodeImage(BytesImage(bytes), null, holds.admit) }

    assertPicture(picture, 800, 600, "decoded image")
    // The platform of this device decides which path runs, each path has its own exact holds.
    val size = if (platformSizes()) emptyList() else listOf(bytes.size.toLong())
    val software = if (softwareStillAttempts == attempts) emptyList() else listOf(bytes.size.toLong(), softwareCost(FULL_RASTER))
    val expected = size + FULL_RASTER + software
    assertEquals(expected, holds.requested)
    assertEquals(expected.size, holds.opened.get())
    assertEquals(expected.size, holds.closed.get())
  }

  @OptIn(ExperimentalCoilApi::class)
  @Test
  fun inv_image_124_aRefusingPlatformDecoderOfCoilHoldsOneGrantAtATime() = runBlocking<Unit> {
    for ((name, refusal) in platformRefusals) {
      val holds = Holds()
      val calls = AtomicInteger()
      val attempts = softwareStillAttempts

      val result = withTimeout(TIMEOUT_MS) { admittedDecoder(holds, refusal, calls).decode() }

      assertPicture(requireNotNull(result) { "$name: no picture" }.image.toBitmap(), 800, 600, name)
      val expected = refusedPlatformHolds()
      assertEquals(name, expected, holds.requested)
      assertEquals(name, expected.size, holds.opened.get())
      assertEquals(name, expected.size, holds.closed.get())
      assertEquals(name, 1, calls.get())
      assertEquals(name, attempts + 1, softwareStillAttempts)
    }
  }

  @Test
  fun inv_image_124_aRefusedSoftwareGrantStaysTypedAndIsNotTriedAgain() = runBlocking<Unit> {
    for ((name, refusal) in platformRefusals) {
      // Everything but the decode fits: the raster is the largest of the other requests.
      val holds = Holds(ceiling = FULL_RASTER)
      val calls = AtomicInteger()
      val attempts = softwareStillAttempts

      val failure = runCatching { withTimeout(TIMEOUT_MS) { admittedDecoder(holds, refusal, calls).decode() } }.exceptionOrNull()

      assertTrue("$name: $failure", failure is MediaException.Overloaded)
      val expected = refusedPlatformHolds()
      assertEquals(name, expected, holds.requested)
      assertEquals(name, expected.size - 1, holds.opened.get())
      assertEquals(name, expected.size - 1, holds.closed.get())
      assertEquals(name, 1, calls.get())
      assertEquals(name, attempts, softwareStillAttempts)
    }
  }

  @Test
  fun inv_image_124_aLayoutThatIsNotOfTheFileDrawsNothing() {
    val data = direct(bytes)
    val layout = layout()
    val output = Bitmap.createBitmap(800, 600, Bitmap.Config.ARGB_8888).apply { eraseColor(SENTINEL) }
    val untouched = output.copy(Bitmap.Config.ARGB_8888, false)
    val cleared = Bitmap.createBitmap(800, 600, Bitmap.Config.ARGB_8888)

    assertEquals(0, HeicNative.decode(data, bytes.size, 800, 600, output, 0L))
    assertTrue("no layout: the bitmap was written", untouched.sameAs(output))
    for ((name, other) in listOf("more scratch" to layout + 1, "less scratch" to layout - 1, "another orientation" to layout + (1L shl 32))) {
      output.eraseColor(SENTINEL)
      assertEquals(name, 0, HeicNative.decode(data, bytes.size, 800, 600, output, other))
      assertTrue("$name: a part of the picture is left", cleared.sameAs(output))
    }

    assertEquals(1, HeicNative.decode(data, bytes.size, 800, 600, output, layout))
    assertPicture(output, 800, 600, "layout of the file")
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
    // The layout is read under a hold of the input before the decode takes its own.
    // A platform that refuses the header sends the size through the metadata, which takes one more hold of the input.
    val length = bytes.size.toLong()
    val size = if (platformSizes()) emptyList() else listOf(length)
    val expected = size + listOf(length, softwareCost(400L * 300 * 4))
    assertEquals(expected, holds.requested)
    assertEquals(expected.size, holds.opened.get())
    assertEquals(expected.size, holds.closed.get())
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
    const val FULL_RASTER = 800L * 600 * 4
    val SENTINEL = Color.rgb(0, 255, 0)
    // The source rows at 1/6, 1/4 and 5/6 of the height.
    val UPPER = Color.rgb(213, 0, 42)
    val QUARTER = Color.rgb(191, 0, 64)
    val LOWER = Color.rgb(42, 0, 213)
  }
}
