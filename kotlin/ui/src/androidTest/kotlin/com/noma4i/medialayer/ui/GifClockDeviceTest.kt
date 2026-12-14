package com.noma4i.medialayer.ui

import android.app.Instrumentation
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.Rect
import android.graphics.drawable.AnimatedImageDrawable
import android.graphics.drawable.Animatable
import android.graphics.drawable.Drawable
import android.os.Bundle
import android.os.Debug
import android.os.Handler
import android.os.HandlerThread
import android.os.Process
import android.os.SystemClock
import android.util.Log
import android.view.PixelCopy
import android.view.View
import android.widget.FrameLayout
import android.widget.ImageView
import androidx.activity.ComponentActivity
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import coil3.ImageLoader
import coil3.asDrawable
import coil3.gif.AnimatedImageDecoder
import coil3.gif.onAnimationEnd
import coil3.gif.repeatCount
import coil3.request.CachePolicy
import coil3.request.ImageRequest
import coil3.request.SuccessResult
import coil3.size.Scale
import coil3.size.Size
import java.io.File
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLongArray
import kotlin.math.abs
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Measures the displayed loop period of `cacheDir/clock.gif` made by `scripts/gif_clock_fixture.py`.
 *
 * Args: `mode=coil|rated|ndk|selective` (`rated` plays a GIF with the product [GifPlayback] and a WebP with [RatedAnimation]; `ndk` is the [RatedAnimation] clock with [NativeGifPainter] frames; `selective` takes `ndk` for a tile with any normalized delay under 60 ms and `coil` for the others), `count=1|4|3|15` (3 and 15 read `cacheDir/clock0.gif`..`clock{count-1}.gif`: distinct contents, equal loop duration, 3 columns), optional `endOnly=true` (times 2 full plays by the end callbacks, no PixelCopy), `fixedMs=N` (without `endOnly`: plays forever for N ms and reports the cost, no PixelCopy), `hz=60` (asks the test window for the display mode of that rate at the current resolution), `side=540` (`coil|ndk|selective` only: decodes scaled down to cover that square), `direct=true` (`ndk` only, full-frame opaque synthetic GIFs only: skipped frames are not decoded), `batched=true` (`ndk` without `direct`: [GifBatch] schedules all tiles and one `libgifclock.so` call decodes the frames of a paint),`dataset=notes3|mix15|alone` (reads the same file names from `assets/<dataset>/` instead of `cacheDir`), `gcStress=true` (`ndk` with `fixedMs` of 60000 or more only: collects garbage at mid interval and requires every painter to decode after it), `scroll=true` (`fixedMs` with `count` 3 or 15 without `gcStress`: [GifScrollProbe] scrolls the grid on every frame within the travel that keeps all tiles visible), `scrollOnly=true` (needs `scroll=true`: no frame metrics, no CPU or PSS snapshots, no `cost` line, so only the frame callback observes the scroll), `checkStopped=true` (`batched` with `fixedMs`: after stop and detach requires every paint and scheduler count to stay for 1 s). Output: logcat tag `MediaLayerProbe` and the instrumentation stream, lines `PROBE <name> key=value`.
 */
@RunWith(AndroidJUnit4::class)
class GifClockDeviceTest {
  private val instrumentation = InstrumentationRegistry.getInstrumentation()
  private val context = instrumentation.targetContext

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

