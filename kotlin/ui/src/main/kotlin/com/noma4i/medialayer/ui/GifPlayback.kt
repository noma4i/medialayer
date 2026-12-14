package com.noma4i.medialayer.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.ColorFilter
import android.graphics.Paint
import android.graphics.PixelFormat
import android.graphics.drawable.Drawable
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit
import kotlin.math.ceil

private const val NONE = -1L
private const val IDLE_THREAD_MS = 1_000L

/**
 * The one schedule of all running [GifPlayback]s: one Main callback at the earliest deadline and one serial paint thread that expires when idle.
 *
 * Only running playbacks are retained. The active set and every playback state belong to Main.
 */
internal object GifClock {
  private val main = Handler(Looper.getMainLooper())
  private val active = ArrayList<GifPlayback>()
  private val worker = ThreadPoolExecutor(1, 1, IDLE_THREAD_MS, TimeUnit.MILLISECONDS, LinkedBlockingQueue()) { Thread(it, "medialayer-gif") }
    .apply { allowCoreThreadTimeOut(true) }

  @Volatile
  var timerCallbacks = 0
    private set

  @Volatile
  var wakeCallbacks = 0
    private set

  private val timer = Runnable {
    timerCallbacks += 1
    pump()
  }

  /** Posted by the paint thread only for a frame that is already due. */
  private val wake = Runnable {
    wakeCallbacks += 1
    pump()
  }

  fun add(playback: GifPlayback) {
    active.add(playback)
  }

  fun remove(playback: GifPlayback) {
    active.remove(playback)
  }

  fun pump() {
    main.removeCallbacks(timer)
    val now = SystemClock.uptimeMillis()
    var earliest = Long.MAX_VALUE
    // A step removes only its own playback, so the walk goes from the end.
    for (index in active.indices.reversed()) earliest = minOf(earliest, active[index].step(now))
    if (earliest != Long.MAX_VALUE) main.postAtTime(timer, earliest)
  }

  fun onMain(job: Runnable) {
    main.post(job)
  }

  fun onWorker(job: Runnable) {
    worker.execute(job)
  }

  fun wakeMain() {
    main.post(wake)
  }

  /** Returns after the jobs already given to the paint thread. */
  fun drain() {
    worker.submit {}.get(2, TimeUnit.SECONDS)
  }
}

/**
 * One animated image on the [GifClock]. A tick is the absolute frame number of a play, so a late frame follows the elapsed time.
 *
 * All methods are called on Main. The paint thread paints only [spare], one paint at a time, and after the traversal that recorded the last swap.
 * An [AutoCloseable] painter is closed on the paint thread when the playback stops, finishes or fails; a later paint reopens it.
 */
