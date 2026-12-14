package com.noma4i.medialayer.ui

import android.content.Context
import android.graphics.Bitmap
import android.graphics.drawable.Drawable
import androidx.test.core.app.ApplicationProvider
import coil3.ImageLoader
import coil3.decode.DataSource
import coil3.decode.ImageSource
import coil3.fetch.SourceFetchResult
import coil3.request.ImageRequest
import coil3.request.Options
import coil3.size.Scale
import com.noma4i.medialayer.Kind
import com.noma4i.medialayer.MediaSource
import java.util.Base64
import java.util.concurrent.Executor
import okio.Buffer
import okio.FileSystem
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

private val fixtureWebp = Base64.getDecoder().decode("UklGRrQAAABXRUJQVlA4WAoAAAACAAAADwAADwAAQU5JTQYAAAAAAAAAAABBTk1GKAAAAAAAAAAAAAcAAAcAAGQAAANWUDhMDwAAAC8HwAEABxD9j/4HIqL/AQBBTk1GKAAAAAIAAAAAAAcAAAcAAGQAAAFWUDhMDwAAAC8HwAEABxD9j/4HIqL/AQBBTk1GKAAAAAQAAAAAAAcAAAcAAGQAAABWUDhMDwAAAC8HwAEABxD9j/4HIqL/AQA=")
private val fixtureGif = Base64.getDecoder().decode("R0lGODlhEAAQAIEAAAAAAP8AAAAAAAAAACH/C05FVFNDQVBFMi4wAwEAAAAh+QQJCgAAACwAAAAAEAAQAAAIMAADCBwoEIDBgwYJEkSIUOFAhgcdFoQIQGIAihUlYrS4USPGjyBDihxJsqTJkyADAgAh+QQJCgAAACwEAAAACAAIAIEAAAD/AAAAAAAAAAAIDwADCBxIsKDBgwgTKkwYEAAh+QQJCgAAACwIAAAACAAIAIEAAAD/AAAAAAAAAAAIDwADCBxIsKDBgwgTKkwYEAA7")

private fun bytesOf(vararg values: Int): ByteArray = ByteArray(values.size) { values[it].toByte() }

private val gifPalette = bytesOf(0, 0, 0, 255, 255, 255)

/** A synthetic 4 x 4 GIF for the parser; the image data is not real LZW. */
private fun gifOf(vararg parts: ByteArray, signature: String = "GIF89a", globalTable: Boolean = true): ByteArray {
  val header = signature.toByteArray() + bytesOf(4, 0, 4, 0, if (globalTable) 0x80 else 0, 0, 0)
  return parts.fold(if (globalTable) header + gifPalette else header) { all, part -> all + part } + bytesOf(0x3B)
}

private fun gifControl(flags: Int): ByteArray = bytesOf(0x21, 0xF9, 4, flags, 10, 0, 0, 0)

private fun gifImage(left: Int = 0, top: Int = 0, width: Int = 4, height: Int = 4, localTable: Boolean = false, data: ByteArray = bytesOf(2, 2, 0x4C, 0x01, 0)): ByteArray {
  val descriptor = bytesOf(0x2C, left, 0, top, 0, width, 0, height, 0, if (localTable) 0x80 else 0)
  return (if (localTable) descriptor + gifPalette else descriptor) + data
}

private val ratedPage = object : MediaSource {
  override val url = "https://o.test/rated.gif"
  override val kind = Kind.IMAGE
  override val headers = emptyMap<String, String>()
  override val size = 24 to 24
}

private class Stage {
  var now = 1000L
  val painted = mutableListOf<Int>()
  val timeline = AnimationTimeline(intArrayOf(100, 200, 300))
  private val scheduled = mutableListOf<Pair<Runnable, Long>>()
  private val callback = object : Drawable.Callback {
    override fun invalidateDrawable(who: Drawable) {}
    override fun scheduleDrawable(who: Drawable, what: Runnable, whenMs: Long) { scheduled.add(what to whenMs) }
    override fun unscheduleDrawable(who: Drawable, what: Runnable) { scheduled.removeAll { it.first === what } }
  }

  val wakeups: List<Long> get() = scheduled.map { it.second }

