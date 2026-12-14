package com.noma4i.medialayer.ui

import android.graphics.Bitmap
import android.os.Looper
import android.os.SystemClock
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

  private fun playback(painter: FakePainter, repeats: Repeats = Repeats.Forever, rate: Double = 1.0, delays: IntArray = intArrayOf(100, 200, 300)): GifPlayback {
    val first = Bitmap.createBitmap(4, 4, Bitmap.Config.ARGB_8888)
    painter.frames[first] = 0
    val spare = Bitmap.createBitmap(4, 4, Bitmap.Config.ARGB_8888)
    return GifPlayback(AnimationTimeline(delays), painter, first, spare, rate, repeats).also { playbacks.add(it) }
  }

  private val even = intArrayOf(100, 100, 100)

  /** Moves the clock until it stands [phase] ms after a multiple of 100 ms. */
  private fun atPhase(phase: Long) = advance((phase - SystemClock.uptimeMillis() % 100 + 100) % 100)

  private fun assertChangesAfter(ms: Long, frame: Int, playback: GifPlayback, painter: FakePainter) {
    val before = frameOf(playback, painter)
    advance(ms - 1)
    assertEquals("1 ms before the deadline", before, frameOf(playback, painter))
    advance(1)
    assertEquals("at the deadline", frame, frameOf(playback, painter))
  }

  @Test
  fun inv_image_79_aFirstStartMovesToTheNearestMultipleOfTheDelayInBothDirections() {
    // Phase 30 moves 30 ms back, 70 moves 30 ms forward, the middle moves half a delay forward.
    listOf(0L to 100L, 30L to 70L, 49L to 51L, 50L to 150L, 70L to 130L).forEach { (phase, firstFrameMs) ->
      val painter = FakePainter()
      val playback = playback(painter, delays = even)
      atPhase(phase)
      playback.start()

      assertChangesAfter(firstFrameMs, 1, playback, painter)
      assertChangesAfter(100, 2, playback, painter)
      assertChangesAfter(100, 0, playback, painter)
      playback.stop()
    }
  }

  @Test
  fun inv_image_79_firstStartsAroundOneMultipleShareTheirDeadlines() {
    val early = FakePainter()
    val late = FakePainter()
    val first = playback(early, delays = even)
    val second = playback(late, delays = even)
    atPhase(70)
    first.start()
    atPhase(20)
    second.start()

    advance(79)
    assertEquals(0 to 0, frameOf(first, early) to frameOf(second, late))
    advance(1)
    assertEquals(1 to 1, frameOf(first, early) to frameOf(second, late))
  }

  @Test
  fun inv_image_79_aResumeAndANewRateKeepTheShiftedPosition() {
    val painter = FakePainter()
    val playback = playback(painter, delays = even)
    atPhase(70)
    playback.start()
    playback.stop()
    atPhase(20)
    playback.start()
    assertChangesAfter(130, 1, playback, painter)

    val faster = FakePainter()
    val rated = playback(faster, delays = even)
    atPhase(70)
    rated.start()
    rated.rateTo(2.0)
    assertChangesAfter(65, 1, rated, faster)

    val resumed = FakePainter()
    val back = playback(resumed, delays = even)
    atPhase(30)
    back.start()
    advance(40)
    back.stop()
    atPhase(20)
    back.start()
    assertChangesAfter(30, 1, back, resumed)
  }

  @Test
  fun inv_image_79_finiteUnevenAndRatedFirstStartsKeepTheirTime() {
    fun assertFirstFrame(ms: Long, repeats: Repeats = Repeats.Forever, rate: Double = 1.0, delays: IntArray = even) {
      val painter = FakePainter()
      val playback = playback(painter, repeats, rate, delays)
      atPhase(30)
      playback.start()
      assertChangesAfter(ms, 1, playback, painter)
      playback.stop()
    }
    assertFirstFrame(100, repeats = Repeats.Times(2))
    assertFirstFrame(100, delays = intArrayOf(100, 100, 200))
    assertFirstFrame(50, rate = 2.0)

    // The first start at another rate is used up: the next start at rate 1 does not move.
    val painter = FakePainter()
    val playback = playback(painter, rate = 2.0, delays = even)
    atPhase(30)
    playback.start()
    playback.stop()
    playback.rateTo(1.0)
    atPhase(30)
    playback.start()
    assertChangesAfter(100, 1, playback, painter)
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
