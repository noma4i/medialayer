package com.noma4i.medialayer.ui

import android.os.Handler
import android.os.Looper
import android.view.Choreographer
import android.view.FrameMetrics
import android.view.View
import android.view.Window
import kotlin.math.ceil
import kotlin.math.roundToInt
import kotlin.math.roundToLong

/**
 * Diagnostic scroll of `-e scroll true`: one `scrollTo` per Choreographer frame, up and down between [lowest] and [highest], with the frame metrics of [window].
 *
 * A null [window] (`-e scrollOnly true`) collects and reports no frame metrics.
 *
 * Main only.
 */
internal class GifScrollProbe(private val window: Window?, private val grid: View, private val lowest: Int, private val highest: Int, private val refreshHz: Float) {
  private val intervalNanos = 1e9 / refreshHz
  private val durations = mutableListOf<Long>()
  private var running = false
  private var initialY = 0
  private var startedNanos = 0L
  private var lastNanos = 0L
  private var callbacks = 0
  private var scrolls = 0
  private var gaps = 0
  private var missed = 0L
  private var minY = Int.MAX_VALUE
  private var maxY = Int.MIN_VALUE
  private var deadlineMisses = 0
  private var deadlineNanos = 0L
  private var droppedReports = 0

  private val listener = window?.let {
    Window.OnFrameMetricsAvailableListener { _, metrics, dropped ->
      droppedReports += dropped
      val total = metrics.getMetric(FrameMetrics.TOTAL_DURATION)
      val deadline = metrics.getMetric(FrameMetrics.DEADLINE)
      if (metrics.getMetric(FrameMetrics.FIRST_DRAW_FRAME) == 0L && total > 0 && deadline > 0) {
        durations.add(total)
        deadlineNanos = deadline
        if (total > deadline) deadlineMisses += 1
      }
    }
  }

  private val frame = object : Choreographer.FrameCallback {
    override fun doFrame(frameTimeNanos: Long) {
      if (!running) return
      callbacks += 1
      if (startedNanos == 0L) {
        startedNanos = frameTimeNanos
      } else {
        val gap = frameTimeNanos - lastNanos
        if (gap > GAP_INTERVALS * intervalNanos) gaps += 1
        missed += maxOf(0L, (gap / intervalNanos).roundToLong() - 1)
      }
      lastNanos = frameTimeNanos
      val phase = (frameTimeNanos - startedNanos) % PERIOD_NANOS / PERIOD_NANOS.toDouble()
      val rise = if (phase < 0.5) 2 * phase else 2 - 2 * phase
      val y = lowest + (rise * (highest - lowest)).roundToInt()
      if (y != grid.scrollY) scrolls += 1
      grid.scrollTo(0, y)
      minY = minOf(minY, y)
      maxY = maxOf(maxY, y)
      Choreographer.getInstance().postFrameCallback(this)
    }
  }

  fun start() {
    initialY = grid.scrollY
    running = true
    listener?.let { window?.addOnFrameMetricsAvailableListener(it, Handler(Looper.getMainLooper())) }
    Choreographer.getInstance().postFrameCallback(frame)
  }

  /** Safe to call again. */
  fun stop() {
    if (!running) return
    running = false
    Choreographer.getInstance().removeFrameCallback(frame)
    listener?.let { window?.removeOnFrameMetricsAvailableListener(it) }
    grid.scrollTo(0, initialY)
  }

  val travelPx get() = if (callbacks == 0) 0 else maxY - minY

  val sampled get() = callbacks >= MIN_SAMPLES && scrolls >= MIN_SAMPLES && (window == null || durations.size >= MIN_SAMPLES)

  fun report(): Array<Pair<String, Any?>> {
    val scroll = arrayOf<Pair<String, Any?>>("callbacks" to callbacks, "scrolls" to scrolls, "gaps" to gaps, "missed" to missed, "travelPx" to travelPx, "hz" to refreshHz)
    if (window == null) return scroll
    val sorted = durations.sorted()
    val percentileMs = { share: Double -> if (sorted.isEmpty()) null else sorted[ceil(share * sorted.size).toInt() - 1] / 1e6 }
    return scroll + arrayOf(
      "frames" to sorted.size, "deadlineMisses" to deadlineMisses, "deadlineNs" to deadlineNanos, "droppedReports" to droppedReports,
      "p95Ms" to percentileMs(0.95), "p99Ms" to percentileMs(0.99)
    )
  }

  private companion object {
    const val PERIOD_NANOS = 2_000_000_000L
    const val GAP_INTERVALS = 1.5
    const val MIN_SAMPLES = 10
  }
}
