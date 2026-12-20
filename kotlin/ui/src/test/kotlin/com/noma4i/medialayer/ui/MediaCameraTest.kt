package com.noma4i.medialayer.ui

import com.noma4i.medialayer.checkCaptureProfile
import android.app.Application
import android.content.ContextWrapper
import android.graphics.Bitmap
import android.os.Looper
import android.view.View
import android.view.ViewGroup
import androidx.camera.core.ImageAnalysis
import androidx.camera.view.PreviewView
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.lifecycle.LifecycleOwner
import androidx.test.core.app.ApplicationProvider
import com.noma4i.medialayer.CameraFacts
import com.noma4i.medialayer.CameraLens
import com.noma4i.medialayer.CameraPhase
import com.noma4i.medialayer.CameraRefusal
import com.noma4i.medialayer.CaptureAspect
import com.noma4i.medialayer.CaptureEvent
import com.noma4i.medialayer.FpsRange
import com.noma4i.medialayer.formatCandidates
import com.noma4i.medialayer.pickFormat
import com.noma4i.medialayer.CaptureKind
import com.noma4i.medialayer.CaptureMode
import com.noma4i.medialayer.CaptureProfile
import com.noma4i.medialayer.FaultKind
import com.noma4i.medialayer.ImageSize
import com.noma4i.medialayer.MediaException
import com.noma4i.medialayer.PhotoFlash
import com.noma4i.medialayer.PixelSize
import com.noma4i.medialayer.PreviewPoint
import com.noma4i.medialayer.RecordEnd
import com.noma4i.medialayer.VideoStabilization
import com.noma4i.medialayer.TakeOutcome
import com.noma4i.medialayer.NativeFailure
import com.noma4i.medialayer.FailureSource
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.flow.take
import kotlinx.coroutines.flow.toList
import com.noma4i.medialayer.cameraRefusalText
import com.noma4i.medialayer.captureProfile
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.CompletableDeferred
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.After
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf

private val APP_PCM = PcmSpec(android.media.MediaRecorder.AudioSource.MIC, 44_100, android.media.AudioFormat.CHANNEL_IN_MONO, android.media.AudioFormat.ENCODING_PCM_16BIT)

private object NoTap : CameraAudioTap {
  override fun onTimebase(generation: Long, originNanos: Long) = Unit
  override fun onPcm(chunk: PcmChunk) = Unit
}

/** The microphones of one Android app: a source started while another source of the app records is silenced before its first PCM, as the A16 does. */
private class AppMicrophones {
  val live = java.util.concurrent.ConcurrentHashMap<String, Long>()
  private val generations = java.util.concurrent.atomic.AtomicLong()
  private val events = java.util.concurrent.Executors.newSingleThreadExecutor()
  /** The system silences every new source before its first PCM, as a muted microphone does. */
  @Volatile var muted = false

  fun microphone(name: String, listener: RecordingAudioListener) = object : CameraMicrophone {
    override fun start(spec: PcmSpec): Long {
      val generation = generations.incrementAndGet()
      val shared = muted || live.keys.any { it != name }
      if (!shared) live[name] = generation
      events.execute { if (shared) listener.onSilenced(generation, true) else listener.onLive(generation); TestSignal.fire() }
      return generation
    }
    override fun stop(generation: Long) { live.remove(name, generation); TestSignal.fire() }
    override fun close() = Unit
  }
}

/** The voice take on the app's microphones: it starts on the first sound and is refused on a silenced source. */
private class AppVoiceCapture(private val link: () -> AudioLink?, private val microphones: AppMicrophones) : VoiceCapture {
  @Volatile private var input: CameraAudioInput? = null
  override suspend fun start(file: File, maxDurationMs: ULong, ticket: RecordingTicket, onLimit: () -> Unit, onFailure: (Exception) -> Unit) {
    val heard = CompletableDeferred<CaptureAudioIssue>()
    input = CameraAudioInput(checkNotNull(link()), APP_PCM, NoTap, { heard.complete(it) }, com.noma4i.medialayer.RecordingKind.VOICE) { microphones.microphone("voice", it) }
    if (heard.await() != CaptureAudioIssue.ACTIVE) { stop(); throw VoiceRefused(com.noma4i.medialayer.VoiceRefusal.MICROPHONE_SILENT) }
    file.writeBytes(byteArrayOf(1, 2, 3))
  }
  override fun peak(): Float = 0f
  override fun stop() { input?.close(); input = null }
}

private class FakeBackend : CaptureBackend {
  val log = CopyOnWriteArrayList<String>()
  val mainCalls = AtomicInteger()
  @Volatile private var sink: (CaptureEvent) -> Unit = {}
  @Volatile private var audioSink: (CaptureAudioIssue) -> Unit = {}
  /** The length the fake writer reports for a finished take; null makes the writer fail the take. */
  @Volatile var durationUs: Long? = 2_000_000L
  @Volatile var frame: ImageSize? = ImageSize(720u, 1280u)
  @Volatile var tap: ImageAnalysis.Analyzer? = null
  @Volatile var recordingFile: File? = null
  @Volatile var photoFails = false
  @Volatile var photoGate: java.util.concurrent.CountDownLatch? = null
  @Volatile var hasFlash = true
  /** The lowest zoom ratio the fake device reports when it opens. */
  @Volatile var zoomMinimum = 1f
  /** The facts the fake device reports when it opens. */
  @Volatile var facts = CameraFacts(false, false, false, false, false, false, null, null, null, null, null, false, false, false, false)
  /** While false, a bind emits no Opened: a test sends it itself. */
  @Volatile var opensOnBind = true
  @Volatile var recordedProfile: CaptureProfile? = null
  @Volatile var torchFailure: Exception? = null
  @Volatile var zoomFailure: Exception? = null
  val recordedReads = AtomicInteger()
  override val photoSize: PixelSize? = PixelSize(3000u, 4000u)

  fun emit(event: CaptureEvent) {
    if (event is CaptureEvent.RecordFinished && event.end != RecordEnd.FAILED && durationUs == null) return sink(CaptureEvent.RecordFinished(RecordEnd.FAILED))
    sink(event)
  }

  /** The microphone sound reported after a take begins, as CameraX AudioStats do; C4 turns it off to hold it. */
  var soundOnRecord = true

  fun audioIssue(issue: CaptureAudioIssue) = audioSink(issue)

  fun count(entry: String) = log.count { it == entry }

  private fun note(entry: String) {
    log.add(entry)
    if (Looper.myLooper() == Looper.getMainLooper()) mainCalls.incrementAndGet()
    TestSignal.fire()
  }

  override fun setSink(sink: (CaptureEvent) -> Unit) {
    this.sink = sink
  }

  override fun setAudioIssueSink(sink: (CaptureAudioIssue) -> Unit) { audioSink = sink }

  override fun setHost(view: PreviewView?, owner: LifecycleOwner?) = Unit

  override fun bind(lens: CameraLens, profile: CaptureProfile) {
    note("bind $lens")
    if (!opensOnBind) return
    emit(CaptureEvent.Opened(zoomMinimum, 20f, facts.copy(hasTorch = hasFlash, hasPhotoFlash = hasFlash)))
    emit(CaptureEvent.Streaming(true))
  }

  override fun unbind() { note("unbind") }

  override suspend fun takePhoto(file: File, flash: PhotoFlash, profile: CaptureProfile) {
    note("photo flash=${flash.name.lowercase()}")
    photoGate?.await()
    if (photoFails) throw IllegalStateException("fake")
    file.writeBytes(byteArrayOf(1, 2, 3))
  }

  override fun beginRecording(file: File, profile: CaptureProfile, lens: CameraLens) {
    note("record $lens")
    recordedProfile = profile
    recordingFile = file
    file.writeBytes(byteArrayOf(1, 2, 3))
    emit(CaptureEvent.RecordStarted)
    if (soundOnRecord && profile.audio) audioIssue(CaptureAudioIssue.ACTIVE)
  }

  /** While set, the writer never reports the end of a stopped take. */
  @Volatile var finishHeld = false

  override fun endRecording() {
    note("endRecording")
    if (finishHeld) return
    if (holdStops) return run { heldStops.add { emit(CaptureEvent.RecordFinished(RecordEnd.COMPLETED)) }; note("endRecording held") }
    emit(CaptureEvent.RecordFinished(RecordEnd.COMPLETED))
  }

  /** While set, a stop of the take waits for [finalizeHeldStops], as CameraX waits for its Finalize event. */
  @Volatile var holdStops = false
  val heldStops = CopyOnWriteArrayList<() -> Unit>()

  fun finalizeHeldStops() {
    holdStops = false
    heldStops.toList().also { heldStops.clear() }.forEach { it() }
  }

  override fun recordedMs(): Long {
    recordedReads.incrementAndGet()
    return 700
  }

  override fun setTorch(on: Boolean) {
    note("torch $on")
    torchFailure?.let { throw it }
  }

  override fun setZoom(ratio: Float) {
    note("zoom $ratio")
    zoomFailure?.let { throw it }
  }

  override fun rampZoom(ratio: Float, rampMs: UInt, done: (Throwable?) -> Unit) {
    note("ramp $ratio $rampMs")
    if (holdControls) heldControls.add(ratio to done) else done(zoomFailure)
  }

  /** While set, a zoom or torch request waits in [heldControls] for the test to complete it, as a CameraX future does. */
  @Volatile var holdControls = false
  val heldControls = CopyOnWriteArrayList<Pair<Any, (Throwable?) -> Unit>>()

  override fun setTorch(on: Boolean, done: (Throwable?) -> Unit) {
    if (!holdControls) return super.setTorch(on, done)
    heldControls.add(on to done)
    note("torch $on")
  }

  override fun setZoom(ratio: Float, done: (Throwable?) -> Unit) {
    if (!holdControls) return super.setZoom(ratio, done)
    heldControls.add(ratio to done)
    note("zoom $ratio")
  }

