package com.noma4i.medialayer.ui

import android.app.Instrumentation
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.Rect
import android.os.Bundle
import android.os.Debug
import android.os.Handler
import android.os.HandlerThread
import android.os.Process
import android.os.SystemClock
import android.util.Log
import android.view.PixelCopy
import android.view.View
import android.view.Window
import android.widget.FrameLayout
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.ComposeView
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.noma4i.medialayer.Kind
import com.noma4i.medialayer.MediaLayer
import com.noma4i.medialayer.MediaSourceValue
import com.noma4i.medialayer.MediaState
import java.io.File
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference
import java.util.concurrent.atomic.AtomicReferenceArray
import kotlin.math.abs
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * GIF timing of the minified UI AAR through its public API only.
 *
 * Args: `dataset=alone|notes3|mix15` (1, 3 or 15 independent files from `assets/<dataset>/`), the delay threshold sets
 * `d20|d30|d40|d50|d60|d70|d30100` (1 file) and `one15` (15 files, `period` reads `clock0.gif`), `hz=60|90`,
 * `check=cost|scroll|period|gc|rest|idle` (`rest` needs `alone`; `idle` reads `GifClock` by reflection, see `rules.pro`). Output: logcat tag `MediaLayerProbe` and the instrumentation
 * stream, lines `PROBE <name> key=value`. The center marker of every GIF is red, green, blue, yellow by quarter of its loop.
 */
@RunWith(AndroidJUnit4::class)
class GifAarTest {
  private val instrumentation = InstrumentationRegistry.getInstrumentation()
  private val context = instrumentation.targetContext
  private val failure = AtomicReference<String?>(null)
  private var animation by mutableStateOf(ImageAnimation())
  private var turn by mutableStateOf(0)
  private lateinit var states: AtomicReferenceArray<MediaState?>

  private fun probe(name: String, vararg facts: Pair<String, Any?>) {
    val line = "PROBE $name " + facts.joinToString(" ") { "${it.first}=${it.second}" }
    Log.i("MediaLayerProbe", line)
    instrumentation.sendStatus(0, Bundle().apply { putString(Instrumentation.REPORT_KEY_STREAMRESULT, "$line\n") })
  }

  private fun phaseOf(color: Int): String? {
    val red = Color.red(color) > 180
    val green = Color.green(color) > 180
    val blue = Color.blue(color) > 180
    val dark = { channel: Int -> channel < 80 }
    return when {
      red && green && dark(Color.blue(color)) -> "yellow"
      red && dark(Color.green(color)) && dark(Color.blue(color)) -> "red"
      green && dark(Color.red(color)) && dark(Color.blue(color)) -> "green"
      blue && dark(Color.red(color)) && dark(Color.green(color)) -> "blue"
      else -> null
    }
  }