  fun animation(rate: Double, repeats: Repeats = Repeats.Forever): RatedAnimation =
    RatedAnimation(timeline, { index, _ -> painted.add(index) }, bitmap(), bitmap(), rate, repeats, { now }, Executor { it.run() }).also { it.callback = callback }

  fun at(elapsed: Long) {
    now = 1000 + elapsed
    fire()
    fire()
  }

  fun fire() {
    val due = scheduled.toList()
    scheduled.clear()
    due.forEach { it.first.run() }
  }

  private fun bitmap(): Bitmap = Bitmap.createBitmap(4, 4, Bitmap.Config.ARGB_8888)
}

@RunWith(MediaLayerTestRunner::class)
class RatedAnimationTest {
  private val context = ApplicationProvider.getApplicationContext<Context>()
  private val layer = RecordingLayer()

  /** Whether the decoder factory of the request takes these bytes; the sniff leaves the source unread. */
  private fun takes(request: ImageRequest, bytes: ByteArray): Boolean {
    val source = ImageSource(Buffer().write(bytes), FileSystem.SYSTEM)
    val loader = ImageLoader.Builder(context).build()
    try {
      val decoder = request.decoderFactory!!.create(SourceFetchResult(source, null, DataSource.MEMORY), Options(context), loader)
      assertArrayEquals(bytes, source.source().readByteArray())
      return decoder != null
    } finally {
      loader.shutdown()
      source.close()
    }
  }

  @Test
  fun inv_image_76_theFrameShownAtTimeTWithRateRIsTheFrameOfTheUnscaledAnimationAtTTimesR() {
    val cases = listOf(
      Triple(1.0, 99L, 0), Triple(1.0, 100L, 1), Triple(1.0, 299L, 1), Triple(1.0, 300L, 2),
      Triple(0.5, 100L, 0), Triple(0.5, 200L, 1), Triple(0.5, 600L, 2), Triple(0.5, 1200L, 0),
      Triple(2.0, 50L, 1), Triple(2.0, 150L, 2), Triple(2.0, 300L, 0), Triple(2.0, 400L, 1),
      Triple(3.0, 100L, 2), Triple(3.0, 250L, 1)
    )
    cases.forEach { (rate, elapsed, expected) ->
      val scaledStage = Stage()
      val scaled = scaledStage.animation(rate)
      scaled.start()
      scaledStage.at(elapsed)
      val plainStage = Stage()
      val plain = plainStage.animation(1.0)
      plain.start()
      plainStage.at((elapsed * rate).toLong())

      assertEquals("rate $rate at $elapsed ms", expected, scaled.shownFrame)
      assertEquals("rate $rate at $elapsed ms against the unscaled animation at ${(elapsed * rate).toLong()} ms", plain.shownFrame, scaled.shownFrame)
    }
  }

  @Test
  fun inv_image_76_aRateNotAboveZeroPlaysAtOne() {
    listOf(0.0, -2.0, Double.NaN, Double.POSITIVE_INFINITY).forEach { assertEquals(1.0, playbackRateOf(it), 0.0) }
    assertEquals(0.5, playbackRateOf(0.5), 0.0)
    val stage = Stage()
    val animation = stage.animation(0.0)
    animation.start()
    stage.at(250)

    assertEquals(1.0, animation.rate, 0.0)
    assertEquals(1, animation.shownFrame)
  }

  @Test
  fun inv_image_77_aNewRateChangesTheSpeedOfTheRunningAnimationFromWhereItIs() {
    val stage = Stage()
    val animation = stage.animation(1.0)
    animation.start()
    stage.at(100)
    assertEquals(1, animation.shownFrame)

    animation.rateTo(2.0)
    stage.at(200)

    assertEquals("100 ms at rate 1 and 100 ms at rate 2 are 300 ms of the animation", 2, animation.shownFrame)
    assertEquals(listOf(1, 2), stage.painted)
    assertTrue(playsAtRate(0.5, null))
    assertTrue("a change between two rates keeps the request", playsAtRate(2.0, null) == playsAtRate(0.5, null))
    assertFalse(playsAtRate(1.0, null))
    assertFalse(playsAtRate(0.0, null))
    assertFalse("a resting image has no rate", playsAtRate(0.5, RestFrame.First))
  }