  /** The hardware settles the focus of a request when the test completes its held [done]. */
  val heldFocus = CopyOnWriteArrayList<(Boolean) -> Unit>()

  override fun focus(id: ULong, point: PreviewPoint, lock: Boolean, done: (Boolean) -> Unit) {
    heldFocus.add(done)
    note("focus $id lock=$lock")
  }

  override fun releaseFocus() = note("release focus")

  override fun setFrameTap(analyzer: ImageAnalysis.Analyzer?) {
    tap = analyzer
    TestSignal.fire()
  }

  override fun sensorToView(): android.graphics.Matrix? = null
}

private class Counters {
  val taken = AtomicInteger()
  val released = AtomicInteger()
  val qualities = CopyOnWriteArrayList<Double>()
  val mainCalls = AtomicInteger()
  val framings = CopyOnWriteArrayList<Pair<Boolean, PixelSize?>>()
  val takePresets = CopyOnWriteArrayList<PixelSize?>()
  val presetCalls = CopyOnWriteArrayList<PixelSize>()
  /** The size of the file the preset photo pass writes; null means the raw photo already has the preset size and the pass writes nothing. */
  @Volatile var presetSize: PixelSize? = null
  @Volatile var frameFailure: Exception? = null
  @Volatile var sessionFailure: Exception? = null
  @Volatile var shotFailure: Exception? = null
  @Volatile var focusAnswer = com.noma4i.medialayer.FocusAnswer.GRANTED

  fun checkThread() {
    if (Looper.myLooper() == Looper.getMainLooper()) mainCalls.incrementAndGet()
  }
}

private class Rig(val camera: MediaCamera, val backend: FakeBackend, val counters: Counters, val directory: File, val fixture: AudioFixture) {
  val audio: AudioLink get() = fixture.link
  val host = Any()

  fun attach() = camera.attachPreview(host, null, null)

  fun detach() = camera.detachPreview(host)

  fun files(): List<String> = (directory.list() ?: emptyArray()).sorted()
}

private fun eventually(condition: String, holds: () -> Boolean) {
  TestSignal.await(condition, 5_000, holds)
}

@RunWith(MediaLayerTestRunner::class)
@OptIn(ExperimentalCoroutinesApi::class, MediaLayerTestingApi::class)
class MediaCameraTest {
  private val context = ApplicationProvider.getApplicationContext<Application>()
  private val fixtures = mutableListOf<AudioFixture>()
  @After fun closeAudio() { fixtures.forEach { it.close() } }

  @get:Rule
  val compose = createComposeRule()

  private fun rig(profile: CaptureProfile = captureProfile(CaptureKind.PHOTO), lens: CameraLens = CameraLens.BACK, scope: CoroutineScope = CoroutineScope(Dispatchers.Default), app: AppPath? = null, screen: ScreenSwitch = ScreenSwitch(), configure: (FakeBackend, Counters) -> Unit = { _, _ -> }): Rig {
    val backend = FakeBackend()
    val counters = Counters()
    configure(backend, counters)
    val directory = File(context.cacheDir, "camera-${System.nanoTime()}")
    val fixture = AudioFixture(context).also { fixtures.add(it) }
    fixture.port.answer = counters.focusAnswer
    val audio: () -> AudioLink? = if (app != null) { { Media.link } } else { { fixture.link } }
    val services = CameraServices(
      admitSession = { _ ->
        counters.checkThread()
        counters.sessionFailure?.let { throw it }
        counters.taken.incrementAndGet()
        AutoCloseable { counters.released.incrementAndGet(); TestSignal.fire() }
      },
      admitShot = { _ ->
        counters.checkThread()
        counters.shotFailure?.let { throw it }
        counters.taken.incrementAndGet()
        AutoCloseable { counters.released.incrementAndGet(); TestSignal.fire() }
      },
      audio = audio,
      clipInfo = { _ -> backend.durationUs?.let { com.noma4i.medialayer.MediaInfo((it / 1000).toULong(), backend.frame) } },
      presetPhoto = { raw, target, _, _ ->
        counters.presetCalls.add(target)
        counters.presetSize?.let { size ->
          val made = File(raw.parentFile, "preset-${System.nanoTime()}.jpg")
          made.outputStream().use { Bitmap.createBitmap(size.width.toInt(), size.height.toInt(), Bitmap.Config.ARGB_8888).compress(Bitmap.CompressFormat.JPEG, 90, it) }
          made
        }
      },
      frameTake = { _, square, size, preset ->
        counters.framings.add(square to size)
        counters.takePresets.add(preset)
        counters.frameFailure?.let { throw it }
        if (size != null) backend.frame = ImageSize(size.width, size.height)
      },
      upright = { raw, quality ->
        counters.checkThread()
        counters.qualities.add(quality)
        val made = File(raw.parentFile, "made-${System.nanoTime()}.jpg")
        made.outputStream().use { Bitmap.createBitmap(3, 5, Bitmap.Config.ARGB_8888).compress(Bitmap.CompressFormat.JPEG, 90, it) }
        made
      },
      directory = { directory }
    )
    return Rig(MediaCamera(profile, lens, backend, services, scope, screen = screen.awake()), backend, counters, directory, fixture)
  }

  private fun ready(rig: Rig) {
    rig.attach()
    eventually("ready") { rig.camera.state.value.phase == CameraPhase.READY }
  }

  private val moment get() = captureProfile(CaptureKind.MOMENT)

  @Test
  fun cameraServicesResolveDirectoryOnFirstUse() {
    var calls = 0
    val countingContext = object : ContextWrapper(context) {
      override fun getCacheDir(): File {
        calls++
        return super.getCacheDir()
      }
    }
    val services = CameraServices.live(countingContext)
    assertEquals(0, calls)
    val directory = services.directory()
    assertEquals(1, calls)
    assertEquals(directory, services.directory())
    assertEquals(1, calls)
  }

  @Test
  fun inv_capture_13_theSessionTakesItsMemoryBeforeTheBindAndGivesItBackWhenThePreviewLeaves() {
    val rig = rig()
    ready(rig)
    assertEquals(1 to 0, rig.counters.taken.get() to rig.counters.released.get())
    rig.detach()
    eventually("released") { rig.counters.released.get() == 1 }
    assertEquals(1, rig.backend.count("unbind"))
  }

  @Test
  fun inv_capture_13_aRefusalOfTheMemoryBudgetFailsTheCameraWithoutABind() {
    val rig = rig { _, counters -> counters.sessionFailure = MediaException.Overloaded("no memory") }
    rig.attach()
    eventually("failed") { rig.camera.state.value.phase == CameraPhase.FAILED }
    assertEquals(CameraRefusal.MEMORY, rig.camera.state.value.fault)
    assertTrue(rig.backend.log.none { it.startsWith("bind") })
  }

  @Test
  fun inv_capture_13_theMemoryOfAShotIsGivenBackAfterAPhotoAndAfterAFailedPhoto() = runBlocking {
    val rig = rig()
    ready(rig)
    rig.camera.takePhoto()
    assertEquals(2 to 1, rig.counters.taken.get() to rig.counters.released.get())
    rig.backend.photoFails = true
    assertThrows(MediaException.Camera::class.java) { runBlocking { rig.camera.takePhoto() } }
    assertEquals(3 to 2, rig.counters.taken.get() to rig.counters.released.get())
    assertEquals(CameraRefusal.PHOTO_FAILED, rig.camera.state.value.fault)
    rig.counters.shotFailure = MediaException.Overloaded("no memory")
    val refused = assertThrows(MediaException.Camera::class.java) { runBlocking { rig.camera.takePhoto() } }
    assertEquals(CameraRefusal.MEMORY, refused.reason)
  }

  @Test
  fun inv_capture_15_aPhotoIsAnUprightJpegFileWithItsSizeAndTheLensAndTheRawFileIsGone() = runBlocking {
    val rig = rig(captureProfile(CaptureKind.PHOTO), CameraLens.FRONT)
    ready(rig)
    val photo = rig.camera.takePhoto()
    assertEquals(Triple(3, 5, CameraLens.FRONT), Triple(photo.width, photo.height, photo.lens))
    assertTrue(photo.file.name.startsWith("capture-") && photo.file.extension == "jpg" && photo.file.isFile)
    assertEquals(listOf(0.9), rig.counters.qualities.toList())
    assertEquals(listOf(photo.file.name), rig.files())
    assertFalse(rig.camera.state.value.shooting)
  }

  private val photoMovie get() = moment.copy(mode = CaptureMode.PHOTO_VIDEO, photoSize = PixelSize(3000u, 4000u), maxDurationMs = 60_000UL)

  @Test
  fun inv_capture_94_photo_movie_photo_on_one_preview() = runBlocking {
    val rig = rig(photoMovie)
    try {
      ready(rig)
      val first = rig.camera.takePhoto()
      rig.camera.startRecording()
      val clip = rig.camera.stopRecording()
      eventually("ready after the movie") { rig.camera.state.value.phase == CameraPhase.READY }
      val second = rig.camera.takePhoto()
      assertEquals("one bind serves the photos and the movie", 1, rig.backend.count("bind BACK"))
      assertEquals(1, rig.backend.count("record BACK"))
      assertEquals(2, rig.backend.count("photo flash=off"))
      assertEquals(setOf(first.file.name, clip.file.name, second.file.name), rig.files().toSet())
      assertFalse(rig.camera.state.value.shooting)
    } finally {
      removeRig(rig)
    }
    Unit
  }

  private fun removeRig(rig: Rig) {
    rig.camera.close()
    check(!rig.directory.exists() || rig.directory.deleteRecursively()) { "rig directory not removed" }
  }

