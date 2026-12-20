package com.noma4i.medialayer.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Movie
import android.os.Build

/**
 * GIF frames from the platform [Movie] decoder, for API 30 where `AImageDecoder` cannot rewind or advance.
 * Frame `index` is the movie at the middle of that frame (the sum of the delays before it plus half its delay, at least 1 ms), because [Movie] shows a frame for times after its start up to its end. It is drawn scaled over the whole of `into`.
 * The movie decodes on the first paint, so a painter that never paints holds no decoded GIF.
 */
@Suppress("DEPRECATION")
internal class MovieGifPainter(private val source: ByteArray, delaysMs: IntArray) : FramePainter {
  private val times = IntArray(delaysMs.size).also { times ->
    var elapsed = 0
    delaysMs.forEachIndexed { index, delay ->
      times[index] = elapsed + maxOf(1, delay / 2)
      elapsed += delay
    }
  }
  private var movie: Movie? = null

  internal fun frameTimeMs(index: Int): Int = times[index]

  @Synchronized
  override fun paint(index: Int, into: Bitmap) {
    require(index in times.indices) { "frame $index of ${times.size}" }
    require(!into.isRecycled && into.isMutable) { "not a mutable bitmap: $into" }
    val decoded = movie ?: Movie.decodeByteArray(source, 0, source.size)?.also { movie = it } ?: error("the platform cannot decode this GIF")
    check(decoded.width() > 0 && decoded.height() > 0) { "empty GIF canvas" }
    decoded.setTime(times[index])
    into.eraseColor(Color.TRANSPARENT)
    val canvas = Canvas(into)
    canvas.scale(into.width.toFloat() / decoded.width(), into.height.toFloat() / decoded.height())
    decoded.draw(canvas, 0f, 0f)
  }
}

/** The painter of GIF frames: `AImageDecoder` from API 31, [Movie] below. */
internal fun gifPainter(gif: GifFrames, width: Int, height: Int, sdk: Int = Build.VERSION.SDK_INT): FramePainter =
  if (sdk >= Build.VERSION_CODES.S) GifPixels(gif.bytes, width, height, gif.independent) else MovieGifPainter(gif.bytes, gif.delaysMs)