  /** With `finished` each tile plays 2 times and reports its index once; without it the tiles loop forever. */
  private fun decode(mode: String, sources: List<ByteArray>, tileDelays: List<IntArray>, painters: MutableList<NativeGifPainter>, side: Int?, direct: Boolean, batch: GifBatch?, finished: ((Int) -> Unit)? = null): List<Drawable> = runBlocking(Dispatchers.Default) {
    if (mode == "ndk") return@runBlocking sources.mapIndexed { index, bytes -> nativeAnimation(bytes, painters, index, side, direct, finished, batch) }
    if (mode == "rated") return@runBlocking sources.mapIndexed { index, bytes ->
      val repeats = if (finished == null) Repeats.Forever else Repeats.Times(PLAYS)
      val animation: Drawable = checkNotNull(if (animatedFormat(bytes) == AnimatedFormat.Gif) gifPlayback(bytes, 1.0, 1.0, repeats) {} else ratedAnimation(bytes, 1.0, 1.0, repeats))
      if (finished != null) (animation as RepeatingAnimation).onFinished { finished(index) }
      animation
    }
    val loader = ImageLoader.Builder(context).components { add(AnimatedImageDecoder.Factory()) }.memoryCache(null).diskCache(null).build()
    try {
      sources.mapIndexed { index, bytes ->
        if (mode == "selective") {
          val minDelay = tileDelays[index].min()
          val native = minDelay < SELECTIVE_BELOW_MS
          probe("selection", "tile" to index, "path" to if (native) "ndk" else "coil", "minDelayMs" to minDelay)
          if (native) return@mapIndexed nativeAnimation(bytes, painters, index, side, direct, finished)
        }
        val builder = ImageRequest.Builder(context).data(bytes).size(Size.ORIGINAL).memoryCachePolicy(CachePolicy.DISABLED).diskCachePolicy(CachePolicy.DISABLED).repeatCount(if (finished == null) AnimatedImageDrawable.REPEAT_INFINITE else PLAYS - 1)
        if (finished != null) builder.onAnimationEnd { finished(index) }
        if (side != null) builder.size(side, side).scale(Scale.FILL)
        val request = builder.build()
        val result = withTimeout(10_000) { loader.execute(request) }
        val drawable = checkNotNull((result as? SuccessResult)?.image?.asDrawable(context.resources)) { "coil returned $result" }
        // Coil 3.6.3 AnimatedImageDecoder wraps AnimatedImageDrawable in coil3.size.ScaleDrawable, an Animatable.
        // The wrapper is what the product renders, so it is kept; the request repeatCount sets the repeats.
        check(drawable is AnimatedImageDrawable || (drawable is Animatable && drawable.javaClass.name == "coil3.size.ScaleDrawable")) { "coil returned $result drawable=$drawable" }
        probe("drawable", "class" to drawable.javaClass.name)
        drawable
      }
    } finally {
      loader.shutdown()
    }
  }

  /** Every opened painter goes to `painters` at once, so the caller closes it when a later step fails. */
  private fun nativeAnimation(bytes: ByteArray, painters: MutableList<NativeGifPainter>, index: Int, side: Int?, direct: Boolean, finished: ((Int) -> Unit)?, batch: GifBatch? = null): Drawable {
    val gif = checkNotNull(gifFrames(bytes)) { "clock.gif is not an animated GIF" }
    val painter = NativeGifPainter(gif.bytes, side, direct, batch != null).also { painters.add(it) }
    val first = Bitmap.createBitmap(painter.width, painter.height, Bitmap.Config.ARGB_8888)
    val spare = Bitmap.createBitmap(painter.width, painter.height, Bitmap.Config.ARGB_8888)
    painter.paint(0, first)
    if (batch != null) return batch.add(AnimationTimeline(gif.delaysMs), painter, first, spare, if (finished == null) null else PLAYS, finished?.let { { it(index) } })
    val animation = RatedAnimation(AnimationTimeline(gif.delaysMs), painter, first, spare, 1.0, if (finished == null) Repeats.Forever else Repeats.Times(PLAYS))
    if (finished != null) animation.onFinished { finished(index) }
    return animation
  }

  @Test
  fun measureGifClock() {
    val painters = mutableListOf<NativeGifPainter>()
    val batch = lazy { GifBatch() }
    try {
      measure(painters, batch)
    } finally {
      // The batch worker reads the painters, so it ends first.
      if (batch.isInitialized()) batch.value.close()
      painters.forEach { it.close() }
      if (InstrumentationRegistry.getArguments().getString("gcStress") == "true") probe("closed", "painters" to painters.size)
    }
  }