  @Test
  fun inv_capture_94_denied_movie_keeps_photos() = runBlocking {
    AppPath(permission = TogglePermission(false)).use { app ->
      val rig = rig(photoMovie, app = app)
      try {
        ready(rig)
        rig.camera.takePhoto()
        val refused = assertThrows(MediaException.Camera::class.java) { runBlocking { rig.camera.startRecording() } }
        assertEquals(CameraRefusal.PERMISSION_DENIED, refused.reason)
        assertEquals(CameraPhase.READY, rig.camera.state.value.phase)
        val photo = rig.camera.takePhoto()
        assertEquals("the refused movie does not rebind", 1, rig.backend.count("bind BACK"))
        assertEquals(0, rig.backend.count("record BACK"))
        assertTrue(rig.files().contains(photo.file.name))
        assertEquals(2, rig.files().size)
      } finally {
        removeRig(rig)
      }
    }
    Unit
  }

  @Test
  fun inv_capture_94_native_outputs_and_audio() {
    val photo = captureProfile(CaptureKind.PHOTO)
    val video = moment.copy(audio = true)
    val dual = photoMovie.copy(audio = true)
    val plans = listOf(photo, video, dual).map { it.bindPlan() }
    assertEquals(listOf(true, false, true), plans.map { it.photo })
    assertEquals(listOf(false, true, true), plans.map { it.video })
    assertEquals("single modes keep the permission at the bind, the dual preview never asks for the microphone", listOf(false, true, false), plans.map { it.audioAtBind })
    assertEquals("the pending recording of a movie carries the sound", listOf(false, true, true), plans.map { it.audioAtStart })
    val quiet = dual.copy(audio = false).bindPlan()
    assertTrue(quiet.photo && quiet.video)
    assertFalse("audio false never asks for a microphone", quiet.audioAtBind || quiet.audioAtStart)
  }

  @Test
  fun inv_api_63_a_camera_preview_on_screen_keeps_the_screen_on() = runBlocking {
    val screen = ScreenSwitch()
    val rig = rig(moment, screen = screen)
    assertFalse(screen.on)

    ready(rig)
    eventually("the screen stays on while the capture screen shows the preview") { screen.on }

    rig.camera.startRecording()
    rig.camera.stopRecording()
    assertTrue("a recording keeps the hold of its preview", screen.on)

    rig.detach()
    eventually("the screen may sleep after the preview leaves") { !screen.on }
  }

  @Test
  fun inv_capture_14_aThrownAwayShortAndFailedRecordingLeavesNoFileAndADeliveredOneStays() = runBlocking {
    val rig = rig(moment)
    ready(rig)
    rig.camera.startRecording()
    val delivered = rig.camera.stopRecording()
    assertEquals(Triple(2000L, 720u, CameraLens.BACK), Triple(delivered.durationMs, delivered.frame?.width, delivered.lens))
    assertEquals(listOf(delivered.file.name), rig.files())
    eventually("ready") { rig.camera.state.value.phase == CameraPhase.READY }

    rig.backend.durationUs = 300_000L
    rig.camera.startRecording()
    val tooShort = assertThrows(MediaException.Camera::class.java) { runBlocking { rig.camera.stopRecording() } }
    assertEquals(CameraRefusal.TOO_SHORT to cameraRefusalText(CameraRefusal.TOO_SHORT), tooShort.reason to tooShort.detail)
    assertEquals(listOf(delivered.file.name), rig.files())

    rig.backend.durationUs = null
    eventually("ready again") { rig.camera.state.value.phase == CameraPhase.READY }
    rig.camera.startRecording()
    assertThrows(MediaException.Camera::class.java) { runBlocking { rig.camera.stopRecording() } }
    assertEquals(CameraRefusal.RECORD_FAILED, rig.camera.state.value.fault)
    assertEquals(listOf(delivered.file.name), rig.files())

    eventually("ready third") { rig.camera.state.value.phase == CameraPhase.READY }
    rig.camera.startRecording()
    rig.camera.cancelRecording()
    eventually("ready after cancel") { rig.camera.state.value.phase == CameraPhase.READY }
    assertEquals(listOf(delivered.file.name), rig.files())
  }

  @Test
  fun inv_call_13_aCallThrowsARunningVideoRecordingAwayWithTheInCallRefusalAndRefusesANewOne() = runBlocking {
    val rig = rig(moment)
    ready(rig)
    rig.camera.startRecording()

    rig.fixture.port.send(FocusSignal.PhoneCall(true))
    eventually("call revokes recording") { !rig.audio.isRecording && rig.camera.state.value.phase != CameraPhase.RECORDING }
    try {
      val ended = assertThrows(MediaException.Camera::class.java) { runBlocking { rig.camera.stopRecording() } }
      assertEquals(CameraRefusal.IN_CALL to cameraRefusalText(CameraRefusal.IN_CALL), ended.reason to ended.detail)
      assertTrue(rig.files().isEmpty())
      eventually("ready after the call") { rig.camera.state.value.phase == CameraPhase.READY }

      val refused = assertThrows(MediaException.Camera::class.java) { runBlocking { rig.camera.startRecording() } }
      assertEquals(CameraRefusal.IN_CALL, refused.reason)
    } finally {
      rig.fixture.port.send(FocusSignal.PhoneCall(false))
    }
  }

  @Test
  fun inv_audio_80_aDrivenSystemEventThrowsACameraTakeAwayWithItsRefusal() = runBlocking {
    for ((signal, expected) in listOf(
      AudioDriveSignal.StartCall to CameraRefusal.IN_CALL,
      AudioDriveSignal.BeginInterruption to CameraRefusal.INTERRUPTED
    )) {
      val rig = rig(moment)
      ready(rig)
      rig.camera.startRecording()

      rig.audio.drive(signal)

      eventually("the take ended by $signal") { rig.camera.state.value.phase != CameraPhase.RECORDING }
      val ended = assertThrows(MediaException.Camera::class.java) { runBlocking { rig.camera.stopRecording() } }
      assertEquals(signal.toString(), expected, ended.reason)
      assertTrue(rig.files().isEmpty())
    }
  }

  @Test
  fun inv_audio_71_a_take_the_ledger_covers_is_delivered_with_the_file_untouched_after_the_stop() = runBlocking {
    val rig = rig(moment)
    ready(rig)
    rig.camera.startRecording()
    val clip = rig.camera.stopRecording()
    assertEquals(listOf<Byte>(1, 2, 3), clip.file.readBytes().toList())
  }

  @Test
  fun inv_capture_51_the_length_of_a_clip_is_the_length_its_writer_reported_with_the_writer_frame() = runBlocking {
    val rig = rig(moment)
    ready(rig)
    rig.backend.durationUs = 2_345_678L
    rig.backend.frame = ImageSize(540u, 960u)
    rig.camera.startRecording()
    val clip = rig.camera.stopRecording()
    assertEquals(2_345L to ImageSize(540u, 960u), clip.durationMs to clip.frame)
  }

  @Test
  fun inv_capture_13_a_session_reservation_that_fails_is_refused_by_its_kind() {
    val rows = listOf<Pair<Exception, CameraRefusal>>(
      MediaException.Closed() to CameraRefusal.NOT_READY,
      MediaException.Overloaded("no memory") to CameraRefusal.MEMORY,
      IllegalStateException("boom") to CameraRefusal.NOT_READY
    )
    rows.forEach { (failure, refusal) ->
      val rig = rig { _, counters -> counters.sessionFailure = failure }
      rig.attach()
      eventually("failed by $failure") { rig.camera.state.value.phase == CameraPhase.FAILED }
      assertEquals("$failure", refusal, rig.camera.state.value.fault)
    }
  }

  @Test
  fun inv_capture_13_a_shot_reservation_that_fails_is_refused_by_its_kind() = runBlocking {
    val rows = listOf<Pair<Exception, CameraRefusal>>(
      MediaException.Closed() to CameraRefusal.NOT_READY,
      MediaException.Overloaded("no memory") to CameraRefusal.MEMORY,
      IllegalStateException("boom") to CameraRefusal.NOT_READY
    )
    rows.forEach { (failure, refusal) ->
      val rig = rig()
      ready(rig)
      rig.counters.shotFailure = failure
      val refused = assertThrows(MediaException.Camera::class.java) { runBlocking { rig.camera.takePhoto() } }
      assertEquals("$failure", refusal, refused.reason)
    }
  }

  @Test
  fun inv_capture_33_after_a_silent_take_the_next_take_starts_because_camerax_reports_sound_only_during_a_take() = runBlocking {
    val rig = rig(moment)
    ready(rig)
    rig.camera.startRecording()
    rig.backend.audioIssue(CaptureAudioIssue.SILENCED)
    eventually("the take ended") { rig.camera.state.value.phase != CameraPhase.RECORDING }
    rig.camera.stopRecording()
    val before = rig.backend.log.count { it.startsWith("record ") }

    rig.camera.startRecording()

    assertEquals("the next take began on the hardware", before + 1, rig.backend.log.count { it.startsWith("record ") })
    eventually("recording") { rig.camera.state.value.phase == CameraPhase.RECORDING }
  }

  @Test
  fun inv_capture_14_theOrphansOfAnEarlierRunAreRemovedAndOtherFilesStay() {
    val directory = File(context.cacheDir, "sweep-${System.nanoTime()}").apply { mkdirs() }
    listOf("capture-a.jpg", "capture-b.mp4", "keep.txt", "voice-a.m4a").forEach { File(directory, it).writeBytes(byteArrayOf(1)) }
    CaptureFiles.sweepOrphans(directory)
    assertEquals(listOf("keep.txt", "voice-a.m4a"), directory.list()!!.sorted())
  }

  @Test
  fun inv_capture_16_commandsFromTheMainThreadRunNoHardwareCoreOrFileWorkOnIt() = runBlocking {
    val rig = rig(moment)
    rig.attach()
    eventually("ready") { rig.camera.state.value.phase == CameraPhase.READY }
    rig.camera.setTorch(true)
    rig.camera.zoomBy(2.0)
    rig.camera.setLens(CameraLens.FRONT)
    eventually("front ready") { rig.camera.state.value.lens == CameraLens.FRONT && rig.camera.state.value.phase == CameraPhase.READY }
    rig.camera.startRecording()
    rig.camera.stopRecording()
    rig.detach()
    eventually("unbound") { rig.backend.count("unbind") == 1 }
    assertEquals(0, rig.backend.mainCalls.get())
    assertEquals(0, rig.counters.mainCalls.get())
  }

