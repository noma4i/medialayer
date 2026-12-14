package com.noma4i.medialayer.ui

import android.graphics.Bitmap
import android.os.Looper
import java.time.Duration
import java.util.Collections
import java.util.IdentityHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf

private class FakePainter(private val failAt: Int? = null, private val holdAt: Int? = null) : FramePainter, AutoCloseable {
  val events: MutableList<String> = Collections.synchronizedList(mutableListOf())
  val frames: MutableMap<Bitmap, Int> = Collections.synchronizedMap(IdentityHashMap())
  val entered = CountDownLatch(1)
  val release = CountDownLatch(1)

  override fun paint(index: Int, into: Bitmap) {
    if (index == holdAt && entered.count > 0) {
      entered.countDown()
      check(release.await(2, TimeUnit.SECONDS)) { "the held paint was not released" }
    }
    if (index == failAt) throw IllegalStateException("paint $index")
    frames[into] = index
    events.add("paint $index")
  }

  override fun close() {
    events.add("close")
  }
}

@RunWith(MediaLayerTestRunner::class)
class GifPlaybackTest {
  private val main = shadowOf(Looper.getMainLooper())
  private val playbacks = mutableListOf<GifPlayback>()

  @After
  fun stopAll() {
    playbacks.forEach { it.stop() }
    settle()
  }

  private fun playback(painter: FakePainter, repeats: Repeats = Repeats.Forever, rate: Double = 1.0): GifPlayback {
    val first = Bitmap.createBitmap(4, 4, Bitmap.Config.ARGB_8888)
    painter.frames[first] = 0
    val spare = Bitmap.createBitmap(4, 4, Bitmap.Config.ARGB_8888)
    return GifPlayback(AnimationTimeline(intArrayOf(100, 200, 300)), painter, first, spare, rate, repeats).also { playbacks.add(it) }
  }

  /** A paint goes Main, paint thread, Main; a second round covers the paint asked by the first one. */
  private fun settle() {
    repeat(2) {
      main.idle()
      GifClock.drain()
    }
    main.idle()
  }

  private fun advance(ms: Long) {
    settle()
    main.idleFor(Duration.ofMillis(ms))
    settle()
  }

  private fun frameOf(playback: GifPlayback, painter: FakePainter) = painter.frames.getValue(playback.shown)

  @Test
  fun framesFollowElapsedTimeAndTheRateKeepsThePosition() {
    val painter = FakePainter()
    val playback = playback(painter)
    playback.start()
    advance(99)
    assertEquals(0, frameOf(playback, painter))
    advance(1)
    assertEquals(1, frameOf(playback, painter))

    playback.rateTo(2.0)
    advance(100)

    assertEquals("100 ms at rate 1 and 100 ms at rate 2 are 300 ms", 2, frameOf(playback, painter))
  }

  @Test
  fun aStoppedPlaybackClosesThePainterSchedulesNothingAndResumesWhereItStopped() {
    val painter = FakePainter()
    val playback = playback(painter)
    playback.start()
    advance(150)
    playback.stop()
    settle()
    val events = painter.events.toList()

    assertEquals("close", events.last())
    assertEquals("no Main work is left", Duration.ZERO, main.nextScheduledTaskTime)
    advance(10_000)
    assertEquals(events, painter.events.toList())

    playback.start()
    advance(150)
    assertEquals(2, frameOf(playback, painter))
  }

  @Test
  fun aPaintInFlightAtARestartIsDiscardedAndTheCloseWaitsForIt() {
    val painter = FakePainter(holdAt = 1)
    val playback = playback(painter)
    playback.start()
    main.idle()
    assertTrue(painter.entered.await(2, TimeUnit.SECONDS))

    playback.stop()
    playback.start()
    assertEquals(0, frameOf(playback, painter))
    painter.release.countDown()
    settle()

    assertEquals(listOf("paint 1", "close"), painter.events.take(2))
    assertEquals(0, frameOf(playback, painter))
    advance(100)
    assertEquals(1, frameOf(playback, painter))
  }

  @Test
  fun aHiddenPaintFailureReachesTheNextListenerOnce() {
    val painter = FakePainter(failAt = 1, holdAt = 1)
    val playback = playback(painter)
    val stale = mutableListOf<String?>()
    try {
      playback.onFailure { stale.add(it.message) }
      playback.start()
      main.idle()
      assertTrue(painter.entered.await(2, TimeUnit.SECONDS))

      // The order in which MediaImage hides a picture: the listener leaves, then the playback stops.
      playback.onFailure(null)
      playback.stop()
    } finally {
      painter.release.countDown()
    }
    settle()

    val failures = mutableListOf<String?>()
    playback.onFailure { failures.add(it.message) }
    playback.start()
    settle()

    assertEquals(emptyList<String?>(), stale)
    assertEquals(listOf<String?>("paint 1"), failures)
    assertFalse(playback.isRunning)
    assertEquals(Duration.ZERO, main.nextScheduledTaskTime)
  }

  @Test
  fun aFiniteAnimationShowsItsLastFrameOnceBeforeItReportsTheEnd() {
    val painter = FakePainter()
    val playback = playback(painter, Repeats.Times(1), rate = 2.0)
    val shownAtEnd = mutableListOf<Int>()
    playback.onFinished { shownAtEnd.add(frameOf(playback, painter)) }
    playback.start()
    advance(50)
    advance(100)
    advance(150)

    assertEquals(listOf(2), shownAtEnd)
    assertFalse(playback.isRunning)
    assertEquals(1, painter.events.count { it == "paint 2" })
    assertEquals("close", painter.events.last())
    assertEquals(Duration.ZERO, main.nextScheduledTaskTime)
  }

  @Test
  fun aPaintErrorStopsThePlaybackAndReachesALateListenerOnce() {
    val painter = FakePainter(failAt = 1)
    val playback = playback(painter)
    playback.start()
    settle()

    assertFalse(playback.isRunning)
    val failures = mutableListOf<String?>()
    playback.onFailure { failures.add(it.message) }
    playback.onFailure { failures.add(it.message) }
    playback.start()
    advance(1_000)

    assertEquals(listOf<String?>("paint 1"), failures)
    assertFalse(playback.isRunning)
    assertEquals(listOf("close"), painter.events.toList())
    assertEquals(Duration.ZERO, main.nextScheduledTaskTime)
  }
}
