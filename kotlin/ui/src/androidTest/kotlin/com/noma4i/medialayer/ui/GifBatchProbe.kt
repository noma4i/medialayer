package com.noma4i.medialayer.ui

import android.graphics.Bitmap
import android.graphics.drawable.Drawable
import android.os.Handler
import android.os.Looper
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference

/** Adapter of `-e batched true` at rate 1: the tiles are production [GifPlayback]s, this class only counts them. */
internal class GifBatch : AutoCloseable {
  private val main = Handler(Looper.getMainLooper())
  private val tiles = mutableListOf<GifPlayback>()
  private val failure = AtomicReference<Throwable?>()
  private val timerBase = GifClock.timerCallbacks
  private val wakeBase = GifClock.wakeCallbacks

  fun add(timeline: AnimationTimeline, painter: FramePainter, first: Bitmap, spare: Bitmap, plays: Int?, finished: (() -> Unit)?): Drawable {
    val tile = GifPlayback(timeline, painter, first, spare, 1.0, plays?.let { Repeats.Times(it) } ?: Repeats.Forever)
    tile.onFailure { failure.compareAndSet(null, it) }
    if (finished != null) tile.onFinished(finished)
    tiles.add(tile)
    return tile
  }

  /** The counts so far; throws the first paint failure. */
  fun report(): Array<Pair<String, Any?>> {
    failure.get()?.let { throw AssertionError("a batched paint failed", it) }
    return arrayOf("timerCallbacks" to GifClock.timerCallbacks - timerBase, "wakeCallbacks" to GifClock.wakeCallbacks - wakeBase, "presented" to tiles.joinToString(",") { it.presented.toString() })
  }

  /** Returns after the paints already given to the paint thread. Never on Main. */
  fun drain() {
    check(!Looper.getMainLooper().isCurrentThread) { "drain would block Main" }
    GifClock.drain()
  }

  /** Stops every tile before the painters are closed. */
  override fun close() {
    val stopped = CountDownLatch(1)
    check(main.post { tiles.forEach { it.stop() }; stopped.countDown() } && stopped.await(2, TimeUnit.SECONDS)) { "the batch did not stop" }
    drain()
  }
}