  private fun measure(painters: MutableList<NativeGifPainter>, batches: Lazy<GifBatch>) {
    val arguments = InstrumentationRegistry.getArguments()
    val mode = arguments.getString("mode").orEmpty()
    assumeTrue("pass -e mode coil|rated|ndk|selective", mode.isNotEmpty())
    val count = checkNotNull(arguments.getString("count")?.toIntOrNull()) { "pass -e count 1|4|3|15" }
    require(mode == "coil" || mode == "rated" || mode == "ndk" || mode == "selective") { "mode=$mode" }
    require(count == 1 || count == 4 || count == 3 || count == 15) { "count=$count" }
    val independent = count == 3 || count == 15
    val hz = arguments.getString("hz")?.let { checkNotNull(it.toFloatOrNull()) { "hz=$it" } }
    val side = arguments.getString("side")?.let { checkNotNull(it.toIntOrNull()) { "side=$it" } }
    require(side == null || (side > 0 && mode != "rated")) { "side=$side mode=$mode" }
    val direct = arguments.getString("direct") == "true"
    require(!direct || mode == "ndk") { "direct needs mode=ndk, mode=$mode" }
    val batched = arguments.getString("batched") == "true"
    require(!batched || (mode == "ndk" && !direct)) { "batched needs mode=ndk without direct, mode=$mode direct=$direct" }
    val dataset = arguments.getString("dataset")
    require(dataset == null || dataset in DATASETS) { "dataset=$dataset" }
    val fixture = { name: String -> if (dataset == null) File(context.cacheDir, name).readBytes() else context.assets.open("$dataset/$name").use { it.readBytes() } }
    val sources = if (independent) List(count) { fixture("clock$it.gif") } else fixture("clock.gif").let { bytes -> List(count) { bytes } }
    val tileDelays = sources.mapIndexed { index, bytes -> checkNotNull(gifFrames(bytes)) { "the GIF of tile $index is not animated" }.delaysMs }
    val delays = tileDelays.first()
    tileDelays.forEachIndexed { index, tile -> probe("source", "tile" to index, "frames" to tile.size, "durationMs" to tile.sum(), "bytes" to sources[index].size) }
    if (independent) {
      require(sources.indices.all { index -> (0 until index).none { sources[index].contentEquals(sources[it]) } }) { "count=$count needs distinct GIF contents" }
      require(tileDelays.all { it.sum() == delays.sum() }) { "count=$count needs equal loop durations, got ${tileDelays.map { it.sum() }}" }
    } else {
      probe("expected", "mode" to mode, "count" to count, "bytes" to sources.first().size, "frames" to delays.size, "durationMs" to delays.sum(), "delaysMs" to delays.joinToString(","))
    }
    val endOnly = arguments.getString("endOnly") == "true"
    val fixedMs = arguments.getString("fixedMs")?.let { checkNotNull(it.toLongOrNull()?.takeIf { value -> value > 0 }) { "fixedMs=$it" } }
    require(fixedMs == null || !endOnly) { "fixedMs needs endOnly=false" }
    val gcStress = arguments.getString("gcStress") == "true"
    require(!gcStress || (mode == "ndk" && fixedMs != null && fixedMs >= GC_STRESS_MIN_MS)) { "gcStress needs mode=ndk and fixedMs>=$GC_STRESS_MIN_MS, mode=$mode fixedMs=$fixedMs" }
    val scroll = arguments.getString("scroll") == "true"
    require(!scroll || (independent && fixedMs != null && !gcStress)) { "scroll needs fixedMs and count 3 or 15 without gcStress, count=$count fixedMs=$fixedMs gcStress=$gcStress" }
    val scrollOnly = arguments.getString("scrollOnly") == "true"
    require(!scrollOnly || scroll) { "scrollOnly needs scroll=true" }
    val checkStopped = arguments.getString("checkStopped") == "true"
    require(!checkStopped || (batched && fixedMs != null)) { "checkStopped needs batched=true and fixedMs, batched=$batched fixedMs=$fixedMs" }
    val endedAt = AtomicLongArray(count)
    val ended = CountDownLatch(count)
    val finished = { index: Int -> if (endedAt.compareAndSet(index, 0L, SystemClock.elapsedRealtime())) ended.countDown() }
    val batch = if (batched) batches.value else null
    val drawables = decode(mode, sources, tileDelays, painters, side, direct, batch, if (endOnly) finished else null)
    probe("options", "hz" to hz, "side" to side, "direct" to direct)
    if (batched) probe("batched", "batched" to true)
    drawables.forEachIndexed { index, drawable -> probe("intrinsic", "tile" to index, "width" to drawable.intrinsicWidth, "height" to drawable.intrinsicHeight) }
    val paintCounts = {
      if (painters.isNotEmpty()) probe("paints", "paints" to painters.sumOf { it.paints }, "decodes" to painters.sumOf { it.decodes })
      if (batch != null) probe("batch", *batch.report())
    }

    ActivityScenario.launch(ComponentActivity::class.java).use { scenario ->
      val views = mutableListOf<ImageView>()
      scenario.onActivity { activity ->
        if (hz != null) {
          val display = checkNotNull(activity.display)
          val current = display.mode
          val wanted = display.supportedModes.firstOrNull { it.physicalWidth == current.physicalWidth && it.physicalHeight == current.physicalHeight && abs(it.refreshRate - hz) < 1f }
          activity.window.attributes = activity.window.attributes.also { if (wanted != null) it.preferredDisplayModeId = wanted.modeId else it.preferredRefreshRate = hz }
        }
        val metrics = activity.resources.displayMetrics
        val columns = if (independent) 3 else if (count == 1) 1 else 2
        val rows = count / columns
        val side = if (independent) minOf(metrics.widthPixels / columns, metrics.heightPixels / (rows + 1)) else minOf(metrics.widthPixels, metrics.heightPixels) / 2
        val grid = FrameLayout(activity)
        drawables.forEachIndexed { index, drawable ->
          val view = ImageView(activity)
          view.scaleType = ImageView.ScaleType.CENTER_CROP
          view.setImageDrawable(drawable)
          val params = FrameLayout.LayoutParams(side, side)
          params.leftMargin = (metrics.widthPixels - columns * side) / 2 + index % columns * side
          params.topMargin = (metrics.heightPixels - rows * side) / 3 + index / columns * side
          grid.addView(view, params)
          views.add(view)
        }
        activity.setContentView(grid)
      }
      instrumentation.waitForIdleSync()
      SystemClock.sleep(500)
      scenario.onActivity {
        val display = checkNotNull(it.display)
        probe("display", "refreshHz" to display.refreshRate, "modeHz" to display.mode.refreshRate)
        if (independent) views.forEachIndexed { index, view ->
          val visible = Rect()
          check(view.getGlobalVisibleRect(visible) && visible.width() == view.width && visible.height() == view.height && view.width == view.height) { "tile $index is not a fully visible square: $visible size=${view.width}x${view.height}" }
        }
      }
      val release = {
        scenario.onActivity {
          drawables.forEach { (it as Animatable).stop() }
          views.forEach { it.setImageDrawable(null) }
        }
      }

      if (fixedMs != null) {
        val displayRate = { at: String ->
          scenario.onActivity {
            val display = checkNotNull(it.display)
            probe("fixedDisplay", "at" to at, "refreshHz" to display.refreshRate, "modeHz" to display.mode.refreshRate)
          }
        }
        var scrolling: GifScrollProbe? = null
        try {
          displayRate("start")
          if (scroll) scenario.onActivity {
            val grid = views.first().parent as View
            // The grid scrolls its content, so the range ends where the outer tiles reach its edges.
            val lowest = views.maxOf { view -> view.bottom } - grid.height
            val highest = views.minOf { view -> view.top }
            check(highest > lowest) { "no travel keeps all tiles visible: $lowest..$highest" }
            scrolling = GifScrollProbe(if (scrollOnly) null else it.window, grid, lowest, highest, checkNotNull(it.display).refreshRate)
          }
          val pssBefore = if (scrollOnly) null else Debug.getPss()
          val cpuBefore = if (scrollOnly) null else Process.getElapsedCpuTime()
          var startedAt = 0L
          scenario.onActivity {
            startedAt = SystemClock.elapsedRealtime()
            drawables.forEach { (it as Animatable).start() }
            scrolling?.start()
          }
          if (gcStress) collectAtMidInterval(painters, startedAt, fixedMs) else SystemClock.sleep(fixedMs)
          scrolling?.let { probe -> scenario.onActivity { probe.stop() } }
          val cpuAfter = if (scrollOnly) null else Process.getElapsedCpuTime()
          val wall = SystemClock.elapsedRealtime() - startedAt
          val pssAfter = if (scrollOnly) null else Debug.getPss()
          displayRate("end")
          probe("summary", "mode" to mode, "count" to count, "tilePx" to views.first().width, "fixedMs" to fixedMs, "wallMs" to wall)
          if (cpuBefore != null && cpuAfter != null) probe("cost", "cpuMs" to cpuAfter - cpuBefore, "pssBeforeKb" to pssBefore, "pssAfterKb" to pssAfter)
          paintCounts()
          scrolling?.let {
            probe("scroll", *it.report())
            assertTrue("the grid did not scroll enough to measure", it.sampled && it.travelPx > 0)
          }
          if (checkStopped) {
            release()
            checkStoppedWork(painters, batches.value)
          }
        } finally {
          scrolling?.let { probe -> scenario.onActivity { probe.stop() } }
          release()
        }
        return@use
      }

      if (endOnly) {
        try {
          val pssBefore = Debug.getPss()
          val cpuBefore = Process.getElapsedCpuTime()
          var startedAt = 0L
          scenario.onActivity {
            startedAt = SystemClock.elapsedRealtime()
            drawables.forEach { (it as Animatable).start() }
          }
          val complete = ended.await(BOUND_MS, TimeUnit.MILLISECONDS)
          val cpuAfter = Process.getElapsedCpuTime()
          val wall = SystemClock.elapsedRealtime() - startedAt
          val pssAfter = Debug.getPss()
          val elapsed = List(count) { index -> endedAt.get(index).let { if (it == 0L) -1L else it - startedAt } }
          elapsed.forEachIndexed { index, ms -> probe("end", "tile" to index, "elapsedMs" to ms, "expectedMs" to PLAYS * delays.sum()) }
          probe("summary", "mode" to mode, "count" to count, "tilePx" to views.first().width, "endOnly" to true, "complete" to complete, "wallMs" to wall)
          probe("cost", "cpuMs" to cpuAfter - cpuBefore, "pssBeforeKb" to pssBefore, "pssAfterKb" to pssAfter)
          paintCounts()
          assertTrue("not every tile ended in $wall ms, elapsed=$elapsed", complete)
        } finally {
          release()
        }
        return@use
      }

      val thread = HandlerThread("gif-clock-probe").apply { start() }
      val handler = Handler(thread.looper)
      val done = CountDownLatch(1)
      val bitmap = Bitmap.createBitmap(4, 4, Bitmap.Config.ARGB_8888)
      val transitions = mutableListOf<Pair<String, Long>>()
      val periods = mutableListOf<Long>()
      var samples = 0
      var failures = 0
      var unknown = 0
      var phase: String? = null
      var redAt: Long? = null
      val stopped = AtomicBoolean()
      try {
        val rect = Rect()
        var window: android.view.Window? = null
        scenario.onActivity { activity ->
          val view = views.first()
          check(view.isHardwareAccelerated) { "the grid is not hardware accelerated" }
          val location = IntArray(2)
          view.getLocationInWindow(location)
          val x = location[0] + view.width / 2
          val y = location[1] + view.height / 2
          rect.set(x - 2, y - 2, x + 2, y + 2)
          window = activity.window
        }
        val target = checkNotNull(window)
        val pssBefore = Debug.getPss()
        val cpuBefore = Process.getElapsedCpuTime()
        var startedAt = 0L
        scenario.onActivity {
          startedAt = SystemClock.elapsedRealtime()
          drawables.forEach { (it as Animatable).start() }
        }
        lateinit var sample: Runnable
        sample = Runnable {
          if (stopped.get()) return@Runnable
          val requestedAt = SystemClock.elapsedRealtime()
          PixelCopy.request(target, rect, bitmap, { result ->
            if (stopped.get()) return@request
            samples += 1
            val seen = if (result == PixelCopy.SUCCESS) phaseOf(bitmap.getPixel(2, 2)) else null
            if (result != PixelCopy.SUCCESS) failures += 1 else if (seen == null) unknown += 1
            if (seen != null && seen != phase) {
              val at = requestedAt - startedAt
              transitions.add(seen to at)
              if (seen == "red" && phase != null) {
                redAt?.let { periods.add(at - it) }
                redAt = at
              }
              phase = seen
            }
            if (periods.size >= LOOPS) done.countDown() else handler.postDelayed(sample, maxOf(0, INTERVAL_MS - (SystemClock.elapsedRealtime() - requestedAt)))
          }, handler)
        }
        handler.post(sample)
        val complete = done.await(BOUND_MS, TimeUnit.MILLISECONDS)
        stopped.set(true)
        thread.quitSafely()
        thread.join(2_000)
        check(!thread.isAlive) { "the probe thread did not stop" }
        val cpuAfter = Process.getElapsedCpuTime()
        val wall = SystemClock.elapsedRealtime() - startedAt
        val pssAfter = Debug.getPss()

        transitions.forEach { probe("transition", "phase" to it.first, "atMs" to it.second) }
        periods.forEachIndexed { index, period -> probe("period", "loop" to index + 1, "ms" to period, "expectedMs" to delays.sum()) }
        probe("summary", "mode" to mode, "count" to count, "tilePx" to views.first().width, "loops" to periods.size, "complete" to complete, "wallMs" to wall, "samples" to samples, "copyFailures" to failures, "unknown" to unknown)
        probe("cost", "cpuMs" to cpuAfter - cpuBefore, "pssBeforeKb" to pssBefore, "pssAfterKb" to pssAfter)
        paintCounts()
        assertTrue("no complete loop in $wall ms, transitions=$transitions", periods.isNotEmpty())
      } finally {
        stopped.set(true)
        thread.quitSafely()
        release()
      }
    }
  }