  @Test
  fun acceptGifThroughThePublicApi() {
    val arguments = InstrumentationRegistry.getArguments()
    val dataset = checkNotNull(arguments.getString("dataset")) { "pass -e dataset ${COUNTS.keys.joinToString("|")}" }
    val count = checkNotNull(COUNTS[dataset]) { "dataset=$dataset" }
    val hz = checkNotNull(arguments.getString("hz")?.toFloatOrNull()?.takeIf { it == 60f || it == 90f }) { "pass -e hz 60|90" }
    val check = checkNotNull(arguments.getString("check")?.takeIf { it in CHECKS }) { "pass -e check ${CHECKS.joinToString("|")}" }
    require(check != "rest" || dataset == "alone") { "check=rest needs dataset=alone" }
    states = AtomicReferenceArray<MediaState?>(count)
    if (check == "rest") animation = ImageAnimation(playing = false, rest = RestFrame.First)

    val directory = File(context.cacheDir, "gif-aar-$dataset")
    var scenario: ActivityScenario<ComponentActivity>? = null
    var layer: MediaLayer? = null
    try {
      check(directory.isDirectory || directory.mkdirs()) { "cannot make $directory" }
      val files = List(count) { index ->
        val name = if (count == 1) "clock.gif" else "clock$index.gif"
        File(directory, name).also { file -> context.assets.open("$dataset/$name").use { input -> file.outputStream().use { input.copyTo(it) } } }
      }
      val contents = files.map { it.readBytes() }
      require(contents.indices.all { index -> (0 until index).none { contents[index].contentEquals(contents[it]) } }) { "$dataset needs distinct GIF contents" }
      val sources = files.map { MediaSourceValue.file(it, Kind.IMAGE) }

      val opened = MediaLayer.open(context)
      layer = runBlocking { withTimeout(READY_MS) { opened.await() } }
      val launched = ActivityScenario.launch(ComponentActivity::class.java).also { scenario = it }
      val views = mutableListOf<ComposeView>()
      lateinit var grid: FrameLayout
      lateinit var window: Window
      launched.onActivity { activity ->
        window = activity.window
        val display = checkNotNull(activity.display)
        val current = display.mode
        val wanted = display.supportedModes.firstOrNull { it.physicalWidth == current.physicalWidth && it.physicalHeight == current.physicalHeight && abs(it.refreshRate - hz) < 1f }
        window.attributes = window.attributes.also { if (wanted != null) it.preferredDisplayModeId = wanted.modeId else it.preferredRefreshRate = hz }
        val metrics = activity.resources.displayMetrics
        val columns = if (count == 1) 1 else 3
        val rows = count / columns
        val side = if (count == 1) minOf(metrics.widthPixels, metrics.heightPixels) / 2 else minOf(metrics.widthPixels / columns, metrics.heightPixels / (rows + 1))
        grid = FrameLayout(activity)
        sources.forEachIndexed { index, source ->
          val view = ComposeView(activity)
          view.setContent {
            MediaLayerProvider(opened) {
              key(turn) {
                MediaImage(source, Modifier.fillMaxSize(), animation = animation) { state ->
                  states.set(index, state)
                  if (state is MediaState.Failed) failure.compareAndSet(null, "tile $index $state")
                }
              }
            }
          }
          val params = FrameLayout.LayoutParams(side, side)
          params.leftMargin = (metrics.widthPixels - columns * side) / 2 + index % columns * side
          params.topMargin = (metrics.heightPixels - rows * side) / 3 + index / columns * side
          grid.addView(view, params)
          views.add(view)
        }
        activity.setContentView(grid)
      }
      awaitReady()
      SystemClock.sleep(SETTLE_MS)
      var refresh = 0f
      launched.onActivity { activity ->
        val display = checkNotNull(activity.display)
        refresh = display.refreshRate
        probe("display", "wantedHz" to hz, "refreshHz" to refresh, "modeHz" to display.mode.refreshRate)
        views.forEachIndexed { index, view ->
          val visible = Rect()
          check(view.getGlobalVisibleRect(visible) && visible.width() == view.width && visible.height() == view.height && view.width == view.height) { "tile $index is not a fully visible square: $visible size=${view.width}x${view.height}" }
        }
      }
      probe("summary", "check" to check, "dataset" to dataset, "count" to count, "tilePx" to views.first().width)

      when (check) {
        "cost" -> cost()
        "scroll" -> scroll(launched, grid, views, refresh)
        "period" -> period(window, centers(launched, views).first(), OTHER_LOOPS_MS[dataset] ?: LOOP_MS)
        "gc" -> gc(window, centers(launched, views))
        "rest" -> rest(launched, window, centers(launched, views).first())
        "idle" -> idle(launched, grid, count)
      }
      assertTrue("an image failed: ${failure.get()}", failure.get() == null)

      launched.onActivity { grid.removeAllViews() }
      instrumentation.waitForIdleSync()
    } finally {
      // Closing the scenario disposes the compositions, so the layer closes after them.
      scenario?.close()
      layer?.close()
      directory.deleteRecursively()
    }
  }

  /** Runs on the instrumentation thread, so Main stays free while the images load. */
  private fun awaitReady() {
    val deadline = SystemClock.elapsedRealtime() + READY_MS
    while (true) {
      check(failure.get() == null) { "an image failed: ${failure.get()}" }
      val missing = (0 until states.length()).filter { states.get(it) != MediaState.Ready }
      if (missing.isEmpty()) return
      check(SystemClock.elapsedRealtime() < deadline) { "no Ready in $READY_MS ms: ${missing.map { "$it=${states.get(it)}" }}" }
      SystemClock.sleep(POLL_MS)
    }
  }

