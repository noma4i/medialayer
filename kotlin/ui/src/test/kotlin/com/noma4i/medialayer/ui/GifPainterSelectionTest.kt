package com.noma4i.medialayer.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config

@RunWith(MediaLayerTestRunner::class)
class GifPainterSelectionTest {
  private val gif = GifFrames(intArrayOf(100, 50, 200), ByteArray(16) { 1 }, independent = false)

  @Test
  @Config(sdk = [30])
  fun api30PlaysGifFramesFromMovie() {
    assertTrue(gifPainter(gif, 8, 8) is MovieGifPainter)
  }

  @Test
  @Config(sdk = [31])
  fun api31PlaysGifFramesFromImageDecoder() {
    val painter = gifPainter(gif, 8, 8)
    assertTrue(painter is GifPixels)
    (painter as AutoCloseable).close()
  }

  @Test
  fun movieFrameTimeIsTheMiddleOfTheFrame() {
    val painter = MovieGifPainter(gif.bytes, gif.delaysMs)
    assertEquals(listOf(50, 125, 250), (0..2).map { painter.frameTimeMs(it) })
  }

  @Test
  fun movieFrameTimeOfAOneMillisecondFrameIsAfterItsStart() {
    val painter = MovieGifPainter(gif.bytes, intArrayOf(1, 1))
    assertEquals(listOf(1, 2), (0..1).map { painter.frameTimeMs(it) })
  }
}