  @Test
  fun inv_image_78_aStoppedAnimationWakesNothingAndARunningOneWakesAtTheScaledEndOfItsFrame() {
    val stage = Stage()
    val animation = stage.animation(0.5)
    animation.start()
    assertEquals("the first frame ends after 100 ms of the animation, 200 ms of the clock", listOf(1200L), stage.wakeups)

    animation.stop()
    stage.now += 10_000
    stage.fire()

    assertTrue("a stopped animation scheduled work", stage.wakeups.isEmpty())
    assertTrue("a stopped animation painted a frame", stage.painted.isEmpty())
  }

  @Test
  fun inv_image_78_theRepeatsEndAtTheScaledEndOfTheLastLoopOnTheLastFrame() {
    val stage = Stage()
    val animation = stage.animation(2.0, Repeats.Times(1))
    var ended = 0
    animation.onFinished { ended += 1 }
    animation.start()

    stage.at(299)
    assertEquals(0, ended)
    assertTrue(animation.isRunning)

    stage.at(300)
    assertEquals(1, ended)
    assertFalse(animation.isRunning)
    assertEquals("the animation rests on its last frame", 2, animation.shownFrame)
  }

  @Test
  fun inv_image_79_aPlayingGifUsesElapsedTimeAtEveryRate() {
    val plain = imageRequest(context, ratedPage, null, Scale.FIT, layer, admit = freeAdmit)
    val one = imageRequest(context, ratedPage, null, Scale.FIT, layer, admit = freeAdmit, rate = 1.0, playback = true)
    val half = imageRequest(context, ratedPage, null, Scale.FIT, layer, admit = freeAdmit, rate = 0.5, playback = true)
    val resting = imageRequest(context, ratedPage, null, Scale.FIT, layer, rest = RestFrame.Last, admit = freeAdmit, rate = 0.5, playback = true)
    val png = byteArrayOf(0x89.toByte(), 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A)

    assertNull("a request nobody plays keeps the Coil path", plain.decoderFactory)
    assertEquals(plain.data, one.data)
    assertTrue(takes(one, fixtureGif))
    assertTrue(takes(half, fixtureGif))
    assertFalse("a WebP at rate 1 stays with Coil", takes(one, fixtureWebp))
    assertFalse("a still at rate 1 stays with Coil", takes(one, png))
    assertFalse("a source shorter than the header stays with Coil", takes(one, byteArrayOf(0x47, 0x49)))
    assertTrue(takes(half, fixtureWebp))
    assertTrue(
      "a WebP at rate 1 keeps the Coil repeat count",
      imageRequest(context, ratedPage, null, Scale.FIT, layer, repeats = Repeats.Times(3), admit = freeAdmit, playback = true).extras.asMap().values.contains(2)
    )
    assertTrue("a resting image decodes its rest frame at any rate", resting.decoderFactory is RestFrameDecoder.Factory)
    val key = com.noma4i.medialayer.PixelSize(24u, 24u)
    assertNotEquals(imageMemoryKey("k", key, Scale.FIT), imageMemoryKey("k", key, Scale.FIT, rated = true))
    assertFalse(
      "the repeats of a rated image count in the drawable, not in Coil",
      imageRequest(context, ratedPage, null, Scale.FIT, layer, 0L, null, Repeats.Times(3), freeAdmit, null, 0.5).extras.asMap().values.contains(2)
    )
  }

  @Test
  fun inv_image_79_aGifNormalizesOnlyDelaysBelowTwentyMilliseconds() {
    val gif = gifFrames(fixtureGif)
    assertNotNull(gif)
    assertEquals(listOf(100, 100, 100), gif!!.delaysMs.toList())

    val control = (0 until fixtureGif.size - 2).first { fixtureGif[it] == 0x21.toByte() && fixtureGif[it + 1] == 0xF9.toByte() && fixtureGif[it + 2] == 4.toByte() }
    listOf(0 to 100, 1 to 100, 2 to 20, 3 to 30, 4 to 40).forEach { (centiseconds, expected) ->
      val source = fixtureGif.copyOf()
      source[control + 4] = centiseconds.toByte()
      source[control + 5] = 0
      val before = source.copyOf()
      val read = gifFrames(source)!!

      assertEquals("a delay of ${centiseconds * 10} ms", listOf(expected, 100, 100), read.delaysMs.toList())
      assertSame("the decoder reads the source itself", source, read.bytes)
      assertArrayEquals("the source bytes stay as they came", before, source)
    }
    val controls = (0 until fixtureGif.size - 2).filter { fixtureGif[it] == 0x21.toByte() && fixtureGif[it + 1] == 0xF9.toByte() && fixtureGif[it + 2] == 4.toByte() }
    assertNull("one frame is not an animation", gifFrames(fixtureGif.copyOf(controls[1]) + 0x3B.toByte()))
  }