  /** The center of every tile in window coordinates. */
  private fun centers(scenario: ActivityScenario<ComponentActivity>, views: List<View>): List<Pair<Int, Int>> {
    val points = mutableListOf<Pair<Int, Int>>()
    scenario.onActivity {
      views.forEach { view ->
        check(view.isHardwareAccelerated) { "the grid is not hardware accelerated" }
        val location = IntArray(2)
        view.getLocationInWindow(location)
        points.add(location[0] + view.width / 2 to location[1] + view.height / 2)
      }
    }
    return points
  }

  private fun cost() {
    val pssBefore = Debug.getPss()
    val cpuBefore = Process.getElapsedCpuTime()
    val startedAt = SystemClock.elapsedRealtime()
    SystemClock.sleep(FIXED_MS)
    val cpuAfter = Process.getElapsedCpuTime()
    val wall = SystemClock.elapsedRealtime() - startedAt
    val pssAfter = Debug.getPss()
    probe("cost", "cpuMs" to cpuAfter - cpuBefore, "wallMs" to wall, "pssBeforeKb" to pssBefore, "pssAfterKb" to pssAfter)
  }

  private fun scroll(scenario: ActivityScenario<ComponentActivity>, grid: FrameLayout, views: List<View>, refresh: Float) {
    var started: GifScrollProbe? = null
    try {
      scenario.onActivity {
        // The grid scrolls its content, so the range ends where the outer tiles reach its edges.
        val lowest = views.maxOf { view -> view.bottom } - grid.height
        val highest = views.minOf { view -> view.top }
        check(highest > lowest) { "no travel keeps all tiles visible: $lowest..$highest" }
        started = GifScrollProbe(null, grid, lowest, highest, refresh).also { it.start() }
      }
      SystemClock.sleep(FIXED_MS)
      val probed = checkNotNull(started)
      scenario.onActivity { probed.stop() }
      probe("scroll", *probed.report())
      assertTrue("the grid did not scroll enough to measure", probed.sampled && probed.travelPx > 0)
    } finally {
      started?.let { scenario.onActivity { _ -> it.stop() } }
    }
  }

  /** Copies the window every [intervalMs] on its own thread until [sample] returns true or [boundMs] passes. */
  private fun watch(window: Window, area: Rect, intervalMs: Long, boundMs: Long, begin: () -> Unit = {}, sample: (Bitmap, Long) -> Boolean): Boolean {
    val thread = HandlerThread("gif-aar-probe").apply { start() }
    val handler = Handler(thread.looper)
    val bitmap = Bitmap.createBitmap(area.width(), area.height(), Bitmap.Config.ARGB_8888)
    val done = CountDownLatch(1)
    val startedAt = SystemClock.elapsedRealtime()
    var errors = 0
    lateinit var next: Runnable
    next = Runnable {
      val requestedAt = SystemClock.elapsedRealtime()
      PixelCopy.request(window, area, bitmap, { result ->
        if (result != PixelCopy.SUCCESS) errors += 1
        if (result == PixelCopy.SUCCESS && sample(bitmap, requestedAt - startedAt)) done.countDown()
        else handler.postDelayed(next, maxOf(0L, intervalMs - (SystemClock.elapsedRealtime() - requestedAt)))
      }, handler)
    }
    try {
      handler.post(next)
      begin()
      return done.await(boundMs, TimeUnit.MILLISECONDS)
    } finally {
      // Joined before the caller reads what `sample` wrote; a copy in flight finds the looper gone.
      thread.quit()
      thread.join(JOIN_MS)
      check(!thread.isAlive) { "the probe thread did not stop" }
      probe("copies", "errors" to errors)
    }
  }

  private fun markerArea(point: Pair<Int, Int>) = Rect(point.first - 2, point.second - 2, point.first + 2, point.second + 2)

