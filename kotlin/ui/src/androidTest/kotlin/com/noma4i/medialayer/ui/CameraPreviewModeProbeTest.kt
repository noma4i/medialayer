package com.noma4i.medialayer.ui

import android.Manifest
import android.graphics.Bitmap
import android.graphics.Color as AndroidColor
import android.os.Handler
import android.os.Looper
import android.os.Process
import android.os.SystemClock
import android.system.Os
import android.system.OsConstants
import android.util.Log
import android.view.FrameMetrics
import android.view.MotionEvent
import android.view.PixelCopy
import androidx.activity.ComponentActivity
import androidx.camera.view.PreviewView
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.ComposeView
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Observer
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.noma4i.medialayer.CameraLens
import com.noma4i.medialayer.CaptureKind
import com.noma4i.medialayer.MediaLayer
import com.noma4i.medialayer.captureProfile
import java.io.File
import java.util.Collections
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.withTimeoutOrNull
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class CameraPreviewModeProbeTest {
  private val instrumentation = InstrumentationRegistry.getInstrumentation()
  private val context = instrumentation.targetContext
  private val main = Handler(Looper.getMainLooper())
  private var layer: MediaLayer? = null
  private var opened: kotlinx.coroutines.Deferred<MediaLayer>? = null
  private var scenario: ActivityScenario<ComponentActivity>? = null

  @Before
  fun open() = runBlocking {
    // Granted by adb pm grant before the run: a shared UiAutomation client (Argent) may already hold the connection.
    listOf(Manifest.permission.CAMERA, Manifest.permission.RECORD_AUDIO).forEach {
      check(context.checkSelfPermission(it) == android.content.pm.PackageManager.PERMISSION_GRANTED) { "grant $it with adb shell pm grant before the run" }
    }
    opened = MediaLayer.open(context).also { layer = withTimeout(30_000) { it.await() } }
  }

  @After
  fun close() {
    scenario?.close()
    layer?.close()
  }

  private fun probe(name: String, vararg facts: Pair<String, Any?>) {
    val line = "PROBE $name " + facts.joinToString(" ") { "${it.first}=${it.second}" }
    Log.i("MediaLayerProbe", line)
    println(line)
  }

  private fun timer(ms: Long) {
    val done = CountDownLatch(1)
    main.postDelayed({ done.countDown() }, ms)
    check(done.await(ms + 5_000, TimeUnit.MILLISECONDS))
  }

  private fun renderTicks(): Long {
    return File("/proc/self/task").listFiles().orEmpty().sumOf { task ->
      val stat = runCatching { File(task, "stat").readText() }.getOrNull() ?: return@sumOf 0L
      val end = stat.lastIndexOf(')')
      if (end < 0 || stat.substringAfter('(').substringBeforeLast(')') != "RenderThread") return@sumOf 0L
      val fields = stat.substring(end + 2).split(' ')
      fields[11].toLong() + fields[12].toLong()
    }
  }

  private data class Sample(val frames: Int, val p50: Double, val p90: Double, val slow: Int, val cpuMs: Long, val renderMs: Long)

  private fun percentile(values: List<Long>, fraction: Double): Double {
    if (values.isEmpty()) return 0.0
    return values.sorted()[((values.size - 1) * fraction).toInt()] / 1_000_000.0
  }

  @Test
  fun comparePreviewModes() = runBlocking {
    val activity = ActivityScenario.launch(ComponentActivity::class.java).also { scenario = it }
    val results = mutableMapOf<PreviewView.ImplementationMode, MutableList<Sample>>()
    val failures = mutableListOf<String>()
    for (pair in 1..5) {
      for (mode in listOf(PreviewView.ImplementationMode.COMPATIBLE, PreviewView.ImplementationMode.PERFORMANCE)) {
        val streaming = CompletableDeferred<Unit>()
        val clicks = AtomicInteger()
        var buttonX = 0f
        var buttonY = 0f
        var strokeX = 0
        var strokeY = 0
        val screenOffset = IntArray(2)
        activity.onActivity { host ->
          host.window.decorView.getLocationOnScreen(screenOffset)
          host.setContentView(ComposeView(host).apply {
            setContent {
              MediaLayerProvider(checkNotNull(opened)) {
              val camera = remember { MediaCamera(context, captureProfile(CaptureKind.PHOTO), CameraLens.FRONT) }
              DisposableEffect(camera) { onDispose { camera.close() } }
              val insetPx = with(LocalDensity.current) { 32.dp.toPx() }
              Box(Modifier.fillMaxSize()) {
                CameraPreview(camera, Modifier.fillMaxSize(), true, mode) { view ->
                  val observer = object : Observer<PreviewView.StreamState> {
                    override fun onChanged(state: PreviewView.StreamState) {
                      if (state == PreviewView.StreamState.STREAMING) {
                        streaming.complete(Unit)
                        view.previewStreamState.removeObserver(this)
                      }
                    }
                  }
                  view.previewStreamState.observe(host, observer)
                }
                Canvas(Modifier.fillMaxSize().onGloballyPositioned {
                  val bounds = it.boundsInWindow()
                  strokeX = (bounds.left + bounds.width / 2).toInt()
                  strokeY = (bounds.top + insetPx).toInt()
                }) {
                  val inset = 32.dp.toPx()
                  drawRoundRect(Color.White, Offset(inset, inset), Size(size.width - 2 * inset, size.height - 2 * inset), CornerRadius(16.dp.toPx()), style = Stroke(4.dp.toPx()))
                }
                BasicText("Preview $mode", Modifier.align(Alignment.TopCenter), style = androidx.compose.ui.text.TextStyle(color = Color.White))
                Box(Modifier.align(Alignment.Center).size(64.dp).onGloballyPositioned {
                  val bounds = it.boundsInWindow()
                  buttonX = bounds.center.x
                  buttonY = bounds.center.y
                }.clickable { clicks.incrementAndGet() })
              }
              }
            }
          })
        }
        val ready = withTimeoutOrNull(10_000) { streaming.await(); true } ?: false
        if (ready) timer(2_000)
        val durations = Collections.synchronizedList(mutableListOf<Long>())
        val listener = android.view.Window.OnFrameMetricsAvailableListener { _, metrics, _ -> durations.add(metrics.getMetric(FrameMetrics.TOTAL_DURATION)) }
        activity.onActivity { it.window.addOnFrameMetricsAvailableListener(listener, main) }
        val cpu = Process.getElapsedCpuTime()
        val render = renderTicks()
        timer(10_000)
        val cpuMs = Process.getElapsedCpuTime() - cpu
        val renderMs = (renderTicks() - render) * 1_000 / Os.sysconf(OsConstants._SC_CLK_TCK)
        activity.onActivity { it.window.removeOnFrameMetricsAvailableListener(listener) }
        val frames = synchronized(durations) { durations.toList() }
        val sample = Sample(frames.size, percentile(frames, 0.5), percentile(frames, 0.9), frames.count { it > 16_700_000 }, cpuMs, renderMs)
        results.getOrPut(mode) { mutableListOf() }.add(sample)
        val copied = CompletableDeferred<Int>()
        lateinit var bitmap: Bitmap
        activity.onActivity { host ->
          bitmap = Bitmap.createBitmap(host.window.decorView.width, host.window.decorView.height, Bitmap.Config.ARGB_8888)
          PixelCopy.request(host.window, bitmap, { copied.complete(it) }, main)
        }
        val copiedOk = withTimeout(5_000) { copied.await() } == PixelCopy.SUCCESS
        val pixel = if (copiedOk) bitmap.getPixel(strokeX, strokeY) else AndroidColor.BLACK
        val overlay = AndroidColor.red(pixel) >= 220 && AndroidColor.green(pixel) >= 220 && AndroidColor.blue(pixel) >= 220
        bitmap.recycle()
        val now = SystemClock.uptimeMillis()
        // System input path: the platform picks the window under the point, so an overlay or another window on top fails the tap.
        listOf(MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP).forEach { action ->
          val event = MotionEvent.obtain(now, SystemClock.uptimeMillis(), action, buttonX + screenOffset[0], buttonY + screenOffset[1], 0)
          instrumentation.sendPointerSync(event)
          event.recycle()
        }
        instrumentation.waitForIdleSync()
        probe("preview_mode", "pair" to pair, "mode" to mode, "streaming" to ready, "frames" to sample.frames, "p50" to sample.p50, "p90" to sample.p90, "slow" to sample.slow, "cpuMs" to sample.cpuMs, "renderMs" to sample.renderMs, "overlay" to overlay, "tap" to clicks.get())
        if (!ready || !overlay || clicks.get() != 1) failures.add("pair=$pair mode=$mode streaming=$ready overlay=$overlay tap=${clicks.get()}")
      }
    }
    results.forEach { (mode, samples) ->
      fun stats(values: List<Number>): String {
        val sorted = values.map { it.toDouble() }.sorted()
        return "${sorted[2]},${sorted.first()},${sorted.last()}"
      }
      probe("preview_mode_summary", "mode" to mode, "n" to samples.size, "frames" to stats(samples.map { it.frames }), "p90" to stats(samples.map { it.p90 }), "slow" to stats(samples.map { it.slow }), "cpuMs" to stats(samples.map { it.cpuMs }), "renderMs" to stats(samples.map { it.renderMs }))
    }
    assertEquals(failures.joinToString(), 0, failures.size)
    assertTrue(results.values.all { it.size == 5 })
  }
}