  @Test
  fun inv_capture_17_thePreviewLeavingReleasesTheCameraAndTheReturnBindsAgain() {
    val rig = rig()
    ready(rig)
    val second = Any()
    rig.camera.attachPreview(second, null, null)
    rig.camera.detachPreview(second)
    Thread.sleep(50)
    assertEquals(1 to 0, rig.backend.count("bind BACK") to rig.backend.count("unbind"))
    rig.detach()
    eventually("released") { rig.backend.count("unbind") == 1 && rig.camera.state.value.phase == CameraPhase.IDLE }
    rig.attach()
    eventually("bound again") { rig.backend.count("bind BACK") == 2 && rig.camera.state.value.phase == CameraPhase.READY }
  }

  @Test
  fun inv_capture_17_theCameraFollowsTheCompositionOfThePreview() {
    val rig = rig()
    var shown by mutableStateOf(true)
    compose.setContent {
      val context = LocalContext.current
      if (shown) androidx.compose.runtime.DisposableEffect(rig.camera) {
        rig.camera.attachPreview(this, cameraPreviewView(context), null)
        onDispose { rig.camera.detachPreview(this) }
      }
    }
    eventually("bound") { rig.backend.count("bind BACK") == 1 }
    shown = false
    compose.waitForIdle()
    eventually("unbound") { rig.backend.count("unbind") == 1 }
  }

  @Test
  fun inv_capture_23_thePreviewViewFillsTheFrame() {
    val view = cameraPreviewView(context)
    assertEquals(PreviewView.ScaleType.FILL_CENTER, view.scaleType)
    assertEquals(PreviewView.ImplementationMode.COMPATIBLE, view.implementationMode)
  }

  @Test
  fun cameraPreviewModesSelectTheRequestedView() {
    val rig = rig()
    lateinit var root: View
    var direct by mutableStateOf(false)
    compose.setContent {
      root = LocalView.current
      if (direct) MediaCameraPreview(rig.camera, mode = CameraPreviewMode.Direct)
      else MediaCameraPreview(rig.camera)
    }
    fun findPreview(view: View): PreviewView? {
      if (view is PreviewView) return view
      if (view is ViewGroup) {
        for (index in 0 until view.childCount) {
          findPreview(view.getChildAt(index))?.let { return it }
        }
      }
      return null
    }
    compose.runOnIdle {
      assertEquals(PreviewView.ImplementationMode.COMPATIBLE, checkNotNull(findPreview(root)).implementationMode)
      direct = true
    }
    compose.runOnIdle {
      assertEquals(PreviewView.ImplementationMode.PERFORMANCE, checkNotNull(findPreview(root)).implementationMode)
    }
    rig.camera.close()
  }

  @Test
  fun inv_capture_23b_thePreviewViewDrawsNothingUntilItsFirstFrame() {
    val view = cameraPreviewView(context)
    assertEquals(android.graphics.Color.TRANSPARENT, (view.background as? android.graphics.drawable.ColorDrawable)?.color)
    assertEquals(android.view.View.VISIBLE, view.visibility)
    assertEquals(1f, view.alpha, 0f)
    applyStreamState(view, PreviewView.StreamState.STREAMING)
    applyStreamState(view, PreviewView.StreamState.IDLE)
    assertEquals(android.view.View.VISIBLE, view.visibility)
    assertEquals(1f, view.alpha, 0f)
  }

  @Test
  fun inv_capture_18_anIdleCameraHoldsNoSessionNoTickerAndNoFrameOutput() = runTest {
    val rig = rig(moment, scope = backgroundScope)
    advanceTimeBy(10_000)
    runCurrent()
    assertTrue(rig.backend.log.isEmpty() && rig.backend.tap == null && rig.counters.taken.get() == 0)
    rig.attach()
    rig.camera.awaitQueue()
    runCurrent()
    rig.camera.state.first { it.phase == CameraPhase.READY }
    rig.camera.startRecording()
    rig.camera.awaitQueue()
    runCurrent()
    advanceTimeBy(1_000)
    runCurrent()
    assertTrue(rig.backend.recordedReads.get() > 0)
    rig.camera.stopRecording()
    rig.camera.awaitQueue()
    val reads = rig.backend.recordedReads.get()
    advanceTimeBy(10_000)
    runCurrent()
    assertEquals("the ticker stops with the recording", reads, rig.backend.recordedReads.get())
  }

  @Test
  fun inv_capture_19_aResetRestartsOnceAndTheSecondOneFailsUntilThePreviewReturns() {
    val rig = rig()
    ready(rig)
    rig.backend.emit(CaptureEvent.Fault(FaultKind.RESET))
    eventually("rebound") { rig.backend.count("bind BACK") == 2 && rig.camera.state.value.phase == CameraPhase.READY }
    assertEquals(1, rig.backend.count("unbind"))
    rig.backend.emit(CaptureEvent.Fault(FaultKind.RESET))
    eventually("failed") { rig.camera.state.value.phase == CameraPhase.FAILED }
    assertEquals(CameraRefusal.BUSY, rig.camera.state.value.fault)
    rig.detach()
    rig.attach()
    eventually("ready again") { rig.camera.state.value.phase == CameraPhase.READY }
    rig.backend.emit(CaptureEvent.Fault(FaultKind.RESET))
    eventually("restarted again") { rig.backend.count("bind BACK") >= 4 && rig.camera.state.value.phase == CameraPhase.READY }
  }

  @Test
  fun inv_capture_20_aRecordingStartsOnTheEventOfTheHardwareEndsByTheLimitAndKeepsItsClip() = runBlocking {
    val rig = rig(moment)
    ready(rig)
    rig.camera.startRecording()
    assertEquals(CameraPhase.RECORDING, rig.camera.state.value.phase)
    eventually("length published") { rig.camera.state.value.recordedMs == 700UL }
    rig.backend.emit(CaptureEvent.RecordFinished(RecordEnd.LIMIT_REACHED))
    eventually("settled") { rig.camera.state.value.phase == CameraPhase.READY }
    val clip = rig.camera.stopRecording()
    assertEquals(2000L to "mp4", clip.durationMs to clip.file.extension)
    assertTrue(clip.file.isFile)
  }

  @Test
  fun inv_capture_20_aLensChangeDuringARecordingThrowsItAwayAndBindsTheOtherSide() = runBlocking {
    val rig = rig(moment)
    ready(rig)
    rig.camera.startRecording()
    val recorded = rig.backend.recordingFile!!
    rig.camera.setLens(CameraLens.FRONT)
    eventually("front bound") { rig.backend.count("bind FRONT") == 1 && rig.camera.state.value.phase == CameraPhase.READY }
    assertEquals(CameraLens.FRONT, rig.camera.state.value.lens)
    assertFalse(recorded.exists())
    assertThrows(MediaException.Camera::class.java) { runBlocking { rig.camera.stopRecording() } }
    Unit
  }

  @Test
  fun inv_capture_20_thePreviewLeavingDuringARecordingThrowsTheClipAwayAndFreesTheCameraAndTheMicrophone() = runBlocking {
    val rig = rig(moment)
    ready(rig)
    rig.camera.startRecording()
    val recorded = rig.backend.recordingFile!!
    rig.backend.holdStops = true
    val stopping = async(Dispatchers.Default) { runCatching { rig.camera.stopRecording() } }
    eventually("the stop waits for its finalize") { rig.backend.heldStops.isNotEmpty() }
    rig.detach()
    eventually("unbound") { rig.backend.count("unbind") == 1 && rig.counters.released.get() == 1 }
    assertFalse(recorded.exists())
    assertTrue(stopping.await().isFailure)
    eventually("the idle state is published") { rig.camera.state.value.let { it.phase == CameraPhase.IDLE && it.recordedMs == 0UL } }
    assertEquals(CameraPhase.IDLE to 0UL, rig.camera.state.value.phase to rig.camera.state.value.recordedMs)
    eventually("microphone given back") { !rig.audio.isRecording }
  }

  @Test
  fun inv_audio_87_aRecordingOfAnotherAppIsOtherAppButNeverBlocksAVoiceStart() = runBlocking {
    val microphones = AppMicrophones()
    val rig = rig(moment)
    val seen = CopyOnWriteArrayList<com.noma4i.medialayer.MicrophoneAvailability>()
    val watch = rig.audio.onAvailability { seen.add(it); TestSignal.fire() }
    rig.fixture.port.send(FocusSignal.OtherRecording(true))
    eventually("another app records") { seen.lastOrNull() == com.noma4i.medialayer.MicrophoneAvailability.OTHER_APP }
    val voice = MediaVoiceRecorder(AppVoiceCapture({ rig.audio }, microphones), 60_000u, { rig.audio })
    val started = withTimeout(5_000) { runCatching { voice.start(File.createTempFile("voice", ".m4a")) } }
    assertNull("a voice start next to another app: ${started.exceptionOrNull()}", started.exceptionOrNull())
    assertEquals("the voice took the microphone", setOf("voice"), microphones.live.keys)
    runCatching { voice.stop() }
    watch.close()
  }

  @Test
  fun inv_capture_21_aProfileWithSoundTakesTheRecordingFocusOnOpenAndGivesItBackOnRelease() {
    val rig = rig(moment)
    assertFalse(rig.audio.isRecording)
    ready(rig)
    assertTrue(rig.audio.isRecording)
    rig.detach()
    eventually("given back") { !rig.audio.isRecording }
    val still = rig()
    ready(still)
    assertFalse("a photo profile does not take the microphone", still.audio.isRecording)
  }

