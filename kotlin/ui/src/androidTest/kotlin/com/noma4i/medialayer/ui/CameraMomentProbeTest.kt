package com.noma4i.medialayer.ui

import android.Manifest
import android.media.MediaExtractor
import android.media.MediaFormat
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.ComposeView
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.noma4i.medialayer.CameraLens
import com.noma4i.medialayer.CameraPhase
import com.noma4i.medialayer.CameraState
import com.noma4i.medialayer.CaptureKind
import com.noma4i.medialayer.CaptureMode
import com.noma4i.medialayer.CaptureProfile
import com.noma4i.medialayer.MediaLayer
import com.noma4i.medialayer.PhotoFlash
import com.noma4i.medialayer.PixelSize
import com.noma4i.medialayer.PreviewPoint
import com.noma4i.medialayer.captureProfile
import java.io.File
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.withTimeoutOrNull
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Moment API probe: the real camera of the phone, the public `MediaCamera` the app uses, no fakes.
 * It measures the facts, the zoom in main-lens units, the tap focus, the torch, the photo flash and the front screen flash of the 3.68.0 Moment API.
 * Output: logcat tag `MediaLayerProbe`, lines `PROBE <name> key=value`.
 */
@RunWith(AndroidJUnit4::class)
class CameraMomentProbeTest {
  private val instrumentation = InstrumentationRegistry.getInstrumentation()
  private val context = instrumentation.targetContext
  private val files = ArrayList<File>()
  private val watch = CoroutineScope(SupervisorJob() + Dispatchers.Default)
  @Volatile private var sawFailed: CameraState? = null
  private var layer: MediaLayer? = null
  private var opened: kotlinx.coroutines.Deferred<MediaLayer>? = null
  private var scenario: ActivityScenario<ComponentActivity>? = null

  @Before
  fun open() = runBlocking {
    listOf(Manifest.permission.CAMERA, Manifest.permission.RECORD_AUDIO).forEach { instrumentation.uiAutomation.grantRuntimePermission(context.packageName, it) }
    val memory = android.app.ActivityManager.MemoryInfo().also { (context.getSystemService(android.content.Context.ACTIVITY_SERVICE) as android.app.ActivityManager).getMemoryInfo(it) }
    val manager = context.getSystemService(android.content.Context.ACTIVITY_SERVICE) as android.app.ActivityManager
    probe("device", "totalMb" to memory.totalMem / MB, "heapClassMb" to manager.memoryClass, "lowRam" to manager.isLowRamDevice, "availMb" to memory.availMem / MB)
    opened = MediaLayer.open(context).also { layer = withTimeout(TIMEOUT_MS) { it.await() } }
  }

  @After
  fun release() {
    watch.cancel()
    scenario?.close()
    layer?.close()
    files.forEach { it.delete() }
  }

  private fun probe(name: String, vararg facts: Pair<String, Any?>) {
    val line = "PROBE $name " + facts.joinToString(" ") { "${it.first}=${it.second}" }
    Log.i(TAG, line)
    println(line)
  }

  /** Per track of the file as the camera wrote it: mime, track duration in us, packet count. */
  private fun tracks(file: File): Map<String, Pair<Long, Int>> {
    val extractor = MediaExtractor()
    try {
      extractor.setDataSource(file.absolutePath)
      val formats = (0 until extractor.trackCount).map { extractor.getTrackFormat(it) }
      val count = IntArray(formats.size)
      formats.indices.forEach { extractor.selectTrack(it) }
      while (extractor.sampleTrackIndex >= 0) {
        count[extractor.sampleTrackIndex]++
        extractor.advance()
      }
      return formats.indices.associate { i ->
        val mime = formats[i].getString(MediaFormat.KEY_MIME).orEmpty()
        mime to ((if (formats[i].containsKey(MediaFormat.KEY_DURATION)) formats[i].getLong(MediaFormat.KEY_DURATION) else -1L) to count[i])
      }
    } finally {
      extractor.release()
    }
  }

  private fun momentProfile() = captureProfile(CaptureKind.MOMENT).copy(
    mode = CaptureMode.PHOTO_VIDEO,
    photoSize = PixelSize(1080u, 1920u),
    maxDurationMs = 60_000uL,
    minTakeMs = 0uL,
    ultraWide = true,
    audio = true,
  )