  @Test
  fun inv_image_79_aGifOfFullOpaqueFramesIsReadAsIndependent() {
    val netscape = bytesOf(0x21, 0xFF, 11) + "NETSCAPE2.0".toByteArray() + bytesOf(3, 1, 0, 0, 0)
    val comment = bytesOf(0x21, 0xFE, 2, 0x68, 0x69, 0)
    val cases = listOf(
      "no control blocks" to gifOf(gifImage(), gifImage()),
      "disposal 0 and 1" to gifOf(gifControl(0), gifImage(), gifControl(1 shl 2), gifImage()),
      "loop and comment blocks" to gifOf(netscape, comment, gifImage(), gifImage()),
      "local color tables only" to gifOf(gifImage(localTable = true), gifImage(localTable = true), globalTable = false),
      "version 87a" to gifOf(gifImage(), gifImage(), signature = "GIF87a")
    )
    cases.forEach { (name, bytes) -> assertTrue(name, gifFrames(bytes)!!.independent) }
  }

  @Test
  fun inv_image_79_aGifThatMayNeedAnEarlierFrameKeepsTheComposedRoute() {
    val full = gifOf(gifImage(), gifImage())
    fun second(vararg parts: ByteArray) = gifOf(gifImage(), *parts)
    val cases = listOf(
      "narrower frame" to second(gifImage(width = 3)),
      "lower frame" to second(gifImage(height = 3)),
      "frame at a left offset" to second(gifImage(left = 1)),
      "frame at a top offset" to second(gifImage(top = 1)),
      "transparency" to second(gifControl(1), gifImage()),
      "restore to background" to second(gifControl(2 shl 2), gifImage()),
      "restore to previous" to second(gifControl(3 shl 2), gifImage()),
      "reserved disposal" to second(gifControl(4 shl 2), gifImage()),
      "two control blocks" to second(gifControl(0), gifControl(0), gifImage()),
      "control block without an image" to second(gifImage(), gifControl(0)),
      "control block of a wrong size" to second(bytesOf(0x21, 0xF9, 5, 0, 10, 0, 0, 0, 0), gifImage()),
      "plain text block" to second(bytesOf(0x21, 0x01, 1, 0, 0), gifImage()),
      "unknown extension" to second(bytesOf(0x21, 0x42, 1, 0, 0), gifImage()),
      "unknown block" to full.copyOf(full.size - 1) + bytesOf(0x00, 0x3B),
      "no trailer" to full.copyOf(full.size - 1),
      "cut inside the last frame" to full.copyOf(full.size - 3),
      "no color table" to gifOf(gifImage(), gifImage(), globalTable = false),
      "empty image data" to second(gifImage(data = bytesOf(2, 0))),
      "unknown signature" to gifOf(gifImage(), gifImage(), signature = "GIF00a"),
      "cropped and transparent fixture" to fixtureGif
    )
    cases.forEach { (name, bytes) ->
      val read = gifFrames(bytes)
      assertNotNull(name, read)
      assertFalse(name, read!!.independent)
    }
  }

  @Test
  fun inv_image_79_anAnimatedWebpPaintsItsFirstFrameAtOnceAndAStillGoesToTheNextDecoder() {
    val animation = ratedAnimation(fixtureWebp, 1.0, 0.5, Repeats.Forever, Executor { it.run() })

    assertNotNull(animation)
    assertEquals(0.5, animation!!.rate, 0.0)
    assertEquals(16, animation.intrinsicWidth)
    assertEquals(16, animation.intrinsicHeight)
    assertNull(ratedAnimation(byteArrayOf(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14), 1.0, 0.5, Repeats.Forever))
  }
}