  @Test
  fun inv_capture_34_aBindCancelledWhileTheMicrophoneWaitsGivesItsSessionMemoryBack() {
    val rig = rig(moment) { _, counters -> counters.focusAnswer = com.noma4i.medialayer.FocusAnswer.DELAYED }
    rig.attach()
    eventually("the session memory is taken while the microphone waits") { rig.counters.taken.get() == 1 }
    rig.detach()
    eventually("the session memory is given back") { rig.counters.released.get() == rig.counters.taken.get() }
  }

  @Test
  fun inv_capture_22_theFrameOutputStandsOnlyWhileSomebodyListens() {
    val rig = rig()
    ready(rig)
    assertNull(rig.backend.tap)
    val listening = rig.camera.observeFrames(10.0, ImageAnalysis.Analyzer { it.close() })
    eventually("tap installed") { rig.backend.tap != null }
    listening.close()
    eventually("tap removed") { rig.backend.tap == null }
  }

  @Test
  fun inv_capture_24_aClosedCameraReleasesTheSessionAndRefusesCommands() = runBlocking {
    val rig = rig()
    ready(rig)
    rig.camera.close()
    eventually("unbound by close") { rig.backend.count("unbind") == 1 && rig.counters.released.get() == 1 }
    assertThrows(MediaException.Camera::class.java) { runBlocking { rig.camera.takePhoto() } }
    Unit
  }

  @Test
  fun inv_capture_25_aRecordingHandsTheStabilizationOfItsProfileToTheBackend() = runBlocking {
    for ((profile, expected) in listOf(captureProfile(CaptureKind.CIRCLE) to VideoStabilization.CINEMATIC, moment to VideoStabilization.OFF)) {
      val rig = rig(profile)
      ready(rig)
      rig.camera.startRecording()
      assertEquals(expected, rig.backend.recordedProfile?.stabilization)
    }
  }

  @Test
  fun inv_capture_27_aCircleProfileWithALeastTakeOf500MsIsBuiltAndReachesTheBackend() = runBlocking {
    val rig = rig(captureProfile(CaptureKind.CIRCLE).copy(minTakeMs = 500UL))
    ready(rig)
    rig.camera.startRecording()
    assertEquals(500UL, rig.backend.recordedProfile?.minTakeMs)
    assertEquals(VideoStabilization.CINEMATIC, rig.backend.recordedProfile?.stabilization)
  }

  @Test
  fun inv_capture_28_aTooShortRecordingCarriesItsLengthInTheError() = runBlocking {
    val rig = rig(moment)
    ready(rig)
    rig.backend.durationUs = 400_000L
    rig.camera.startRecording()
    val tooShort = assertThrows(MediaException.Camera::class.java) { runBlocking { rig.camera.stopRecording() } }
    assertEquals(CameraRefusal.TOO_SHORT to 400UL, tooShort.reason to tooShort.recordedMs)

    rig.backend.durationUs = null
    eventually("ready again") { rig.camera.state.value.phase == CameraPhase.READY }
    rig.camera.startRecording()
    val failed = assertThrows(MediaException.Camera::class.java) { runBlocking { rig.camera.stopRecording() } }
    assertEquals(CameraRefusal.RECORD_FAILED to null, failed.reason to failed.recordedMs)
  }

  @Test
  fun inv_capture_09_aBadProfileMakesNoCamera() {
    val broken = captureProfile(CaptureKind.MOMENT).copy(videoSize = null)

    assertThrows(MediaException.InvalidSpec::class.java) { MediaCamera(context, broken) }
  }

  @Test
  fun inv_capture_31_theClipOfATakeIsGivenOnce() = runBlocking {
    val rig = rig(moment)
    ready(rig)
    rig.camera.startRecording()
    val recorded = rig.backend.recordingFile!!
    rig.backend.emit(CaptureEvent.RecordFinished(RecordEnd.LIMIT_REACHED))
    eventually("settled") { rig.camera.state.value.phase == CameraPhase.READY }
    val clip = rig.camera.stopRecording()
    assertTrue(clip.file.isFile)
    val again = runCatching { rig.camera.stopRecording() }.exceptionOrNull()
    assertEquals(CameraRefusal.NOT_READY, (again as? MediaException.Camera)?.reason)
  }

  private suspend fun settled(rig: Rig, phase: CameraPhase): com.noma4i.medialayer.CameraState =
    withTimeout(5_000) { rig.camera.state.first { it.phase == phase && it.outcome != null } }

  private suspend fun recordingTake(rig: Rig): ULong {
    rig.camera.startRecording()
    return checkNotNull(withTimeout(5_000) { rig.camera.state.first { it.phase == CameraPhase.RECORDING } }.take)
  }

  @Test
  fun inv_capture_77_a_take_ended_by_the_limit_shows_its_captured_outcome_without_a_stop() = runBlocking {
    val rig = rig(moment)
    ready(rig)
    val take = recordingTake(rig)

    rig.backend.emit(CaptureEvent.RecordFinished(RecordEnd.LIMIT_REACHED))

    val shown = settled(rig, CameraPhase.READY)
    assertEquals(take to TakeOutcome.Captured(take), shown.take to shown.outcome)
  }

  @Test
  fun inv_capture_36_every_thrown_away_take_shows_its_refusal_and_fault() = runBlocking {
    AppPath().use { app ->
      var call: MediaCallAudio? = null
      val rows = listOf<Triple<CameraRefusal, CameraPhase, (Rig) -> Unit>>(
        Triple(CameraRefusal.IN_CALL, CameraPhase.READY, { _ -> call = app.layer.callAudio(MediaCallKind.Unmanaged) }),
        Triple(CameraRefusal.TOO_SHORT, CameraPhase.READY, { rig -> rig.backend.durationUs = 400_000L; rig.backend.emit(CaptureEvent.RecordFinished(RecordEnd.LIMIT_REACHED)) }),
        Triple(CameraRefusal.CONFIGURE_FAILED, CameraPhase.FAILED, { rig -> rig.backend.emit(CaptureEvent.Fault(FaultKind.OTHER)) })
      )
      val seen = rows.map { (reason, phase, cause) ->
        val rig = rig(moment, app = app)
        ready(rig)
        recordingTake(rig)

        cause(rig)

        val shown = settled(rig, phase)
        call?.close()
        call = null
        rig.camera.close()
        Triple(reason, shown.outcome, shown.fault)
      }
      assertEquals(rows.map { Triple(it.first, TakeOutcome.Refused(it.first), it.first) }, seen)
    }
  }

  @Test
  fun inv_capture_37_a_reset_during_a_take_shows_the_lost_take_and_opens_the_camera_again() = runBlocking {
    val rig = rig(moment)
    ready(rig)
    recordingTake(rig)

    rig.backend.emit(CaptureEvent.Fault(FaultKind.RESET))

    assertEquals(TakeOutcome.Lost(CameraRefusal.INTERRUPTED), settled(rig, CameraPhase.READY).outcome)
    assertEquals(2, rig.backend.count("bind BACK"))
  }

  @Test
  fun inv_capture_38_a_take_shows_recording_only_after_the_microphone_sound_flows() = runBlocking {
    val rig = rig(moment)
    rig.backend.soundOnRecord = false
    ready(rig)
    val phases = CopyOnWriteArrayList<CameraPhase>()
    val watch = launch(Dispatchers.Unconfined) { rig.camera.state.collect { phases.add(it.phase) } }
    val starting = async(Dispatchers.Default) { rig.camera.startRecording() }
    eventually("the hardware began the take") { rig.backend.count("record BACK") == 1 }
    val beforeSound = phases.toList()

    rig.backend.audioIssue(CaptureAudioIssue.ACTIVE)

    withTimeout(5_000) { starting.await() }
    withTimeout(5_000) { rig.camera.state.first { it.phase == CameraPhase.RECORDING } }
    watch.cancel()
    assertFalse("recording was shown before any sound: $beforeSound", beforeSound.contains(CameraPhase.RECORDING))
  }

  @Test
  fun inv_capture_39_closing_the_layer_closes_a_previewed_camera_and_releases_it() = runBlocking {
    val app = AppPath()
    val rig = rig(moment, app = app)
    ready(rig)

    app.close()

    assertEquals(CameraPhase.CLOSED, withTimeout(5_000) { rig.camera.state.first { it.phase == CameraPhase.CLOSED } }.phase)
    eventually("released") { rig.backend.count("unbind") == 1 && rig.counters.released.get() == rig.counters.taken.get() }
  }

  @Test
  fun inv_capture_40_a_flash_or_zoom_the_system_refuses_is_a_failure_event_and_the_state_keeps_the_old_value() = runBlocking {
    AppPath().use { app ->
      val rig = rig(moment, app = app)
      ready(rig)
      val failures = async(Dispatchers.Default, start = CoroutineStart.UNDISPATCHED) { Media.failures.take(2).toList() }
      rig.backend.torchFailure = IllegalStateException("torch busy")
      rig.backend.zoomFailure = IllegalArgumentException("zoom out of range")

      rig.camera.setTorch(true)
      eventually("torch tried") { rig.backend.count("torch true") == 1 }
      rig.camera.zoomBy(2.0)

      assertEquals(listOf(
        NativeFailure(FailureSource.CAMERA, "java.lang.IllegalStateException", 0L, "torch busy"),
        NativeFailure(FailureSource.CAMERA, "java.lang.IllegalArgumentException", 0L, "zoom out of range")
      ), withTimeout(5_000) { failures.await() })
      assertEquals(false to 1f, rig.camera.state.value.torch to rig.camera.state.value.zoom)
    }
  }

  @Test
  fun inv_capture_05_start_zoom_reaches_the_bound_camera() {
    val low = rig(moment.copy(startZoom = com.noma4i.medialayer.StartZoom.Minimum)) { backend, _ -> backend.zoomMinimum = 0.5f }
    ready(low)
    eventually("the start zoom is applied") { low.camera.state.value.zoom == 0.5f }
    assertEquals(1, low.backend.count("zoom 0.5"))
    low.camera.zoomBy(2.0)
    eventually("the pinch is applied") { low.camera.state.value.zoom == 1f }
    assertEquals(1, low.backend.count("zoom 1.0"))
    assertEquals(1, low.backend.count("zoom 0.5"))

    val plain = rig(moment) { backend, _ -> backend.zoomMinimum = 0.5f }
    ready(plain)
    assertEquals(1f, plain.camera.state.value.zoom)
    assertEquals(emptyList<String>(), plain.backend.log.filter { it.startsWith("zoom") })
  }

