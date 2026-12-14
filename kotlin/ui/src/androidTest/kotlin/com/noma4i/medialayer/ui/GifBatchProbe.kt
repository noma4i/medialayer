package com.noma4i.medialayer.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.ColorFilter
import android.graphics.Paint
import android.graphics.PixelFormat
import android.graphics.drawable.Animatable
import android.graphics.drawable.Drawable
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.os.SystemClock
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.ceil

/**
 * Diagnostic scheduler of `-e batched true` at rate 1: one worker thread paints the next spare frame of every tile, one main callback at the earliest deadline presents the due frames.
 *
 * Tile state belongs to Main. A tick is the absolute frame number of a play, so a missed deadline jumps to the tick of the elapsed time.
 */
internal class GifBatch : AutoCloseable {
  private val thread = HandlerThread("gif-batch").apply { start() }
  private val worker = Handler(thread.looper)
  private val main = Handler(Looper.getMainLooper())
  private val tiles = mutableListOf<Tile>()
  private val failure = AtomicReference<Throwable?>()

  @Volatile
  private var closed = false

  @Volatile
  private var timerCallbacks = 0

  @Volatile
  private var wakeCallbacks = 0

  private val timer = Runnable {
    timerCallbacks += 1
    pump()
  }

  /** Posted by the worker only for a frame that is already due. */
  private val wake = Runnable {
    wakeCallbacks += 1
    pump()
  }

  fun add(timeline: AnimationTimeline, painter: FramePainter, first: Bitmap, spare: Bitmap, plays: Int?, finished: (() -> Unit)?): Drawable =
    Tile(timeline, painter, first, spare, plays, finished).also { tiles.add(it) }

  /** The counts so far; throws the first paint failure. */
  fun report(): Array<Pair<String, Any?>> {
    failure.get()?.let { throw AssertionError("a batched paint failed", it) }
    return arrayOf("timerCallbacks" to timerCallbacks, "wakeCallbacks" to wakeCallbacks, "presented" to tiles.joinToString(",") { it.presented.toString() })
  }

  /** Returns after the paints already posted to the worker. Never on Main. */
  fun drain() {
    check(!Looper.getMainLooper().isCurrentThread) { "drain would block Main" }
    val drained = CountDownLatch(1)
    check(worker.post { drained.countDown() } && drained.await(2, TimeUnit.SECONDS)) { "the batch thread did not drain" }
  }

  /** Ends the worker before the painters are closed. */
  override fun close() {
    closed = true
    main.removeCallbacks(timer)
    main.removeCallbacks(wake)
    thread.quitSafely()
    thread.join(2_000)
    check(!thread.isAlive) { "the batch thread did not stop" }
  }

  private fun pump() {
    if (closed) return
    main.removeCallbacks(timer)
    val now = SystemClock.uptimeMillis()
    var earliest = Long.MAX_VALUE
    tiles.forEach { earliest = minOf(earliest, it.step(now)) }
    if (earliest != Long.MAX_VALUE) main.postAtTime(timer, earliest)
  }

  private class Painted(val tick: Long, val generation: Int)

  private inner class Tile(
    private val timeline: AnimationTimeline,
    private val painter: FramePainter,
    first: Bitmap,
    private var spare: Bitmap,
    plays: Int?,
    private val finished: (() -> Unit)?
  ) : Drawable(), Animatable {
    private val limit = plays?.let { maxOf(it, 1).toLong() * timeline.frameCount } ?: Long.MAX_VALUE
    private val totalMs = plays?.let { maxOf(it, 1) * timeline.durationMs } ?: Long.MAX_VALUE
    private val paint = Paint(Paint.FILTER_BITMAP_FLAG)
    private var shown = first
    private var shownTick = 0L
    private var readyTick = NONE
    private var preparing = false
    private var generation = 0
    private var running = false
    private var ended = false
    private var origin = 0L
    private var position = 0L

    @Volatile
    private var painted: Painted? = null

    @Volatile
    var presented = 0
      private set

    override fun start() {
      if (running) return
      if (ended) {
        ended = false
        position = 0
        generation += 1
        readyTick = NONE
        // The shown last frame stands one tick before the new first one.
        shownTick = -1
      }
      running = true
      origin = SystemClock.uptimeMillis() - position
      pump()
    }

    override fun stop() {
      if (!running) return
      position = SystemClock.uptimeMillis() - origin
      running = false
      pump()
    }

    override fun isRunning() = running

    /** Presents a due frame, asks for the next one and returns the next deadline, or `Long.MAX_VALUE`. */
    fun step(now: Long): Long {
      painted?.let {
        painted = null
        preparing = false
        if (it.generation == generation) readyTick = it.tick
      }
      if (running && now - origin >= totalMs) {
        running = false
        ended = true
        finished?.invoke()
      }
      if (!running && !(ended && shownTick < limit - 1)) return Long.MAX_VALUE
      val tick = if (ended) limit - 1 else timeline.tickAt((now - origin).toDouble())
      var swapped = false
      // A late frame is still presented when it is newer than the shown one, so a slow worker cannot starve a tile.
      if (readyTick != NONE && readyTick <= tick) {
        if (readyTick > shownTick) {
          val next = spare
          spare = shown
          shown = next
          shownTick = readyTick
          presented += 1
          swapped = true
          invalidateSelf()
        }
        readyTick = NONE
      }
      val deadline = if (running) origin + ceil(timeline.endOf(tick)).toLong() else Long.MAX_VALUE
      if (!preparing && readyTick == NONE) {
        var wanted = if (tick > shownTick) tick else tick + 1
        // The same frame index a whole loop later needs no paint.
        if (shownTick >= 0 && frameOf(wanted) == frameOf(shownTick)) {
          shownTick = wanted
          wanted += 1
        }
        if (wanted < limit && (running || wanted <= tick)) prepare(wanted, if (wanted > tick) deadline else now, swapped)
      }
      return deadline
    }

    private fun frameOf(tick: Long) = (tick % timeline.frameCount).toInt()

    private fun prepare(tick: Long, due: Long, swapped: Boolean) {
      preparing = true
      val target = spare
      val index = frameOf(tick)
      val asked = generation
      val job = Runnable {
        try {
          painter.paint(index, target)
          painted = Painted(tick, asked)
          if (!closed && SystemClock.uptimeMillis() >= due) main.post(wake)
        } catch (error: Throwable) {
          failure.compareAndSet(null, error)
        }
      }
      // After a swap the spare is the bitmap of the last drawn frame. `invalidate` holds this main message behind the next traversal, so the write starts after the new bitmap is recorded.
      if (swapped) main.post { if (!closed) worker.post(job) } else worker.post(job)
    }

    override fun draw(canvas: Canvas) {
      canvas.drawBitmap(shown, null, bounds, paint)
    }

    override fun setAlpha(alpha: Int) {
      paint.alpha = alpha
    }

    override fun setColorFilter(colorFilter: ColorFilter?) {
      paint.colorFilter = colorFilter
    }

    @Deprecated("Deprecated in Java")
    override fun getOpacity() = PixelFormat.TRANSLUCENT

    override fun getIntrinsicWidth() = shown.width

    override fun getIntrinsicHeight() = shown.height
  }

  private companion object {
    const val NONE = -1L
  }
}
