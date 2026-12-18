package com.noma4i.medialayer.ui

import android.Manifest
import android.media.MediaExtractor
import android.media.MediaFormat
import androidx.activity.ComponentActivity
import androidx.camera.view.PreviewView
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.ui.Alignment
import android.media.MediaMetadataRetriever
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
import com.noma4i.medialayer.CaptureKind
import com.noma4i.medialayer.MediaLayer
import com.noma4i.medialayer.captureProfile
import java.io.File
import com.noma4i.medialayer.MediaException
import com.noma4i.medialayer.MicrophoneAvailability
import com.noma4i.medialayer.NativeFailure
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class CameraNativeDeviceTest {
  private val instrumentation = InstrumentationRegistry.getInstrumentation()
  private val context = instrumentation.targetContext
  private val files = ArrayList<File>()
  private val diagnostics = CopyOnWriteArrayList<File>()
  private val reported = CopyOnWriteArrayList<NativeFailure>()
  private val heard = kotlinx.coroutines.flow.MutableStateFlow(emptyList<MicrophoneAvailability>())
  private val readings = CopyOnWriteArrayList<String>()
  private val shots = CopyOnWriteArrayList<android.graphics.Bitmap>()
  private var layer: MediaLayer? = null
  private var opened: Deferred<MediaLayer>? = null
  private var scenario: ActivityScenario<ComponentActivity>? = null

  @Before
  fun open() = runBlocking {
    listOf(Manifest.permission.CAMERA, Manifest.permission.RECORD_AUDIO).forEach { instrumentation.uiAutomation.grantRuntimePermission(context.packageName, it) }
    opened = MediaLayer.open(context).also { layer = withTimeout(TIMEOUT_MS) { it.await() } }
  }

  @After
  fun release() {
    scenario?.close()
    layer?.close()
    files.forEach { it.delete() }
    shots.forEach { if (!it.isRecycled) it.recycle() }
  }

  private class Packets(val video: Int, val audio: Int, val audioMime: String?)

  private fun packets(file: File): Packets {
    val extractor = MediaExtractor()
    try {
      extractor.setDataSource(file.absolutePath)
      val mimes = (0 until extractor.trackCount).map { extractor.getTrackFormat(it).getString(MediaFormat.KEY_MIME).orEmpty() }
      val counts = IntArray(mimes.size)
      mimes.indices.forEach { extractor.selectTrack(it) }
      while (extractor.sampleTrackIndex >= 0) {
        counts[extractor.sampleTrackIndex]++
        extractor.advance()
      }
      val video = mimes.indexOfFirst { it.startsWith("video/") }
      val audio = mimes.indexOfFirst { it.startsWith("audio/") }
      return Packets(if (video >= 0) counts[video] else 0, if (audio >= 0) counts[audio] else 0, mimes.getOrNull(audio))
    } finally {
      extractor.release()
    }
  }

  private fun describe(file: File): String {
    val retriever = MediaMetadataRetriever()
    val extractor = MediaExtractor()
    try {
      retriever.setDataSource(file.absolutePath)
      extractor.setDataSource(file.absolutePath)
      val formats = (0 until extractor.trackCount).map { extractor.getTrackFormat(it).toString() }
      val keys = listOf(MediaMetadataRetriever.METADATA_KEY_VIDEO_WIDTH, MediaMetadataRetriever.METADATA_KEY_VIDEO_HEIGHT, MediaMetadataRetriever.METADATA_KEY_VIDEO_ROTATION, MediaMetadataRetriever.METADATA_KEY_DURATION)
      return "${file.path} ${file.length()} bytes tracks=$formats retriever=${keys.map { retriever.extractMetadata(it) }} packets=${packets(file).let { "${it.video}/${it.audio}" }}"
    } catch (error: Exception) {
      return "${file.path} ${file.length()} bytes unreadable: $error"
    } finally {
      extractor.release()
      retriever.release()
    }
  }

  private fun diagnosing(): CameraServices = CameraServices.live(context)

  /** Per track: the container duration, the first and the last packet PTS, the packet count and the last packet size, read from the file as it is. */
  private fun timeline(file: File): String {
    val extractor = MediaExtractor()
    try {
      extractor.setDataSource(file.absolutePath)
      val formats = (0 until extractor.trackCount).map { extractor.getTrackFormat(it) }
      val first = LongArray(formats.size) { -1 }
      val last = LongArray(formats.size) { -1 }
      val count = IntArray(formats.size)
      formats.indices.forEach { extractor.selectTrack(it) }
      while (extractor.sampleTrackIndex >= 0) {
        val track = extractor.sampleTrackIndex
        val time = extractor.sampleTime
        if (first[track] < 0) first[track] = time
        last[track] = time
        count[track]++
        extractor.advance()
      }
      return formats.indices.joinToString("; ") { "${formats[it].getString(MediaFormat.KEY_MIME)} duration=${if (formats[it].containsKey(MediaFormat.KEY_DURATION)) formats[it].getLong(MediaFormat.KEY_DURATION) else null} first=${first[it]} last=${last[it]} packets=${count[it]}" }
    } catch (error: Exception) {
      return "unreadable $error"
    } finally {
      extractor.release()
    }
  }

  private class Shot(val bitmap: android.graphics.Bitmap)

  /** Takes the preview bitmap and the sensor-to-view matrix on main, maps the square view to sensor coordinates outside main, logs both rects. */
  private fun snapshot(launched: ActivityScenario<ComponentActivity>, view: PreviewView, made: MediaCamera, take: Int): Shot {
    var bitmap: android.graphics.Bitmap? = null
    var matrix: android.graphics.Matrix? = null
    var width = 0
    var height = 0
    launched.onActivity {
      bitmap = view.bitmap
      matrix = view.sensorToViewTransform?.let { android.graphics.Matrix(it) }
      width = view.width
      height = view.height
    }
    val taken = bitmap
    if (taken != null) shots.add(taken)
    assertNotNull("take $take: the preview bitmap exists", taken)
    assertNotNull("take $take: the sensor to view transform exists", matrix)
    assertTrue("take $take: the preview view is square, ${width}x$height", width > 0 && width == height)
    val inverse = android.graphics.Matrix()
    assertTrue("take $take: the sensor to view transform inverts", matrix!!.invert(inverse))
    val sensor = android.graphics.RectF(0f, 0f, width.toFloat(), height.toFloat())
    inverse.mapRect(sensor)
    val manager = context.getSystemService(android.content.Context.CAMERA_SERVICE) as android.hardware.camera2.CameraManager
    val facing = android.hardware.camera2.CameraCharacteristics.LENS_FACING
    val fronts = manager.cameraIdList.filter { manager.getCameraCharacteristics(it).get(facing) == android.hardware.camera2.CameraCharacteristics.LENS_FACING_FRONT }
    assertTrue("take $take: a front camera exists", fronts.isNotEmpty())
    val active = if (fronts.size == 1) manager.getCameraCharacteristics(fronts[0]).get(android.hardware.camera2.CameraCharacteristics.SENSOR_INFO_ACTIVE_ARRAY_SIZE) else null
    assertTrue("take $take: the single front active array exists or the ids are many", fronts.size > 1 || active != null)
    val mappedShort = minOf(sensor.width(), sensor.height())
    val ratio = if (active != null) "${mappedShort / minOf(active.width(), active.height())}" else "inconclusive frontIds=${fronts.size}"
    val state = made.state.value
    android.util.Log.i("MediaLayerProbe", "PROBE circle take=$take view=${width}x$height bitmap=${taken!!.width}x${taken.height} sensorRect=$sensor activeRect=$active frontIds=${fronts.size} mappedShort=$mappedShort ratio=$ratio zoom=${state.zoom} zoomMin=${state.zoomMin}")
    return Shot(taken)
  }

  private fun luma(color: Int): Double = 0.299 * android.graphics.Color.red(color) + 0.587 * android.graphics.Color.green(color) + 0.114 * android.graphics.Color.blue(color)

  private fun sample(bitmap: android.graphics.Bitmap, x: Double, y: Double): Double {
    val px = x.coerceIn(0.0, bitmap.width - 1.0)
    val py = y.coerceIn(0.0, bitmap.height - 1.0)
    val x0 = px.toInt()
    val y0 = py.toInt()
    val x1 = minOf(x0 + 1, bitmap.width - 1)
    val y1 = minOf(y0 + 1, bitmap.height - 1)
    val fx = px - x0
    val fy = py - y0
    return luma(bitmap.getPixel(x0, y0)) * (1 - fx) * (1 - fy) + luma(bitmap.getPixel(x1, y0)) * fx * (1 - fy) + luma(bitmap.getPixel(x0, y1)) * (1 - fx) * fy + luma(bitmap.getPixel(x1, y1)) * fx * fy
  }

  /** A GRID x GRID luma grid over the square of [halfSide] pixels around the center, the grid reaching [extent] of that square. */
  private fun grid(bitmap: android.graphics.Bitmap, halfSide: Double, extent: Double) = DoubleArray(GRID * GRID) {
    val u = ((it % GRID) + 0.5) / GRID * 2 - 1
    val v = ((it / GRID) + 0.5) / GRID * 2 - 1
    sample(bitmap, bitmap.width / 2.0 + u * extent * halfSide, bitmap.height / 2.0 + v * extent * halfSide)
  }

  private fun deviation(values: DoubleArray): Double {
    val mean = values.average()
    return Math.sqrt(values.sumOf { (it - mean) * (it - mean) } / values.size)
  }

  private fun correlation(a: DoubleArray, b: DoubleArray): Double {
    val ma = a.average()
    val mb = b.average()
    var dot = 0.0
    var da = 0.0
    var db = 0.0
    a.indices.forEach {
      dot += (a[it] - ma) * (b[it] - mb)
      da += (a[it] - ma) * (a[it] - ma)
      db += (b[it] - mb) * (b[it] - mb)
    }
    return if (da <= 0.0 || db <= 0.0) Double.NaN else dot / Math.sqrt(da * db)
  }

  /**
   * Scale convention: the preview grid covers the central 1/SCALE_MAX of the preview square, so every sample stays in bounds up to scale 1.3.
   * The frame grid covers the same normalized points times s on the central square of the frame (full short side).
   * bestScale = frameOffset / previewOffset of the same picture point. s above 1: the point lies farther from the center in the frame, so the frame is NARROWER (zoomed in) than the preview; s below 1: the frame is wider; s = 1: the same view.
   */
  private fun compare(shot: Shot, file: File, take: Int) {
    val retriever = MediaMetadataRetriever()
    var frame: android.graphics.Bitmap? = null
    try {
      retriever.setDataSource(file.absolutePath)
      frame = retriever.getFrameAtTime(500_000L, MediaMetadataRetriever.OPTION_CLOSEST)
      assertNotNull("take $take: the frame near 500 ms decodes", frame)
      val inner = 1.0 / SCALE_MAX
      val preview = grid(shot.bitmap, minOf(shot.bitmap.width, shot.bitmap.height) / 2.0, inner)
      val half = minOf(frame!!.width, frame.height) / 2.0
      var best = Double.NaN
      var bestScale = Double.NaN
      var unit = Double.NaN
      var unitFrame = DoubleArray(0)
      (0..60).forEach { step ->
        val scale = SCALE_MIN + 0.01 * step
        val cut = grid(frame, half, inner * scale)
        val value = correlation(preview, cut)
        if (!value.isNaN() && (best.isNaN() || value > best)) { best = value; bestScale = scale }
        if (step == 30) { unit = value; unitFrame = cut }
      }
      val contrastPreview = deviation(preview)
      val contrastFrame = deviation(unitFrame)
      val flat = contrastPreview < FLAT || contrastFrame < FLAT
      android.util.Log.i("MediaLayerProbe", "PROBE circle take=$take compare previewBitmap=${shot.bitmap.width}x${shot.bitmap.height} frame=${frame.width}x${frame.height} scaleRange=$SCALE_MIN..$SCALE_MAX bestScale(frameOffset/previewOffset)=$bestScale bestCorrelation=$best unitCorrelation=$unit contrastPreview=$contrastPreview contrastFrame=$contrastFrame ${if (flat) "inconclusive flat" else "measured"}")
    } finally {
      frame?.recycle()
      shot.bitmap.recycle()
      retriever.release()
    }
  }

  private enum class Disturbance { LENS, PREVIEW }

  private fun record(audio: Boolean, lens: CameraLens = CameraLens.BACK, kind: CaptureKind = CaptureKind.MOMENT, mirrored: Boolean = false, disturb: Disturbance? = null, holdMs: Long = 0, firstFrame: Boolean = false, framing: Boolean = false, square480: Boolean = false, fourThree: Boolean = false) = runBlocking {
    val profile = captureProfile(kind).copy(audio = audio).let { if (mirrored) it.copy(mirrorFrontVideo = true) else it }
      .let { if (fourThree) it.copy(minTakeMs = 500uL, videoSize = com.noma4i.medialayer.PixelSize(960u, 1280u), captureAspect = com.noma4i.medialayer.CaptureAspect.FOUR_THREE, startZoom = com.noma4i.medialayer.StartZoom.Minimum, centerStage = com.noma4i.medialayer.CenterStage.OFF) else it }
      .let { if (square480) it.copy(outputCrop = com.noma4i.medialayer.OutputCrop.SQUARE, outputSize = com.noma4i.medialayer.PixelSize(480u, 480u)) else it }
    val failures = async(Dispatchers.Default, start = CoroutineStart.UNDISPATCHED) { Media.failures.collect { reported.add(it) } }
    val hearing = async(Dispatchers.Default, start = CoroutineStart.UNDISPATCHED) { checkNotNull(layer).microphoneAvailability.collect { heard.value += it } }
    val composed = CompletableDeferred<MediaCamera>()
    val framed = AtomicReference<PreviewView?>(null)
    val launched = ActivityScenario.launch(ComponentActivity::class.java).also { scenario = it }
    launched.onActivity { activity ->
      activity.setContentView(ComposeView(activity).apply {
        setContent {
          MediaLayerProvider(checkNotNull(opened)) {
            val made = remember { MediaCamera(profile, lens, CameraXBackend(context), diagnosing()) }
            DisposableEffect(made) { onDispose { made.close() } }
            LaunchedEffect(made) { composed.complete(made) }
            if (framing) Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
              CameraPreview(made, Modifier.fillMaxWidth().aspectRatio(1f), false, PreviewView.ImplementationMode.COMPATIBLE, onView = { framed.set(it) })
            } else MediaCameraPreview(made, Modifier.fillMaxSize())
          }
        }
      })
    }
    val made = withTimeout(TIMEOUT_MS) { composed.await() }
    assertNotNull("the provider connected the layer to the process environment", ProcessMediaEnvironment.current)
    assertNotNull("the layer is connected to the audio link", Media.link)
    val ready = withTimeout(TIMEOUT_MS) { made.state.first { it.isReady || it.phase == CameraPhase.FAILED } }
    assertEquals("the camera is ready, fault ${ready.fault}, native failures=${reported.toList()}", CameraPhase.READY, ready.phase)
    if (fourThree) android.util.Log.i("MediaLayerProbe", "PROBE circle43 ready.facts.videoSize=${checkNotNull(ready.facts).videoSize} requested=${profile.videoSize}")
    if (audio) {
      // The preview microphone starts silently: noSound comes only from a silence the platform reports (INV-AUDIO-86), the take below starts on its first live sound.
      kotlinx.coroutines.delay(500)
      assertTrue("the microphone start blinked no sound; availability=${heard.value}; native failures=${reported.toList()}", MicrophoneAvailability.NO_SOUND !in heard.value)
    }
    if (disturb != null) {
      made.startRecording()
      withTimeout(TIMEOUT_MS) { made.state.first { it.isRecording && it.recordedMs >= profile.minTakeMs } }
      when (disturb) {
        Disturbance.LENS -> made.setLens(CameraLens.FRONT)
        Disturbance.PREVIEW -> launched.onActivity { it.setContentView(android.view.View(it)) }
      }
      kotlinx.coroutines.delay(DISTURB_SETTLE_MS)
      failures.cancel()
      hearing.cancel()
      assertTrue("no GL error is blamed on the draw, native failures=${reported.toList()}", reported.none { it.message.contains("GL ") })
      try { made.stopRecording().also { files.add(it.file) } } catch (_: MediaException.Camera) {}
      return@runBlocking
    }
    val clips = (1..2).map {
      try {
        made.startRecording()
        withTimeout(TIMEOUT_MS) { made.state.first { it.isRecording && it.recordedMs >= profile.minTakeMs } }
        if (holdMs > 0) kotlinx.coroutines.delay(holdMs)
        val shot = if (framing) {
          withTimeout(TIMEOUT_MS) { made.state.first { it.isRecording && it.recordedMs >= FRAMING_MS } }
          snapshot(launched, checkNotNull(framed.get()) { "take $it: the preview view was not reported" }, made, it)
        } else null
        val stopping = System.nanoTime()
        made.stopRecording().also { clip ->
          files.add(clip.file)
          android.util.Log.i("T29", "stop-to-clip ${(System.nanoTime() - stopping) / 1_000_000} ms, clip ${clip.durationMs} ms, ${describe(clip.file)}")
          if (shot != null) compare(shot, clip.file, it)
        }
      } catch (error: MediaException.Camera) {
        throw AssertionError("take $it of 2 failed: $error; availability=${heard.value}; native failures=${reported.toList()}; readers=${readings.toList()}; producer files before upright=${diagnostics.map(::describe)}", error)
      }
    }
    failures.cancel()
    hearing.cancel()
    assertNotEquals("two takes are two files", clips[0].file, clips[1].file)
    clips.forEach { clip ->
      val found = packets(clip.file)
      assertTrue("video packets in ${clip.file}", found.video > 0)
      assertEquals("the audio packets follow the profile", audio, found.audio > 0)
      if (audio) assertEquals(MediaFormat.MIMETYPE_AUDIO_AAC, found.audioMime)
      assertTrue("the clip is ${clip.durationMs} ms, the least take is ${profile.minTakeMs}", clip.durationMs.toULong() >= profile.minTakeMs)
      if (firstFrame) {
        val retriever = MediaMetadataRetriever()
        var frame: android.graphics.Bitmap? = null
        try {
          retriever.setDataSource(clip.file.absolutePath)
          frame = retriever.getFrameAtTime(0L, MediaMetadataRetriever.OPTION_CLOSEST_SYNC)
          assertNotNull("the first frame of ${clip.file} decodes", frame)
          android.util.Log.i("MediaLayerProbe", "PROBE take first frame lens=$lens width=${frame!!.width} height=${frame.height}")
          if (fourThree) {
            android.util.Log.i("MediaLayerProbe", "PROBE circle43 decoded=${frame.width}x${frame.height} clip.frame=${clip.frame} requested=${profile.videoSize} source=${checkNotNull(ready.facts).videoSize}")
            assertEquals("the decoded first frame is 960x1280, ${frame.width}x${frame.height}", 960 to 1280, frame.width to frame.height)
            assertEquals("clip.frame is 960x1280, ${clip.frame}", 960u to 1280u, clip.frame?.let { it.width to it.height })
          } else if (square480) {
            assertEquals("the decoded first frame is 480x480, ${frame.width}x${frame.height}", 480 to 480, frame.width to frame.height)
            assertEquals("clip.frame is 480x480, ${clip.frame}", 480u to 480u, clip.frame?.let { it.width to it.height })
          } else {
            assertTrue("the first frame is portrait, ${frame.width}x${frame.height}", frame.height > frame.width)
          }
        } finally {
          frame?.recycle()
          retriever.release()
        }
      }
    }
  }

  /** Diagnostic only: logs where the square circle preview sits on the sensor and how its picture compares to the recorded frame; it claims no similarity. */
  @Test
  fun circle_front_framing() = record(audio = false, lens = CameraLens.FRONT, kind = CaptureKind.CIRCLE, mirrored = true, framing = true)

  /** Diagnostic only: the owner profile of the circle at 960x1280 four-three, logs the CameraX source size, the requested size and the decoded size. */
  @Test
  fun circle_front_four_three() = record(audio = true, lens = CameraLens.FRONT, kind = CaptureKind.CIRCLE, mirrored = true, firstFrame = true, framing = true, fourThree = true)

  @Test
  fun portrait_first_frame_with_sound_on_back() = record(audio = true, lens = CameraLens.BACK, kind = CaptureKind.MOMENT, firstFrame = true)

  @Test
  fun portrait_first_frame_with_sound_on_front() = record(audio = true, lens = CameraLens.FRONT, kind = CaptureKind.MOMENT, firstFrame = true)

  @Test
  fun square_first_frame_with_sound_on_front() = record(audio = true, lens = CameraLens.FRONT, kind = CaptureKind.CIRCLE, mirrored = true, holdMs = 1_500, firstFrame = true, square480 = true)

  @Test
  fun square_first_frame_with_sound_on_back() = record(audio = true, lens = CameraLens.BACK, kind = CaptureKind.CIRCLE, holdMs = 1_500, firstFrame = true, square480 = true)

  /** INV-AUDIO-85 on the platform: the circle stop of the Yupi A16 case, then a voice at once while the preview lives, three times; a voice during a take is busy. */
  @Test
  fun inv_audio_85_a_voice_right_after_a_circle_stop_records_while_the_preview_lives() = runBlocking {
    val profile = captureProfile(CaptureKind.CIRCLE).copy(mirrorFrontVideo = true)
    val composed = CompletableDeferred<MediaCamera>()
    val launched = ActivityScenario.launch(ComponentActivity::class.java).also { scenario = it }
    launched.onActivity { activity ->
      activity.setContentView(ComposeView(activity).apply {
        setContent {
          MediaLayerProvider(checkNotNull(opened)) {
            val made = remember { MediaCamera(profile, CameraLens.FRONT, CameraXBackend(context), diagnosing()) }
            DisposableEffect(made) { onDispose { made.close() } }
            LaunchedEffect(made) { composed.complete(made) }
            MediaCameraPreview(made, Modifier.fillMaxSize())
          }
        }
      })
    }
    val camera = withTimeout(TIMEOUT_MS) { composed.await() }
    assertEquals(CameraPhase.READY, withTimeout(TIMEOUT_MS) { camera.state.first { it.isReady || it.phase == CameraPhase.FAILED } }.phase)
    repeat(3) { run ->
      camera.startRecording()
      withTimeout(TIMEOUT_MS) { camera.state.first { it.isRecording && it.recordedMs >= profile.minTakeMs } }
      val busy = MediaVoiceRecorder(context, maxDurationMs = 300_000)
      val during = withTimeout(VOICE_MS) { runCatching { busy.start(File(context.cacheDir, "busy-$run.m4a")) } }.exceptionOrNull()
      assertEquals("run $run: a voice during the take: $during", com.noma4i.medialayer.VoiceRefusal.MICROPHONE_BUSY, (during as? MediaException.Voice)?.reason)
      files.add(camera.stopRecording().file)
      val file = File(context.cacheDir, "voice-$run.m4a").also { files.add(it) }
      val recorder = MediaVoiceRecorder(context, maxDurationMs = 300_000)
      val asked = System.nanoTime()
      val started = withTimeout(VOICE_MS) { runCatching { recorder.start(file) } }
      println("V2V run=$run voice start returned after ${(System.nanoTime() - asked) / 1_000_000} ms: ${started.exceptionOrNull()}")
      assertEquals("run $run: the voice right after the circle stop records", null, started.exceptionOrNull())
      kotlinx.coroutines.delay(1_500)
      val voice = recorder.stop()
      assertTrue("run $run: the voice file has audio, ${voice.durationMs} ms", file.length() > 0 && voice.durationMs > 0L)
    }
  }

  @Test
  fun inv_capture_78_a_lens_change_during_a_take_gives_no_gl_failure() = record(audio = false, disturb = Disturbance.LENS)

  @Test
  fun inv_capture_78_the_preview_leaving_during_a_take_gives_no_gl_failure() = record(audio = false, disturb = Disturbance.PREVIEW)

  @Test
  fun two_takes_with_sound_are_two_mp4_files_with_video_and_aac_packets() = record(audio = true)

  @Test
  fun two_circle_takes_from_the_front_camera_with_the_mirror_are_two_mp4_files_with_video_and_aac_packets() = record(audio = true, lens = CameraLens.FRONT, kind = CaptureKind.CIRCLE, mirrored = true)

  /** INV-AUDIO-71: the wait after the stop of a 9 s take (the circle and moment cap is 10 s) is judged from the ledger of the take, the file is not read after the stop. */
  @Test
  fun inv_audio_71_a_nine_second_take_with_sound_is_delivered_covered() = record(audio = true, holdMs = 9_000)

  @Test
  fun two_takes_without_sound_are_two_mp4_files_with_video_packets_only() = record(audio = false)

  private companion object {
    const val VOICE_MS = 10_000L
    const val TIMEOUT_MS = 30_000L
    const val DISTURB_SETTLE_MS = 2_000L
    const val FRAMING_MS = 500uL
    const val GRID = 24
    const val SCALE_MIN = 0.70
    const val SCALE_MAX = 1.30
    const val FLAT = 2.0
  }
}