  @Test
  fun inv_capture_97_focus_reaches_the_backend_and_its_result_the_state() {
    val rig = rig(moment) { backend, _ -> backend.facts = backend.facts.copy(canLockFocus = true) }
    try {
      ready(rig)
      rig.camera.focus(PreviewPoint(0.25f, 0.75f), lock = true)
      eventually("focus 1 reached the backend") { rig.backend.count("focus 1 lock=true") == 1 }
      eventually("focus 1 is published") { rig.camera.state.value.focus?.id == 1uL }
      val first = checkNotNull(rig.camera.state.value.focus)
      assertEquals(listOf<Any>(1uL, 0.25f, 0.75f, true, false), listOf(first.id, first.point.x, first.point.y, first.locked, first.done))
      rig.backend.heldFocus[0](true)
      eventually("focus 1 is done") { rig.camera.state.value.focus?.done == true }

      rig.camera.focus(PreviewPoint(0.5f, 0.5f))
      eventually("focus 2 reached the backend") { rig.backend.count("focus 2 lock=false") == 1 }
      eventually("focus 2 is published") { rig.camera.state.value.focus?.id == 2uL }
      val second = checkNotNull(rig.camera.state.value.focus)
      assertEquals(listOf<Any>(2uL, false, false), listOf(second.id, second.locked, second.done))
      rig.backend.heldFocus[0](true)
      rig.camera.zoomBy(2.0) // runs on the camera queue after the stale result
      eventually("the stale result was processed") { rig.camera.state.value.zoom == 2f }
      val still = checkNotNull(rig.camera.state.value.focus)
      assertEquals(listOf<Any>(2uL, false), listOf(still.id, still.done))
      rig.camera.releaseFocus()
      eventually("the focus is released") { rig.camera.state.value.focus == null }
      assertEquals(1, rig.backend.count("release focus"))
    } finally {
      rig.camera.close()
    }
  }

  @Test
  fun inv_capture_97_focus_without_lock_support_is_never_locked() {
    val rig = rig(moment) { backend, _ -> backend.facts = backend.facts.copy(canLockFocus = false) }
    try {
      ready(rig)
      rig.camera.focus(PreviewPoint(0.25f, 0.75f), lock = true)
      eventually("focus 1 reached the backend") { rig.backend.count("focus 1 lock=false") == 1 }
      eventually("focus 1 is published") { rig.camera.state.value.focus?.id == 1uL }
      assertEquals(false, rig.camera.state.value.focus?.locked)
    } finally {
      rig.camera.close()
    }
  }

  @Test
  fun inv_capture_05_absolute_zoom_and_pinch() {
    val rig = rig(moment)
    try {
      ready(rig)
      rig.camera.setZoom(2.0)
      eventually("absolute 2") { rig.camera.state.value.zoom == 2f }
      rig.camera.setZoom(3.0, 200u)
      eventually("ramp to 3") { rig.camera.state.value.zoom == 3f }
      rig.camera.zoomBy(2.0)
      eventually("the pinch is immediate") { rig.camera.state.value.zoom == 6f }
      for (invalid in listOf(0.0, -1.0, Double.NaN, Double.POSITIVE_INFINITY)) rig.camera.setZoom(invalid)
      rig.camera.zoomBy(0.5)
      eventually("the barrier pinch") { rig.camera.state.value.zoom == 3f }
      assertEquals(listOf("zoom 2.0", "ramp 3.0 200", "zoom 6.0", "zoom 3.0"), rig.backend.log.filter { it.startsWith("zoom") || it.startsWith("ramp") })
    } finally {
      rig.camera.close()
    }
  }

  @Test
  fun inv_capture_05_the_ramp_runs_in_log_space_and_ends_on_the_target() {
    assertEquals(2f, ZoomRamp.ratioAt(1f, 4f, 0.5f))
    assertEquals(2f, ZoomRamp.ratioAt(4f, 1f, 0.5f))
    assertEquals(4f, ZoomRamp.ratioAt(1f, 4f, 1f))
    assertEquals(1f, ZoomRamp.ratioAt(4f, 1f, 1f))
  }

  @Test
  fun inv_capture_05_a_ramp_writes_one_intermediate_ratio_and_the_end_writes_the_target_once() {
    val up = ZoomFrames(1f, 4f)
    assertEquals(listOf(null, 2f, null), listOf(0f, 0.5f, 1f).map(up::update))
    assertEquals(null, up.update(0.5f))
    assertEquals(4f, up.end(cancelled = false))
    assertEquals(null, up.end(cancelled = false))
    assertEquals(null, up.update(0.25f))
    val down = ZoomFrames(4f, 1f)
    assertEquals(listOf(null, 2f, null), listOf(0f, 0.5f, 1f).map(down::update))
    assertEquals(1f, down.end(cancelled = false))
    assertEquals(null, ZoomFrames(1f, 4f).end(cancelled = true))
  }

  @Test
  fun inv_capture_05_a_held_failed_ramp_after_a_lens_change_leaves_the_new_zoom_and_no_stale_failure() = runBlocking {
    AppPath().use { app ->
      val rig = rig(moment.copy(startZoom = com.noma4i.medialayer.StartZoom.Minimum), app = app) { backend, _ -> backend.zoomMinimum = 0.5f }
      try {
        ready(rig)
        eventually("the start zoom") { rig.camera.state.value.zoom == 0.5f }
        val failures = async(Dispatchers.Default, start = CoroutineStart.UNDISPATCHED) { Media.failures.take(1).toList() }
        val held = rig.backend.heldControls
        rig.backend.holdControls = true
        rig.camera.setZoom(2.0, 200u)
        eventually("ramp held") { held.size == 1 }

        // The new lens needs no zoom command. Only the bind invalidates the old completion.
        rig.backend.zoomMinimum = 1f
        rig.camera.setLens(CameraLens.FRONT)
        eventually("front ready at unity") { rig.camera.state.value.lens == CameraLens.FRONT && rig.camera.state.value.phase == CameraPhase.READY && rig.camera.state.value.zoom == 1f }
        assertEquals(1, held.size)
        held[0].second(IllegalStateException("ramp stale"))

        rig.backend.holdControls = false
        rig.backend.zoomFailure = IllegalArgumentException("zoom out of range")
        rig.camera.setZoom(3.0)

        assertEquals(listOf(NativeFailure(FailureSource.CAMERA, "java.lang.IllegalArgumentException", 0L, "zoom out of range")), withTimeout(5_000) { failures.await() })
        assertEquals(1f, rig.camera.state.value.zoom)
      } finally {
        rig.camera.close()
      }
    }
  }

  @Test
  fun inv_capture_05_a_newer_zoom_request_retires_a_ramp_and_its_stale_failure() = runBlocking {
    AppPath().use { app ->
      val rig = rig(moment, app = app)
      try {
        ready(rig)
        val failures = async(Dispatchers.Default, start = CoroutineStart.UNDISPATCHED) { Media.failures.take(1).toList() }
        val held = rig.backend.heldControls
        rig.backend.holdControls = true

        rig.camera.setZoom(2.0, 200u)
        rig.camera.setZoom(3.0)
        eventually("ramp and absolute held") { held.size == 2 }
        held[0].second(IllegalStateException("ramp stale"))
        held[1].second(null)
        eventually("the newer value stays") { rig.camera.state.value.zoom == 3f }

        rig.camera.setZoom(4.0, 200u)
        eventually("second ramp held") { held.size == 3 }
        held[2].second(IllegalArgumentException("zoom out of range"))

        assertEquals(listOf(NativeFailure(FailureSource.CAMERA, "java.lang.IllegalArgumentException", 0L, "zoom out of range")), withTimeout(5_000) { failures.await() })
        assertEquals(3f, rig.camera.state.value.zoom)
      } finally {
        rig.camera.close()
      }
    }
  }

  @Test
  fun inv_capture_91_a_take_with_a_square_and_an_output_size_is_framed_before_its_clip_is_read() = runBlocking {
    val profile = captureProfile(CaptureKind.MOMENT).copy(outputCrop = com.noma4i.medialayer.OutputCrop.SQUARE, outputSize = PixelSize(480u, 480u))
    val rig = rig(profile)
    ready(rig)
    rig.camera.startRecording()
    val clip = rig.camera.stopRecording()
    assertEquals(listOf(true to PixelSize(480u, 480u)), rig.counters.framings.toList())
    assertEquals(480u to 480u, clip.frame?.width to clip.frame?.height)
  }

  @Test
  fun inv_capture_91_a_failed_framing_delivers_no_clip_and_the_default_profile_keeps_the_file() = runBlocking {
    val failing = rig(captureProfile(CaptureKind.MOMENT).copy(outputCrop = com.noma4i.medialayer.OutputCrop.SQUARE, outputSize = PixelSize(480u, 480u))) { _, counters -> counters.frameFailure = java.io.IOException("frame") }
    ready(failing)
    failing.camera.startRecording()
    assertThrows(MediaException.Camera::class.java) { runBlocking { failing.camera.stopRecording() } }
    assertEquals(CameraRefusal.RECORD_FAILED, failing.camera.state.value.fault)
    assertEquals(emptyList<String>(), failing.files())

    val plain = rig(captureProfile(CaptureKind.MOMENT))
    ready(plain)
    plain.camera.startRecording()
    val clip = plain.camera.stopRecording()
    assertEquals("only the preset frames a profile without a square and an output size", listOf<Pair<Boolean, PixelSize?>>(false to null), plain.counters.framings.toList())
    assertEquals(720u to 1280u, clip.frame?.width to clip.frame?.height)
  }

