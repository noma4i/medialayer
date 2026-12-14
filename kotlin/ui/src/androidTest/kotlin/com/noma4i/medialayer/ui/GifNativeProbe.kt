package com.noma4i.medialayer.ui

import android.graphics.Bitmap
import com.sun.jna.JNIEnv
import com.sun.jna.Library
import com.sun.jna.Native
import com.sun.jna.NativeLong
import com.sun.jna.Pointer
import com.sun.jna.ptr.PointerByReference
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.roundToInt

/** `android/imagedecoder.h` of the NDK: `int` results, `size_t` as [NativeLong]. `advanceFrame` and `rewind` exist from API 31. */
internal interface JniGraphics : Library {
  fun AImageDecoder_createFromBuffer(buffer: Pointer, length: NativeLong, outDecoder: PointerByReference): Int
  fun AImageDecoder_delete(decoder: Pointer)
  fun AImageDecoder_setTargetSize(decoder: Pointer, width: Int, height: Int): Int
  fun AImageDecoder_advanceFrame(decoder: Pointer): Int
  fun AImageDecoder_rewind(decoder: Pointer): Int
  fun AImageDecoder_decodeImage(decoder: Pointer, pixels: Pointer, stride: NativeLong, size: NativeLong): Int
}

private val jniGraphics: JniGraphics by lazy { Native.load("jnigraphics", JniGraphics::class.java) }

/** `android/bitmap.h` of the NDK: locks the pixels of a `Bitmap` for native writes. */
internal interface JniBitmap : Library {
  fun AndroidBitmap_lockPixels(env: JNIEnv, bitmap: Bitmap, addr: PointerByReference): Int
  fun AndroidBitmap_unlockPixels(env: JNIEnv, bitmap: Bitmap): Int
}

private val jniBitmap: JniBitmap by lazy { Native.load("jnigraphics", JniBitmap::class.java, mapOf(Library.OPTION_ALLOW_OBJECTS to true)) }

/** `scripts/gif-bench/gif_clock.c` as `libgifclock.so`, loaded by a `batched` painter only. */
internal object GifClockNative {
  external fun decodeFrames(decoder: Long, previous: Int, index: Int, output: ByteBuffer, stride: Int, height: Int): Int
}

private const val DECODER_SUCCESS = 0
private const val BYTES_PER_PIXEL = 4

private fun requireDecoded(call: String, result: Int) = check(result == DECODER_SUCCESS) { "$call returned $result" }

/**
 * GIF frames by `AImageDecoder` in the default format (premultiplied RGBA 8888), at the size of the GIF header or, with `cover`, scaled down to cover a `cover` x `cover` square (never up).
 *
 * The decoder blends a frame onto the previous one, so one output buffer is kept and every frame up to the asked one is decoded into it in order.
 * `direct` is a diagnostic for full-frame opaque synthetic GIFs only: skipped frames are advanced past without a decode, and the asked frame is decoded into the locked pixels of the target bitmap. It corrupts any other GIF.
 */
internal class NativeGifPainter(source: ByteArray, cover: Int? = null, private val direct: Boolean = false, private val batched: Boolean = false) : FramePainter, AutoCloseable {
  private val sourceWidth = side(source, 6)
  private val sourceHeight = side(source, 8)
  private val scale = if (cover == null) 1.0 else minOf(1.0, maxOf(cover.toDouble() / sourceWidth, cover.toDouble() / sourceHeight))
  val width = (sourceWidth * scale).roundToInt()
  val height = (sourceHeight * scale).roundToInt()
  private val stride = width * BYTES_PER_PIXEL

  @Volatile
  var paints = 0
    private set

  @Volatile
  var decodes = 0
    private set

  /** The decoder reads this memory until it is deleted. */
  private val input: ByteBuffer = ByteBuffer.allocateDirect(source.size).apply { put(source) }
  private val output: ByteBuffer? = if (direct) null else ByteBuffer.allocateDirect(stride * height).order(ByteOrder.nativeOrder())
  private val pixels: Pointer? = output?.let { Native.getDirectBufferPointer(it) }
  private var decoder: Pointer?
  private var decoded = -1

  init {
    require(!batched || !direct) { "batched needs the output buffer, not direct" }
    if (batched) System.loadLibrary("gifclock")
    val created = PointerByReference()
    requireDecoded("createFromBuffer", jniGraphics.AImageDecoder_createFromBuffer(Native.getDirectBufferPointer(input), NativeLong(source.size.toLong()), created))
    val open = checkNotNull(created.value) { "createFromBuffer returned no decoder" }
    decoder = open
    try {
      if (width != sourceWidth || height != sourceHeight) requireDecoded("setTargetSize", jniGraphics.AImageDecoder_setTargetSize(open, width, height))
    } catch (failure: Throwable) {
      close()
      throw failure
    }
  }

  @Synchronized
  override fun paint(index: Int, into: Bitmap) {
    val open = decoder ?: return
    paints += 1
    if (batched) {
      val count = GifClockNative.decodeFrames(Pointer.nativeValue(open), decoded, index, checkNotNull(output), stride, height)
      check(count >= 0) { "decodeFrames returned $count" }
      decodes += count
      decoded = index
    } else if (index < decoded) {
      requireDecoded("rewind", jniGraphics.AImageDecoder_rewind(open))
      decoded = -1
    }
    while (decoded < index) {
      if (decoded >= 0) requireDecoded("advanceFrame", jniGraphics.AImageDecoder_advanceFrame(open))
      decoded += 1
      if (!direct) decode(open, checkNotNull(pixels), stride, stride * height)
    }
    if (direct) {
      decodeInto(open, into)
    } else {
      val copy = checkNotNull(output)
      copy.rewind()
      into.copyPixelsFromBuffer(copy)
    }
  }

  private fun decode(open: Pointer, target: Pointer, rowBytes: Int, size: Int) {
    requireDecoded("decodeImage", jniGraphics.AImageDecoder_decodeImage(open, target, NativeLong(rowBytes.toLong()), NativeLong(size.toLong())))
    decodes += 1
  }

  private fun decodeInto(open: Pointer, into: Bitmap) {
    check(into.isMutable && into.config == Bitmap.Config.ARGB_8888 && into.width == width && into.height == height) { "not a mutable software $width x $height bitmap: $into" }
    val address = PointerByReference()
    requireDecoded("lockPixels", jniBitmap.AndroidBitmap_lockPixels(JNIEnv.CURRENT, into, address))
    try {
      decode(open, checkNotNull(address.value) { "lockPixels returned no address" }, into.rowBytes, into.rowBytes * into.height)
    } finally {
      requireDecoded("unlockPixels", jniBitmap.AndroidBitmap_unlockPixels(JNIEnv.CURRENT, into))
    }
  }

  @Synchronized
  override fun close() {
    decoder?.let { jniGraphics.AImageDecoder_delete(it) }
    java.lang.ref.Reference.reachabilityFence(input)
    decoder = null
  }

  private fun side(source: ByteArray, at: Int): Int = (source[at].toInt() and 0xFF) or ((source[at + 1].toInt() and 0xFF) shl 8)
}