  /** Hosts a camera made with [profile] in a real activity and returns it with its first READY state. A FAILED phase seen at any time is kept in [sawFailed]. */
  private fun ready(name: String, profile: CaptureProfile, lens: CameraLens): Pair<MediaCamera, CameraState> = runBlocking {
    val composed = CompletableDeferred<MediaCamera>()
    val launched = ActivityScenario.launch(ComponentActivity::class.java).also { scenario = it }
    launched.onActivity { activity ->
      activity.setContentView(ComposeView(activity).apply {
        setContent {
          MediaLayerProvider(checkNotNull(opened)) {
            val made = remember { MediaCamera(context, profile, lens) }
            DisposableEffect(made) { onDispose { made.close() } }
            LaunchedEffect(made) { composed.complete(made) }
            MediaCameraPreview(made, Modifier.fillMaxSize())
          }
        }
      })
    }
    val camera = withTimeout(TIMEOUT_MS) { composed.await() }
    watch.launch { camera.state.collect { if (it.phase == CameraPhase.FAILED) sawFailed = it } }
    val state = withTimeout(TIMEOUT_MS) { camera.state.first { it.isReady || it.phase == CameraPhase.FAILED } }
    probe("$name-ready", "phase" to state.phase, "fault" to state.fault, "lens" to state.lens, "state" to state)
    assertEquals("$name: the camera is ready, last state $state", CameraPhase.READY, state.phase)
    delay(500)
    camera to state
  }

  private fun probeFacts(name: String, state: CameraState) {
    val facts = state.facts
    probe(
      "$name-facts",
      "hasTorch" to facts?.hasTorch, "hasPhotoFlash" to facts?.hasPhotoFlash, "canFlipWhileRecording" to facts?.canFlipWhileRecording, "canLockFocus" to facts?.canLockFocus,
      "centerStageSupported" to facts?.centerStageSupported, "hasUltraWide" to facts?.hasUltraWide, "centerStageActive" to facts?.centerStageActive, "stabilization" to facts?.stabilization,
      "videoSize" to facts?.videoSize, "photoSize" to facts?.photoSize, "visibleShortSpan" to facts?.visibleShortSpan,
      "stopHalf" to facts?.stopHalf, "stopOne" to facts?.stopOne, "stopTwo" to facts?.stopTwo, "stopFive" to facts?.stopFive,
      "zoomStops" to facts?.zoomStops, "zoom" to state.zoom, "zoomMin" to state.zoomMin, "zoomMax" to state.zoomMax,
    )
  }

  private fun photo(name: String, camera: MediaCamera) = runBlocking {
    val started = System.nanoTime()
    val taken = withTimeout(TIMEOUT_MS) { camera.takePhoto() }
    files.add(taken.file)
    probe(name, "ms" to (System.nanoTime() - started) / 1_000_000, "lens" to taken.lens, "width" to taken.width, "height" to taken.height, "bytes" to taken.file.length())
    assertTrue("$name: the photo file exists", taken.file.exists())
    assertTrue("$name: the photo file has bytes", taken.file.length() > 0)
    taken
  }

  @Test
  fun m1_photo_video_facts_photo_movie_photo() = runBlocking {
    val (camera, state) = ready("m1", momentProfile(), CameraLens.BACK)
    assertNotNull("m1: the facts are there right after READY, before any take, state $state", state.facts)
    probeFacts("m1", state)
    val first = photo("m1-photo1", camera)
    assertEquals("m1: the first photo is the preset size", 1080 to 1920, first.width to first.height)
    camera.startRecording()
    withTimeout(TIMEOUT_MS) { camera.state.first { it.isRecording } }
    delay(3_000)
    val clip = camera.stopRecording()
    files.add(clip.file)
    val found = tracks(clip.file)
    val video = found.entries.firstOrNull { it.key.startsWith("video/") }?.value
    val audio = found.entries.firstOrNull { it.key.startsWith("audio/") }?.value
    probe(
      "m1-movie",
      "lens" to clip.lens, "clipMs" to clip.durationMs, "bytes" to clip.file.length(), "end" to clip.end,
      "videoUs" to video?.first, "videoPackets" to video?.second, "audioUs" to audio?.first, "audioPackets" to audio?.second,
    )
    assertEquals("m1: the movie shows the preset size", 720u to 1280u, clip.frame?.width to clip.frame?.height)
    assertTrue("m1: the file has video packets", (video?.second ?: 0) > 0)
    assertTrue("m1: the file has sound packets", (audio?.second ?: 0) > 0)
    withTimeout(TIMEOUT_MS) { camera.state.first { it.isReady } }
    val second = photo("m1-photo2", camera)
    assertEquals("m1: the second photo is the preset size", 1080 to 1920, second.width to second.height)
    probe("m1-end", "sawFailed" to sawFailed)
    assertNull("m1: the phase was never FAILED, $sawFailed", sawFailed)
  }