  /** Lets the paint in flight at the stop end, then requires no paint, decode or scheduler callback for 1 s. */
  private fun checkStoppedWork(painters: List<NativeGifPainter>, batch: GifBatch) {
    // A paint may wait in a main message before it reaches the worker, and its end posts to Main again.
    instrumentation.waitForIdleSync()
    batch.drain()
    instrumentation.waitForIdleSync()
    val counts = { listOf<Pair<String, Any?>>("paints" to painters.sumOf { it.paints }, "decodes" to painters.sumOf { it.decodes }) + batch.report() }
    val before = counts()
    SystemClock.sleep(STOPPED_MS)
    val after = counts()
    probe("stopped", *after.toTypedArray())
    assertTrue("work ran after the stop: $before -> $after", before == after)
  }

  /** Sleeps the interval that began at `startedAt` with one collection in the middle, then requires a later decode from every painter. */
  private fun collectAtMidInterval(painters: List<NativeGifPainter>, startedAt: Long, intervalMs: Long) {
    val collections = { Debug.getRuntimeStat("art.gc.gc-count").toLong() }
    SystemClock.sleep(intervalMs / 2)
    val before = collections()
    // libcore may defer a `System.gc()` that does not follow a `System.runFinalization()`.
    System.runFinalization()
    System.gc()
    val after = collections()
    val decodesAfterGc = painters.map { it.decodes }
    probe("gc", "countBefore" to before, "countAfter" to after, "decodes" to decodesAfterGc.joinToString(","))
    assertTrue("no collection ran: gc-count $before -> $after", after > before)
    SystemClock.sleep(maxOf(0L, startedAt + intervalMs - SystemClock.elapsedRealtime()))
    val decodesAtEnd = painters.map { it.decodes }
    probe("gcEnd", "decodes" to decodesAtEnd.joinToString(","))
    assertTrue("a painter stopped decoding after the collection: $decodesAfterGc -> $decodesAtEnd", decodesAtEnd.indices.all { decodesAtEnd[it] > decodesAfterGc[it] })
  }

  private companion object {
    const val GC_STRESS_MIN_MS = 60_000L
    const val STOPPED_MS = 1_000L
    val DATASETS = setOf("notes3", "mix15", "alone")
    const val PLAYS = 2
    const val SELECTIVE_BELOW_MS = 60
    const val LOOPS = 3
    const val INTERVAL_MS = 25L
    const val BOUND_MS = 35_000L
  }
}