  private fun period(window: Window, point: Pair<Int, Int>, expectedMs: Long) {
    var phase: String? = null
    var redAt: Long? = null
    val cycle = mutableListOf<String>()
    val periods = mutableListOf<Long>()
    val transitions = mutableListOf<Pair<String, Long>>()
    var broken: String? = null
    val complete = watch(window, markerArea(point), PERIOD_SAMPLE_MS, PERIOD_BOUND_MS) { bitmap, at ->
      val seen = phaseOf(bitmap.getPixel(2, 2))
      if (seen != null && seen != phase) {
        transitions.add(seen to at)
        // The first seen phase is not a transition, so a cycle starts only at a later red.
        if (seen == "red" && phase != null) {
          val previous = redAt
          if (previous != null) {
            periods.add(at - previous)
            if (cycle != CYCLE) broken = "cycle ${periods.size} saw $cycle"
          }
          redAt = at
          cycle.clear()
        }
        cycle.add(seen)
        phase = seen
      }
      periods.size >= LOOPS
    }
    transitions.forEach { probe("transition", "phase" to it.first, "atMs" to it.second) }
    periods.forEachIndexed { index, ms -> probe("period", "loop" to index + 1, "ms" to ms, "expectedMs" to expectedMs) }
    assertTrue("$LOOPS periods not seen in $PERIOD_BOUND_MS ms, transitions=$transitions", complete)
    assertTrue("not a full cycle: $broken", broken == null)
  }

  private fun gc(window: Window, points: List<Pair<Int, Int>>) {
    val collections = { Debug.getRuntimeStat("art.gc.gc-count").toLong() }
    SystemClock.sleep(GC_HALF_MS)
    val before = collections()
    // libcore may defer a `System.gc()` that does not follow a `System.runFinalization()`.
    System.runFinalization()
    System.gc()
    val after = collections()
    probe("gc", "countBefore" to before, "countAfter" to after)
    assertTrue("no collection ran: gc-count $before -> $after", after > before)

    val phases = arrayOfNulls<String>(points.size)
    val changes = IntArray(points.size)
    val lastChange = LongArray(points.size)
    val decor = Rect(0, 0, window.decorView.width, window.decorView.height)
    watch(window, decor, GC_SAMPLE_MS, GC_HALF_MS) { bitmap, at ->
      points.forEachIndexed { index, point ->
        val seen = phaseOf(bitmap.getPixel(point.first, point.second))
        if (seen != null && seen != phases[index]) {
          if (phases[index] != null) {
            changes[index] += 1
            lastChange[index] = at
          }
          phases[index] = seen
        }
      }
      false
    }
    points.indices.forEach { probe("gcTile", "tile" to it, "changes" to changes[it], "lastChangeMs" to lastChange[it]) }
    // A loop is at most 6 s, so a playing tile changes its marker late in the interval too.
    assertTrue("a tile stopped after the collection: changes=${changes.toList()} lastMs=${lastChange.toList()}", points.indices.all { changes[it] >= 4 && lastChange[it] > GC_HALF_MS - LOOP_MS })
  }

  private fun rest(scenario: ActivityScenario<ComponentActivity>, window: Window, point: Pair<Int, Int>) {
    val area = markerArea(point)
    fun show(next: ImageAnimation) = scenario.onActivity {
      states.set(0, null)
      animation = next
      turn += 1
    }
    /** The phases seen from the first [from] on, until [holdMs] pass without a change after [length] of them. */
    fun sequence(from: String, length: Int, holdMs: Long, next: ImageAnimation?): List<String> {
      val seen = mutableListOf<String>()
      var changedAt = 0L
      val held = watch(window, area, PERIOD_SAMPLE_MS, PERIOD_BOUND_MS, { next?.let { show(it) } }) { bitmap, at ->
        val phase = phaseOf(bitmap.getPixel(2, 2))
        if (phase != null && phase != seen.lastOrNull() && (seen.isNotEmpty() || phase == from)) {
          seen.add(phase)
          changedAt = at
        }
        seen.size >= length && at - changedAt >= holdMs
      }
      probe("rest", "from" to from, "seen" to seen.joinToString(","), "held" to held)
      assertTrue("no steady $from sequence: $seen", held)
      awaitReady()
      return seen
    }
    assertEquals(listOf("red"), sequence("red", 1, HOLD_MS, null))
    assertEquals(listOf("yellow"), sequence("yellow", 1, HOLD_MS, ImageAnimation(playing = false, rest = RestFrame.Last)))
    // One play ends on the rest frame and stays there longer than one frame quarter.
    assertEquals(CYCLE + "red", sequence("red", CYCLE.size + 1, HOLD_MS, ImageAnimation(repeats = Repeats.Times(1), rest = RestFrame.First)))
  }