  @Test
  fun m2_zoom_main_lens_units() = runBlocking {
    val (camera, state) = ready("m2", momentProfile(), CameraLens.BACK)
    probeFacts("m2", state)
    val stops = state.facts?.zoomStops.orEmpty()
    camera.setZoom(2.0, 200u)
    val started = System.nanoTime()
    val two = withTimeoutOrNull(3_000) { camera.state.first { Math.abs(it.zoom - 2f) < ZOOM_EPSILON } }
    probe("m2-zoom2", "ms" to (System.nanoTime() - started) / 1_000_000, "zoom" to camera.state.value.zoom, "zoomMax" to state.zoomMax, "reached" to (two != null))
    assertNotNull("m2: zoom 2 within 3 s, state ${camera.state.value}", two)
    if (stops.contains(0.5f)) {
      camera.setZoom(0.5, 200u)
      val begun = System.nanoTime()
      val half = withTimeoutOrNull(3_000) { camera.state.first { Math.abs(it.zoom - 0.5f) < ZOOM_EPSILON } }
      probe("m2-zoom05", "ms" to (System.nanoTime() - begun) / 1_000_000, "zoom" to camera.state.value.zoom, "zoomMin" to state.zoomMin, "reached" to (half != null))
      assertNotNull("m2: zoom 0.5 within 3 s, state ${camera.state.value}", half)
    } else {
      probe("m2-zoom05", "result" to "no ultra-wide", "zoomStops" to stops, "hasUltraWide" to state.facts?.hasUltraWide)
    }
    camera.setZoom(1.0)
    val one = withTimeoutOrNull(3_000) { camera.state.first { Math.abs(it.zoom - 1f) < ZOOM_EPSILON } }
    probe("m2-zoom1", "zoom" to camera.state.value.zoom, "reached" to (one != null))
    assertNotNull("m2: zoom 1 within 3 s, state ${camera.state.value}", one)
    assertNull("m2: the phase was never FAILED, $sawFailed", sawFailed)
  }

  @Test
  fun m3_focus_settles() = runBlocking {
    val (camera, state) = ready("m3", momentProfile(), CameraLens.BACK)
    probeFacts("m3", state)
    val canLock = checkNotNull(state.facts) { "m3: no facts at READY" }.canLockFocus
    camera.focus(PreviewPoint(0.5f, 0.5f), lock = canLock)
    val started = System.nanoTime()
    val first = withTimeoutOrNull(5_000) { camera.state.first { it.focus?.done == true } }
    val firstMs = (System.nanoTime() - started) / 1_000_000
    probe("m3-focus-center", "ms" to firstMs, "canLockFocus" to canLock, "focus" to (first?.focus ?: camera.state.value.focus), "done" to (first != null))
    assertNotNull("m3: the focus at the center never settled in 5 s, state ${camera.state.value}", first)
    assertEquals("m3: locked follows canLockFocus", canLock, first?.focus?.locked)
    camera.releaseFocus()
    val released = withTimeoutOrNull(2_000) { camera.state.first { it.focus == null } }
    probe("m3-release", "cleared" to (released != null), "focus" to camera.state.value.focus)
    assertNotNull("m3: the focus is null within 2 s of releaseFocus, state ${camera.state.value}", released)
    camera.focus(PreviewPoint(0.2f, 0.8f))
    val begun = System.nanoTime()
    val second = withTimeoutOrNull(5_000) { camera.state.first { it.focus?.done == true } }
    probe("m3-focus-corner", "ms" to (System.nanoTime() - begun) / 1_000_000, "focus" to (second?.focus ?: camera.state.value.focus), "done" to (second != null))
    assertNotNull("m3: the focus at (0.2, 0.8) never settled in 5 s, state ${camera.state.value}", second)
    assertFalse("m3: the second focus asked no lock", second?.focus?.locked == true)
    assertNull("m3: the phase was never FAILED, $sawFailed", sawFailed)
  }