  @Test
  fun inv_capture_100_photo_is_the_preset_size_on_ios() = runBlocking {
    val profile = captureProfile(CaptureKind.PHOTO).copy(photoSize = PixelSize(1080u, 1920u))
    val wrong = rig(profile) { _, counters -> counters.presetSize = PixelSize(1080u, 1920u) }
    ready(wrong)
    val photo = wrong.camera.takePhoto()
    assertEquals(1080 to 1920, photo.width to photo.height)
    assertEquals(listOf(PixelSize(1080u, 1920u)), wrong.counters.presetCalls.toList())
    assertEquals("the preset pass replaces the upright pass", emptyList<Double>(), wrong.counters.qualities.toList())
    assertEquals(listOf(photo.file.name), wrong.files())

    val exact = rig(profile)
    ready(exact)
    val kept = exact.camera.takePhoto()
    assertEquals(listOf(PixelSize(1080u, 1920u)), exact.counters.presetCalls.toList())
    assertEquals("a raw photo with the preset size keeps today's upright pass", listOf(0.9), exact.counters.qualities.toList())
    assertEquals(3 to 5, kept.width to kept.height)
  }

  @Test
  fun inv_capture_100_take_gets_the_video_preset() = runBlocking {
    val profile = captureProfile(CaptureKind.MOMENT).copy(videoSize = PixelSize(1280u, 720u))
    val rig = rig(profile)
    ready(rig)
    rig.camera.startRecording()
    rig.camera.stopRecording()
    assertEquals(listOf<PixelSize?>(PixelSize(1280u, 720u)), rig.counters.takePresets.toList())
  }

  @Test
  fun inv_capture_93_a_superseded_zoom_or_torch_request_is_not_a_failure() = runBlocking {
    AppPath().use { app ->
      val rig = rig(moment, app = app)
      ready(rig)
      val failures = async(Dispatchers.Default, start = CoroutineStart.UNDISPATCHED) { Media.failures.take(1).toList() }
      val held = rig.backend.heldControls
      val superseded = androidx.camera.core.CameraControl.OperationCanceledException("Cancelled due to another zoom value being set.")
      rig.backend.holdControls = true

      rig.camera.zoomBy(2.0)
      rig.camera.zoomBy(1.5)
      eventually("two zoom requests held") { held.size == 2 }
      assertEquals(listOf<Any>(2f, 3f), held.map { it.first })
      held[0].second(superseded)
      held[1].second(null)
      rig.camera.setTorch(true)
      eventually("torch on held") { held.size == 3 }
      rig.camera.setTorch(false)
      eventually("torch off held") { held.size == 4 }
      held[2].second(superseded)
      held[3].second(null)
      eventually("the state shows the newer values") { rig.camera.state.value.zoom == 3f && !rig.camera.state.value.torch }

      rig.backend.holdControls = false
      rig.backend.zoomFailure = IllegalArgumentException("zoom out of range")
      rig.camera.zoomBy(2.0)

      assertEquals(listOf(NativeFailure(FailureSource.CAMERA, "java.lang.IllegalArgumentException", 0L, "zoom out of range")), withTimeout(5_000) { failures.await() })
      assertEquals(false to 3f, rig.camera.state.value.torch to rig.camera.state.value.zoom)
    }
  }

  @Test
  fun inv_capture_42_a_lens_switch_with_the_flash_on_reaches_ready_and_lights_the_torch_on_the_new_lens() = runBlocking {
    val rig = rig(moment)
    ready(rig)
    rig.camera.setTorch(true)
    eventually("flash on") { rig.camera.state.value.torch }

    rig.camera.setLens(CameraLens.FRONT)

    eventually("front ready") { rig.camera.state.value.lens == CameraLens.FRONT && rig.camera.state.value.phase == CameraPhase.READY }
    assertEquals(true to 2, rig.camera.state.value.torch to rig.backend.count("torch true"))
  }

  // CAPTURE-96: the photo flash mode reaches the take, and the torch is a separate command.
  @Test
  fun inv_capture_96_photo_flash_mode_reaches_the_take_and_torch_is_separate() = runBlocking {
    val rig = rig(photoMovie)
    try {
      rig.backend.hasFlash = true
      ready(rig)
      rig.camera.setPhotoFlash(PhotoFlash.AUTO)
      eventually("photo flash auto") { rig.camera.state.value.photoFlash == PhotoFlash.AUTO }
      rig.camera.takePhoto()
      assertEquals(1, rig.backend.count("photo flash=auto"))
      assertEquals(0, rig.backend.count("torch true"))

      rig.camera.setTorch(true)
      eventually("torch on") { rig.camera.state.value.torch }
      assertEquals(1, rig.backend.count("torch true"))

      rig.camera.setPhotoFlash(PhotoFlash.ON)
      eventually("photo flash on") { rig.camera.state.value.photoFlash == PhotoFlash.ON }
      rig.backend.hasFlash = false
      rig.camera.setLens(CameraLens.FRONT)
      eventually("front ready") { rig.camera.state.value.lens == CameraLens.FRONT && rig.camera.state.value.phase == CameraPhase.READY }
      assertEquals(PhotoFlash.OFF, rig.camera.state.value.photoFlash)
      rig.camera.takePhoto()
      assertEquals(1, rig.backend.count("photo flash=off"))
    } finally {
      removeRig(rig)
    }
    Unit
  }

  // CAPTURE-98: the front screen flash holds the photo until the app reports the white screen.
  @Test
  fun inv_capture_98_screen_flash_waits_for_ready_then_shoots() = runBlocking {
    val rig = rig(photoMovie.copy(screenFlashEnabled = true), CameraLens.FRONT) { backend, _ -> backend.hasFlash = false }
    try {
      ready(rig)
      rig.camera.setPhotoFlash(PhotoFlash.ON)
      eventually("photo flash on") { rig.camera.state.value.photoFlash == PhotoFlash.ON }

      val shot = async(Dispatchers.Default) { rig.camera.takePhoto() }
      eventually("screen flash 1") { rig.camera.state.value.screenFlash == 1UL }
      assertEquals(0, rig.backend.count("photo flash=on"))
      rig.camera.screenFlashReady(2UL)
      Thread.sleep(100)
      assertEquals(0, rig.backend.count("photo flash=on"))
      rig.camera.screenFlashReady(1UL)
      shot.await()
      assertEquals(1, rig.backend.count("photo flash=on"))
      eventually("screen flash cleared") { rig.camera.state.value.screenFlash == null }
    } finally {
      removeRig(rig)
    }
    Unit
  }

  @Test
  fun inv_capture_98_screen_flash_deadline_shoots_without_ready() = runBlocking {
    val rig = rig(photoMovie.copy(screenFlashEnabled = true, screenFlashTimeoutMs = 100u), CameraLens.FRONT) { backend, _ -> backend.hasFlash = false }
    try {
      ready(rig)
      rig.camera.setPhotoFlash(PhotoFlash.ON)
      eventually("photo flash on") { rig.camera.state.value.photoFlash == PhotoFlash.ON }

      rig.camera.takePhoto()
      assertEquals(1, rig.backend.count("photo flash=on"))
      eventually("screen flash cleared") { rig.camera.state.value.screenFlash == null }
    } finally {
      removeRig(rig)
    }
    Unit
  }

  @Test
  fun inv_capture_95_native_facts_reach_state_and_clear_on_lens_switch() = runBlocking {
    val rig = rig(moment)
    rig.backend.zoomMinimum = 0.5f
    rig.backend.facts = rig.backend.facts.copy(hasUltraWide = true, hasTorch = true, stabilization = VideoStabilization.CINEMATIC)
    ready(rig)

    val facts = checkNotNull(rig.camera.state.value.facts)
    assertEquals(listOf(0.5f, 1f, 2f, 5f), facts.zoomStops)
    assertEquals(Triple(true, true, VideoStabilization.CINEMATIC), Triple(facts.hasTorch, facts.hasUltraWide, facts.stabilization))

    rig.backend.opensOnBind = false
    rig.camera.setLens(CameraLens.FRONT)
    eventually("front bound") { rig.backend.count("bind FRONT") == 1 }
    eventually("the facts are cleared") { rig.camera.state.value.facts == null }
    assertNull(rig.camera.state.value.facts)

    rig.backend.emit(CaptureEvent.Opened(0.5f, 20f, rig.backend.facts))
    rig.backend.emit(CaptureEvent.Streaming(true))
    eventually("front ready") { rig.camera.state.value.lens == CameraLens.FRONT && rig.camera.state.value.phase == CameraPhase.READY }
    assertEquals(listOf(1f, 2f), rig.camera.state.value.facts?.zoomStops)
  }

  @Test
  fun inv_capture_41_a_frame_observer_that_arrives_during_a_take_gets_frames_after_it_without_a_rebind_of_the_recording() = runBlocking {
    val rig = rig(moment)
    ready(rig)
    recordingTake(rig)
    val binds = rig.backend.log.count { it.startsWith("bind") }

    val listening = rig.camera.observeFrames(10.0, ImageAnalysis.Analyzer { it.close() })

    assertNull("the frame output was added to the running recording", rig.backend.tap)
    assertEquals("the running recording was bound again", binds, rig.backend.log.count { it.startsWith("bind") })
    rig.camera.stopRecording()
    eventually("the frame output stands after the take") { rig.backend.tap != null }
    listening.close()
  }