  /** `GifClock` is internal to the AAR, so it is read by name. Its state belongs to Main, and `drain` blocks. */
  private fun idle(scenario: ActivityScenario<ComponentActivity>, grid: FrameLayout, count: Int) {
    val type = Class.forName("com.noma4i.medialayer.ui.GifClock")
    val clock = checkNotNull(type.getField("INSTANCE").get(null))
    val field = { name: String -> type.getDeclaredField(name).apply { isAccessible = true } }
    val active = field("active")
    val timers = field("timerCallbacks")
    val wakes = field("wakeCallbacks")
    val drain = type.getDeclaredMethod("drain")
    fun read(): Triple<Int, Int, Int> {
      lateinit var counts: Triple<Int, Int, Int>
      instrumentation.runOnMainSync { counts = Triple((active.get(clock) as Collection<*>).size, timers.getInt(clock), wakes.getInt(clock)) }
      return counts
    }
    /** Two reads [IDLE_WINDOW_MS] apart: running playbacks at both ends and the callbacks between them. */
    fun measure(stage: String): List<Int> {
      val (activeBefore, timersBefore, wakesBefore) = read()
      SystemClock.sleep(IDLE_WINDOW_MS)
      val (activeAfter, timersAfter, wakesAfter) = read()
      val counts = listOf(activeBefore, activeAfter, timersAfter - timersBefore, wakesAfter - wakesBefore)
      probe("idle", "stage" to stage, "activeBefore" to counts[0], "activeAfter" to counts[1], "timers" to counts[2], "wakes" to counts[3], "windowMs" to IDLE_WINDOW_MS)
      return counts
    }

    val visible = measure("visible")
    assertTrue("not all $count tiles run: $visible", visible[0] == count && visible[1] == count)
    assertTrue("no timer callbacks while visible: $visible", visible[2] > 0)

    scenario.onActivity { grid.removeAllViews() }
    instrumentation.waitForIdleSync()
    drain.invoke(clock)
    instrumentation.waitForIdleSync()
    SystemClock.sleep(SETTLE_MS)
    assertEquals("work off screen: activeBefore, activeAfter, timers, wakes", listOf(0, 0, 0, 0), measure("removed"))
  }

  private companion object {
    val COUNTS = mapOf("alone" to 1, "notes3" to 3, "mix15" to 15, "d20" to 1, "d30" to 1, "d40" to 1, "d50" to 1, "d60" to 1, "d70" to 1, "d30100" to 1, "one15" to 15)
    val CHECKS = listOf("cost", "scroll", "period", "gc", "rest", "idle")
    val CYCLE = listOf("red", "green", "blue", "yellow")
    const val READY_MS = 20_000L
    const val POLL_MS = 50L
    const val SETTLE_MS = 500L
    const val FIXED_MS = 12_000L
    const val LOOP_MS = 6_000L
    /** Datasets whose loop is not [LOOP_MS]. */
    val OTHER_LOOPS_MS = mapOf("notes3" to 4_200L, "d70" to 5_880L, "d30100" to 6_240L)
    const val LOOPS = 3
    const val PERIOD_SAMPLE_MS = 25L
    const val PERIOD_BOUND_MS = 40_000L
    const val GC_HALF_MS = 30_000L
    const val GC_SAMPLE_MS = 200L
    const val HOLD_MS = 2_500L
    const val JOIN_MS = 2_000L
    const val IDLE_WINDOW_MS = 1_500L
  }
}