  @Test
  fun m4_torch_and_photo_flash() = runBlocking {
    val (camera, state) = ready("m4", momentProfile(), CameraLens.BACK)
    probeFacts("m4", state)
    val facts = checkNotNull(state.facts) { "m4: no facts at READY" }
    camera.setTorch(true)
    val on = withTimeoutOrNull(2_000) { camera.state.first { it.torch == facts.hasTorch } }
    probe("m4-torch-on", "hasTorch" to facts.hasTorch, "torch" to camera.state.value.torch, "settled" to (on != null))
    assertNotNull("m4: torch == hasTorch within 2 s, state ${camera.state.value}", on)
    camera.setTorch(false)
    val off = withTimeoutOrNull(2_000) { camera.state.first { !it.torch } }
    probe("m4-torch-off", "torch" to camera.state.value.torch, "settled" to (off != null))
    assertNotNull("m4: torch off within 2 s, state ${camera.state.value}", off)
    val expected = if (facts.hasPhotoFlash) PhotoFlash.AUTO else PhotoFlash.OFF
    camera.setPhotoFlash(PhotoFlash.AUTO)
    val flash = withTimeoutOrNull(2_000) { camera.state.first { it.photoFlash == expected } }
    probe("m4-flash", "hasPhotoFlash" to facts.hasPhotoFlash, "expected" to expected, "photoFlash" to camera.state.value.photoFlash, "settled" to (flash != null))
    assertNotNull("m4: photoFlash == $expected within 2 s, state ${camera.state.value}", flash)
    photo("m4-photo", camera)
    assertNull("m4: the phase was never FAILED, $sawFailed", sawFailed)
  }

  @Test
  fun m5_front_screen_flash() = runBlocking {
    val (camera, state) = ready("m5", momentProfile().copy(screenFlashEnabled = true), CameraLens.FRONT)
    probeFacts("m5", state)
    val facts = checkNotNull(state.facts) { "m5: no facts at READY" }
    camera.setPhotoFlash(PhotoFlash.ON)
    val set = withTimeoutOrNull(2_000) { camera.state.first { it.photoFlash == PhotoFlash.ON } }
    probe("m5-flash-set", "hasPhotoFlash" to facts.hasPhotoFlash, "photoFlash" to camera.state.value.photoFlash, "settled" to (set != null))
    val started = System.nanoTime()
    val shot = async { camera.takePhoto() }
    if (facts.hasPhotoFlash) {
      val taken = withTimeout(TIMEOUT_MS) { shot.await() }
      files.add(taken.file)
      probe("m5-plain-photo", "reason" to "the front lens has a flash unit", "ms" to (System.nanoTime() - started) / 1_000_000, "bytes" to taken.file.length(), "screenFlash" to camera.state.value.screenFlash)
      assertTrue("m5: the plain photo file has bytes", taken.file.length() > 0)
    } else {
      val asked = withTimeoutOrNull(2_000) { camera.state.first { it.screenFlash != null } }
      val id = asked?.screenFlash
      probe("m5-screen-flash", "id" to id, "ms" to (System.nanoTime() - started) / 1_000_000, "state" to camera.state.value)
      if (id == null) {
        shot.cancel()
        throw AssertionError("m5: no screenFlash within 2 s on a lens without a flash unit, state ${camera.state.value}")
      }
      camera.screenFlashReady(id)
      val taken = withTimeoutOrNull(3_000) { shot.await() }
      probe("m5-screen-photo", "ms" to (System.nanoTime() - started) / 1_000_000, "bytes" to taken?.file?.length(), "done" to (taken != null))
      assertNotNull("m5: the photo within 3 s of screenFlashReady, state ${camera.state.value}", taken)
      files.add(taken!!.file)
      assertTrue("m5: the photo file has bytes", taken.file.length() > 0)
      val cleared = withTimeoutOrNull(2_000) { camera.state.first { it.screenFlash == null } }
      probe("m5-screen-cleared", "cleared" to (cleared != null), "screenFlash" to camera.state.value.screenFlash)
      assertNotNull("m5: screenFlash is null after the photo, state ${camera.state.value}", cleared)
    }
    assertNull("m5: the phase was never FAILED, $sawFailed", sawFailed)
  }

  private companion object {
    const val MB = 1024L * 1024L
    const val TAG = "MediaLayerProbe"
    const val TIMEOUT_MS = 30_000L
    const val ZOOM_EPSILON = 0.01f
  }
}
