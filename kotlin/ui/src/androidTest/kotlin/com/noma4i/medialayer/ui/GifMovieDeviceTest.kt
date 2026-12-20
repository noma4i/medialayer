package com.noma4i.medialayer.ui

import android.graphics.Bitmap
import android.graphics.Color
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/** [MovieGifPainter] on a real device: two frames of a synthetic GIF paint at the scaled size, differ from each other and are not blank. */
@RunWith(AndroidJUnit4::class)
class GifMovieDeviceTest {
  @Test
  fun movieFramesDifferAndAreNotBlank() {
    val bytes = InstrumentationRegistry.getInstrumentation().targetContext.assets.open("movie-clock.gif").use { it.readBytes() }
    val gif = checkNotNull(gifFrames(bytes)) { "movie-clock.gif is not an animated GIF" }
    val painter = MovieGifPainter(gif.bytes, gif.delaysMs)
    val first = Bitmap.createBitmap(16, 16, Bitmap.Config.ARGB_8888)
    val second = Bitmap.createBitmap(16, 16, Bitmap.Config.ARGB_8888)
    painter.paint(0, first)
    painter.paint(1, second)
    assertEquals(16, first.width)
    assertTrue("frame 0 is blank", opaquePixels(first) > 0)
    assertTrue("frame 1 is blank", opaquePixels(second) > 0)
    assertFalse("frames 0 and 1 are equal", pixels(first).contentEquals(pixels(second)))
  }

  private fun pixels(bitmap: Bitmap): IntArray = IntArray(bitmap.width * bitmap.height).also { bitmap.getPixels(it, 0, bitmap.width, 0, 0, bitmap.width, bitmap.height) }

  private fun opaquePixels(bitmap: Bitmap): Int = pixels(bitmap).count { Color.alpha(it) != 0 }
}