internal class GifPlayback(
  private val timeline: AnimationTimeline,
  private val painter: FramePainter,
  first: Bitmap,
  private var spare: Bitmap,
  rate: Double,
  repeats: Repeats
) : Drawable(), RepeatingAnimation {
  private class Painted(val tick: Long, val generation: Int)

  private val plays = (repeats as? Repeats.Times)?.let { maxOf(it.count, 1) }
  private val limit = plays?.let { it.toLong() * timeline.frameCount } ?: Long.MAX_VALUE
  private val totalMs = plays?.let { it * timeline.durationMs.toDouble() } ?: Double.MAX_VALUE
  private val paint = Paint(Paint.FILTER_BITMAP_FLAG)
  private var rate = playbackRateOf(rate)
  private var running = false
  private var started = false
  private var finished = false
  private var anchorAt = 0L
  private var anchorPosition = 0.0
  private var shownTick = 0L
  private var readyTick = NONE
  private var pendingTick = NONE
  private var pendingGeneration = 0
  private var preparing = false
  private var finishedCallback: (() -> Unit)? = null
  private var failureCallback: ((Throwable) -> Unit)? = null
  private var failure: Throwable? = null
  private var failureReported = false

  /** Changes on stop, restart and a new rate: work asked before is neither painted nor presented. */
  @Volatile
  private var generation = 0

  /** The time from which a finished paint has to wake Main. */
  @Volatile
  private var dueAt = Long.MAX_VALUE

  @Volatile
  private var painted: Painted? = null

  internal var shown = first
    private set

  @Volatile
  internal var presented = 0
    private set

  override fun onFinished(callback: () -> Unit) {
    finishedCallback = callback
  }

  /** `null` detaches: a failure that happens without a listener is kept for the next one. */
  fun onFailure(callback: ((Throwable) -> Unit)?) {
    failureCallback = callback
    if (failure != null) GifClock.onMain { reportFailure() }
  }

  fun rateTo(value: Double) {
    val next = playbackRateOf(value)
    if (next == rate) return
    if (!running) {
      rate = next
      return
    }
    val now = SystemClock.uptimeMillis()
    anchorPosition = positionAt(now)
    anchorAt = now
    rate = next
    discard()
    GifClock.pump()
  }

  override fun start() {
    if (running || failure != null) return
    if (finished) {
      finished = false
      anchorPosition = 0.0
      // The shown last frame stands one tick before the new first one.
      shownTick = -1
    }
    discard()
    running = true
    anchorAt = SystemClock.uptimeMillis()
    if (!started) {
      started = true
      anchorAt = sharedPhase(anchorAt)
    }
    GifClock.add(this)
    GifClock.pump()
  }

  /**
   * The anchor of the first start. An endless playback at rate 1 with equal delays takes the nearest multiple of its delay, so such
   * playbacks share their deadlines. The first frame then lasts up to half a delay more or less. A later start keeps its position.
   */
  private fun sharedPhase(now: Long): Long {
    val delay = timeline.uniformDelayMs ?: return now
    if (plays != null || rate != 1.0) return now
    return (now + delay / 2) / delay * delay
  }

  override fun stop() {
    if (!running) return
    anchorPosition = positionAt(SystemClock.uptimeMillis())
    leave()
    GifClock.pump()
  }

  override fun isRunning() = running

  private fun positionAt(now: Long): Double = anchorPosition + (now - anchorAt) * rate

  private fun discard() {
    generation += 1
    readyTick = NONE
  }

  private fun leave() {
    running = false
    discard()
    dueAt = Long.MAX_VALUE
    GifClock.remove(this)
    closePainter()
  }

  private fun closePainter() {
    val native = painter as? AutoCloseable ?: return
    GifClock.onWorker {
      try {
        native.close()
      } catch (error: Throwable) {
        GifClock.onMain { fail(error) }
      }
    }
  }

  /** Presents a due frame, asks for the next one and returns the next deadline, or `Long.MAX_VALUE`. */
  fun step(now: Long): Long {
    painted?.let {
      painted = null
      preparing = false
      if (it.generation == generation) readyTick = it.tick
    }
    val position = positionAt(now)
    val ending = position >= totalMs
    val tick = if (ending) limit - 1 else timeline.tickAt(position)
    // A late frame is still presented when it is newer than the shown one, so a slow paint cannot starve the playback.
    if (readyTick != NONE && readyTick <= tick) {
      if (readyTick > shownTick) present(readyTick)
      readyTick = NONE
    }
    val deadline = if (ending) Long.MAX_VALUE else now + ceil((timeline.endOf(tick) - position) / rate).toLong().coerceAtLeast(1)
    var asked = false
    if (!preparing && readyTick == NONE) {
      var wanted = if (tick > shownTick) tick else tick + 1
      // The same frame index a whole loop later needs no paint.
      if (shownTick >= 0 && frameOf(wanted) == frameOf(shownTick)) {
        shownTick = wanted
        wanted += 1
      }
      if (wanted < limit) {
        prepare(wanted)
        asked = true
      }
    }
    if (ending && shownTick >= limit - 1) {
      finish()
      return Long.MAX_VALUE
    }
    val overdue = preparing && (pendingGeneration != generation || pendingTick <= tick)
    dueAt = if (overdue) now else deadline
    // The paint may have ended between the read above and the new due time.
    if (overdue && !asked && painted != null) GifClock.wakeMain()
    return deadline
  }

  private fun frameOf(tick: Long) = (tick % timeline.frameCount).toInt()

  private fun present(tick: Long) {
    val next = spare
    spare = shown
    shown = next
    shownTick = tick
    presented += 1
    invalidateSelf()
  }

  private fun finish() {
    finished = true
    anchorPosition = 0.0
    leave()
    val callback = finishedCallback ?: return
    val ended = generation
    GifClock.onMain { if (generation == ended) callback() }
  }

  /** `invalidate` holds this Main message behind the next traversal, so the write into the spare starts after the new bitmap is recorded. */
  private fun prepare(tick: Long) {
    preparing = true
    pendingTick = tick
    pendingGeneration = generation
    val target = spare
    val index = frameOf(tick)
    val asked = generation
    GifClock.onMain {
      if (asked == generation) {
        GifClock.onWorker { paintInto(target, index, tick, asked) }
      } else {
        preparing = false
        if (running) GifClock.pump()
      }
    }
  }

  private fun paintInto(target: Bitmap, index: Int, tick: Long, asked: Int) {
    try {
      if (asked == generation) painter.paint(index, target)
      painted = Painted(tick, asked)
      if (SystemClock.uptimeMillis() >= dueAt) GifClock.wakeMain()
    } catch (error: Throwable) {
      GifClock.onMain { fail(error) }
    }
  }

  private fun fail(error: Throwable) {
    if (failure != null) return
    failure = error
    preparing = false
    if (running) {
      anchorPosition = positionAt(SystemClock.uptimeMillis())
      leave()
      GifClock.pump()
    } else {
      closePainter()
    }
    reportFailure()
  }

  private fun reportFailure() {
    val error = failure ?: return
    val callback = failureCallback ?: return
    if (failureReported) return
    failureReported = true
    callback(error)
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
