package com.noma4i.medialayer.ui

import android.graphics.Bitmap
import java.lang.ref.Reference
import java.nio.ByteBuffer

/** `jni/gif_clock.c` as `libgifclock.so`, loaded on first use. */
internal object GifClockNative {
  init {
    System.loadLibrary("gifclock")
  }

  external fun open(input: ByteBuffer, width: Int, height: Int): Long

  external fun decodeFrames(decoder: Long, previous: Int, index: Int, output: ByteBuffer, stride: Int, height: Int): Int

  external fun decodeBitmap(decoder: Long, previous: Int, index: Int, into: Bitmap): Int

  external fun delete(decoder: Long)
}

private const val MAXIMUM_SIDE = 16384
private const val BYTES_PER_PIXEL = 4

/**
 * GIF frames by `AImageDecoder` as premultiplied RGBA 8888 at `width` x `height`.
 *
 * The decoder blends a frame onto the previous one, so one scratch buffer is kept and every frame up to the asked one is decoded into it in order.
 * With [independent] every frame covers the whole canvas opaquely: the frames are decoded straight into the target bitmap and no scratch buffer exists.
 * The buffers and the decoder live from the first paint to [close] or a failed paint; the next paint opens them again from `source`.
 * The owner paints one frame at a time; the lock keeps a [close] from another thread out of a running decode.
 */
internal class GifPixels(private val source: ByteArray, val width: Int, val height: Int, private val independent: Boolean = false) : FramePainter, AutoCloseable {
  /** The decoder reads this memory until it is deleted. */
  private var input: ByteBuffer? = null
  private var output: ByteBuffer? = null
  private var decoder = 0L
  private var decoded = -1

  init {
    require(source.isNotEmpty()) { "no GIF bytes" }
    require(width in 1..MAXIMUM_SIDE && height in 1..MAXIMUM_SIDE) { "target $width x $height is outside 1..$MAXIMUM_SIDE" }
    require(width.toLong() * height * BYTES_PER_PIXEL <= Int.MAX_VALUE) { "target $width x $height does not fit one buffer" }
  }

  @Synchronized
  override fun paint(index: Int, into: Bitmap) {
    require(index >= 0) { "frame $index" }
    require(!into.isRecycled && into.isMutable && into.config == Bitmap.Config.ARGB_8888 && into.width == width && into.height == height) { "not a mutable software $width x $height bitmap: $into" }
    try {
      if (decoder == 0L) open()
      val pixels = output
      val count = if (pixels == null) GifClockNative.decodeBitmap(decoder, decoded, index, into)
      else GifClockNative.decodeFrames(decoder, decoded, index, pixels, width * BYTES_PER_PIXEL, height)
      Reference.reachabilityFence(input)
      check(count >= 0) { "decode returned $count" }
      decoded = index
      if (pixels != null) {
        pixels.rewind()
        into.copyPixelsFromBuffer(pixels)
      }
    } catch (failure: Throwable) {
      close()
      throw failure
    }
  }

  private fun open() {
    val bytes = ByteBuffer.allocateDirect(source.size).apply { put(source) }
    input = bytes
    output = if (independent) null else ByteBuffer.allocateDirect(width * height * BYTES_PER_PIXEL)
    decoder = GifClockNative.open(bytes, width, height)
  }

  @Synchronized
  override fun close() {
    val borrowed = input
    if (decoder != 0L) GifClockNative.delete(decoder)
    Reference.reachabilityFence(borrowed)
    decoder = 0L
    decoded = -1
    input = null
    output = null
  }
}
