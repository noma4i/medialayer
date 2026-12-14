package com.noma4i.medialayer.ui

import android.app.Instrumentation
import android.graphics.Bitmap
import android.graphics.Color
import android.os.Bundle
import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

private val ASSETS = listOf("alone/clock.gif" to 200, "notes3/clock0.gif" to 42, "mix15/clock0.gif" to 100)
private const val SKIP = 7

/**
 * Args: `bitmap=compare`; without it the test is skipped. Reads synthetic GIFs from the assets and compares, pixel for pixel, the frames that
 * [GifPixels] decodes straight into the bitmap with the frames of its composed route, at full and half size. Output: `PROBE bitmap key=value` numbers.
 */
@RunWith(AndroidJUnit4::class)
class GifBitmapDeviceTest {
  private val instrumentation = InstrumentationRegistry.getInstrumentation()

  @Test
  fun directFramesEqualComposedFrames() {
    assumeTrue("pass -e bitmap compare", InstrumentationRegistry.getArguments().getString("bitmap") == "compare")
    ASSETS.forEachIndexed { asset, (name, frames) ->
      val bytes = instrumentation.targetContext.assets.open(name).use { it.readBytes() }
      val gif = checkNotNull(gifFrames(bytes)) { "asset $asset is not an animated GIF" }
      assertEquals("frames of asset $asset", frames, gif.delaysMs.size)
      assertTrue("asset $asset is not independent", gif.independent)
      val width = side(bytes, 6)
      val height = side(bytes, 8)
      listOf(1, 2).forEach { divisor -> compare(asset, bytes, width / divisor, height / divisor, frames) }
    }
  }

  private fun compare(asset: Int, bytes: ByteArray, width: Int, height: Int, frames: Int) {
    val bitmaps = mutableListOf<Bitmap>()
    val bitmap = { Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888).also { bitmaps.add(it) } }
    var compared = 0
    try {
      GifPixels(bytes, width, height, independent = false).use { composed ->
        GifPixels(bytes, width, height, independent = true).use { direct ->
          val expected = bitmap()
          val targets = listOf(bitmap(), bitmap())
          var turn = 0
          fun check(step: Int, index: Int) {
            val target = targets[turn++ % targets.size]
            // A pixel the decoder leaves unwritten stays different.
            target.eraseColor(Color.MAGENTA)
            composed.paint(index, expected)
            direct.paint(index, target)
            assertTrue("asset=$asset width=$width step=$step index=$index", expected.sameAs(target))
            compared += 1
          }
          val last = frames - 1
          (0..last).forEach { check(1, it) }
          // The same index again, into the other bitmap.
          check(2, last)
          (0..last step SKIP).forEach { check(3, it) }
          check(3, last)
          // Backwards, so both routes rewind.
          check(4, frames / 2)
          check(4, 0)
          check(4, 0)
          composed.close()
          direct.close()
          check(5, frames / 2)
          check(5, last)
        }
      }
    } finally {
      bitmaps.forEach { it.recycle() }
    }
    val line = "PROBE bitmap asset=$asset width=$width height=$height frames=$frames compared=$compared"
    Log.i("MediaLayerProbe", line)
    instrumentation.sendStatus(0, Bundle().apply { putString(Instrumentation.REPORT_KEY_STREAMRESULT, "$line\n") })
  }

  private fun side(bytes: ByteArray, at: Int): Int = (bytes[at].toInt() and 0xFF) or ((bytes[at + 1].toInt() and 0xFF) shl 8)
}