  @Test
  fun inv_audio_66_closing_the_layer_during_a_take_gives_the_focus_back_only_after_the_take_stopped() {
    val app = AppPath()
    val rig = rig(moment, app = app)
    ready(rig)
    val started = CoroutineScope(Dispatchers.Default).async { recordingTake(rig) }
    started.invokeOnCompletion { TestSignal.fire() }
    eventually("the take started") { shadowOf(Looper.getMainLooper()).idle(); started.isCompleted }
    runBlocking { started.await() }
    rig.backend.holdStops = true
    val abandonsBefore = app.focus.calls.count { it == "abandon" }

    val closed = CoroutineScope(Dispatchers.Default).async(start = CoroutineStart.UNDISPATCHED) { app.layer.awaitClosed() }
    closed.invokeOnCompletion { TestSignal.fire() }
    app.close()
    eventually("the take is stopping") { rig.backend.heldStops.isNotEmpty() }

    assertEquals("the focus was given back before the take stopped", abandonsBefore, app.focus.calls.count { it == "abandon" })
    assertFalse("the layer closed before the take stopped", closed.isCompleted)
    app.focus.calls.add("take stopped")
    rig.backend.finalizeHeldStops()

    eventually("the focus was given back") { app.focus.calls.count { it == "abandon" } > abandonsBefore }
    eventually("the layer closed") { shadowOf(Looper.getMainLooper()).idle(); closed.isCompleted }
    runBlocking { closed.await() }
    assertEquals(listOf("take stopped", "abandon"), app.focus.calls.toList().takeLast(2))
  }

  private fun cameraThreads(): Set<Thread> = Thread.getAllStackTraces().keys.filter { it.name == "medialayer-camera" && it.isAlive }.toSet()

  @Test
  fun inv_capture_72_a_cancelled_take_photo_leaves_no_file_nobody_receives() = runBlocking {
    val rig = rig()
    ready(rig)
    val gate = java.util.concurrent.CountDownLatch(1)
    rig.backend.photoGate = gate
    val asked = CoroutineScope(Dispatchers.Default).launch { rig.camera.takePhoto() }
    eventually("the photo is shooting") { rig.camera.state.value.shooting }

    asked.cancelAndJoin()
    gate.countDown()

    eventually("the shot ended") { !rig.camera.state.value.shooting }
    rig.camera.awaitQueue()
    assertEquals(emptyList<String>(), rig.files())
  }

  @Test
  fun inv_capture_73_closing_the_layer_stops_the_camera_thread() {
    val before = cameraThreads()
    val app = AppPath()
    val rig = rig(moment, app = app)
    ready(rig)
    val mine = cameraThreads() - before
    assertTrue(mine.isNotEmpty())

    app.close()

    // The end of a thread fires no TestSignal, so wait on the thread itself.
    mine.forEach { it.join(5_000) }
    assertTrue("the camera thread ended", mine.none { it.isAlive })
  }

  @Test
  fun inv_capture_74_a_frame_analyzer_may_fetch_a_clip_without_waiting_on_the_camera_queue() = runBlocking {
    val rig = rig(moment)
    ready(rig)
    val take = recordingTake(rig)
    rig.backend.emit(CaptureEvent.RecordFinished(RecordEnd.LIMIT_REACHED))
    settled(rig, CameraPhase.READY)
    val fetched = java.util.concurrent.atomic.AtomicReference<CapturedClip?>()
    val ran = java.util.concurrent.CountDownLatch(1)
    val listening = rig.camera.observeFrames(1000.0, ImageAnalysis.Analyzer { image ->
      fetched.set(rig.camera.clip(take))
      image.close()
      ran.countDown()
    })
    eventually("the frame output stands") { rig.backend.tap != null }
    val image = java.lang.reflect.Proxy.newProxyInstance(javaClass.classLoader, arrayOf(androidx.camera.core.ImageProxy::class.java)) { _, _, _ -> null } as androidx.camera.core.ImageProxy

    rig.backend.tap!!.analyze(image)

    assertTrue("the analyzer waited for the queue it runs on", ran.await(5, java.util.concurrent.TimeUnit.SECONDS))
    assertNotNull(fetched.get())
    listening.close()
  }

  @Test
  fun a_clip_carries_the_end_of_its_take() = runBlocking {
    val rig = rig(moment)
    ready(rig)
    val lost = recordingTake(rig)
    rig.backend.emit(CaptureEvent.RecordFinished(RecordEnd.MICROPHONE_LOST))
    settled(rig, CameraPhase.READY)
    assertEquals(RecordEnd.MICROPHONE_LOST, rig.camera.clip(lost)?.end)
    val limit = recordingTake(rig)
    rig.backend.emit(CaptureEvent.RecordFinished(RecordEnd.LIMIT_REACHED))
    settled(rig, CameraPhase.READY)
    assertEquals(RecordEnd.LIMIT_REACHED, rig.camera.clip(limit)?.end)
    recordingTake(rig)
    assertEquals(RecordEnd.COMPLETED, rig.camera.stopRecording().end)
  }

  @Test
  fun inv_capture_70_a_clip_stays_for_its_take_after_the_next_take_starts_and_goes_with_the_camera() = runBlocking {
    val rig = rig(moment)
    ready(rig)
    val first = recordingTake(rig)
    rig.backend.emit(CaptureEvent.RecordFinished(RecordEnd.LIMIT_REACHED))
    settled(rig, CameraPhase.READY)
    rig.camera.setLens(CameraLens.FRONT)
    eventually("the other side") { rig.camera.state.value.phase == CameraPhase.READY && rig.camera.state.value.lens == CameraLens.FRONT }
    val second = recordingTake(rig)
    assertNotEquals(first, second)

    val clip = checkNotNull(rig.camera.clip(first))

    assertEquals(CameraLens.BACK, clip.lens)
    assertTrue(clip.file.isFile)
    assertNull(rig.camera.clip(first))
    rig.backend.emit(CaptureEvent.RecordFinished(RecordEnd.LIMIT_REACHED))
    settled(rig, CameraPhase.READY)
    rig.camera.close()
    // The close runs on the camera queue: a call behind it ends only after the clips went (or the queue is shut, which is after them).
    assertThrows(MediaException.Camera::class.java) { runBlocking { rig.camera.stopRecording() } }
    assertTrue(rig.files().isEmpty() || rig.files() == listOf(clip.file.name))
    assertNull(rig.camera.clip(second))
  }

  @Test
  fun inv_capture_71_a_stop_waiting_when_the_layer_closes_gets_interrupted() = runBlocking {
    val app = AppPath()
    val rig = rig(moment, app = app)
    ready(rig)
    recordingTake(rig)
    rig.backend.finishHeld = true
    val stopping = CoroutineScope(Dispatchers.Default).async { runCatching { rig.camera.stopRecording() } }
    eventually("the stop waits for the writer") { rig.backend.count("endRecording") == 1 }

    app.close()

    val failure = withTimeout(5_000) { stopping.await() }.exceptionOrNull()
    assertEquals(CameraRefusal.INTERRUPTED, (failure as? MediaException.Camera)?.reason)
  }

  @Test
  fun inv_capture_02_widest_keeps_unknown_quality_fields() {
    val sizes = listOf(PixelSize(1280u, 720u), PixelSize(1920u, 1080u))
    val jpeg = listOf(PixelSize(1920u, 1080u), PixelSize(4000u, 3000u))
    val rates = listOf(FpsRange(15u, 30u))
    val candidates = formatCandidates(sizes, jpeg, rates)
    assertEquals(sizes.size, candidates.size)
    assertTrue(candidates.all { it.visibleShortSpan == null })
    val base = captureProfile(CaptureKind.MOMENT)
    val widest = base.copy(captureAspect = CaptureAspect.WIDEST, fps = 30u)
    val normal = base.copy(captureAspect = null, fps = 30u)
    assertEquals(pickFormat(candidates, normal), pickFormat(candidates, widest))
  }

  private val recorderDefaults = listOf(
    RecorderOffer(androidx.camera.video.Quality.SD, PixelSize(640u, 480u)),
    RecorderOffer(androidx.camera.video.Quality.HD, PixelSize(1280u, 720u)),
    RecorderOffer(androidx.camera.video.Quality.FHD, PixelSize(1920u, 1080u)),
  )

  private fun recorderPick(streams: List<PixelSize>, aspect: CaptureAspect?, frame: PixelSize = PixelSize(960u, 1280u)): RecorderOffer {
    val profile = captureProfile(CaptureKind.CIRCLE).copy(captureAspect = aspect, videoSize = frame, fps = 30u)
    return pickRecorder(recorderDefaults, streams, emptyList(), listOf(FpsRange(15u, 30u)), profile)!!.first
  }

  @Test
  fun inv_capture_100_recorder_aspect() {
    val hd = androidx.camera.video.Quality.HD
    val fhd = androidx.camera.video.Quality.FHD
    val streams = listOf(PixelSize(640u, 480u), PixelSize(960u, 720u), PixelSize(1280u, 960u), PixelSize(1440u, 1080u), PixelSize(1440u, 1088u))
    for (frame in listOf(PixelSize(960u, 1280u), PixelSize(768u, 1024u))) {
      val picked = recorderPick(streams, CaptureAspect.FOUR_THREE, frame)
      assertEquals(fhd, picked.quality)
      assertEquals(PixelSize(1440u, 1088u), picked.size)
      assertEquals(CaptureAspect.FOUR_THREE, picked.aspect)
    }
    val noFhd = streams.filter { it.height < 1000u }
    val smaller = recorderPick(noFhd, CaptureAspect.FOUR_THREE, PixelSize(768u, 1024u))
    assertEquals(hd, smaller.quality)
    assertEquals(PixelSize(960u, 720u), smaller.size)

    val wide = listOf(PixelSize(1280u, 720u), PixelSize(1920u, 1080u))
    val absent = recorderPick(wide, CaptureAspect.FOUR_THREE)
    assertNull(absent.aspect)
    assertEquals(recorderDefaults.map { it.size }, recorderOffers(recorderDefaults, wide, CaptureAspect.FOUR_THREE, PixelSize(960u, 1280u)).map { it.size })

    assertEquals(recorderDefaults.map { it.size }, recorderOffers(recorderDefaults, streams, null, PixelSize(960u, 1280u)).map { it.size })
    assertNull(recorderPick(streams, null).aspect)
  }
}
