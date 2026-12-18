package com.noma4i.medialayer.ui

import android.Manifest
import android.animation.Animator
import android.animation.AnimatorListenerAdapter
import android.animation.ValueAnimator
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.ImageFormat
import android.graphics.Matrix
import android.hardware.camera2.CameraCharacteristics
import android.view.animation.LinearInterpolator
import androidx.camera.camera2.interop.Camera2CameraInfo
import androidx.camera.camera2.interop.ExperimentalCamera2Interop
import androidx.camera.core.AspectRatio
import androidx.camera.core.Camera
import androidx.camera.core.CameraInfo
import androidx.camera.core.CameraSelector
import androidx.camera.core.CameraState
import androidx.camera.core.DynamicRange
import androidx.camera.core.FocusMeteringAction
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageCapture
import androidx.camera.core.ImageCaptureException
import androidx.camera.core.MirrorMode
import androidx.camera.core.Preview
import androidx.camera.core.UseCase
import androidx.camera.core.resolutionselector.AspectRatioStrategy
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.video.FallbackStrategy
import androidx.camera.video.AudioStats
import androidx.camera.video.FileOutputOptions
import androidx.camera.video.Quality
import androidx.camera.video.QualitySelector
import androidx.camera.video.Recorder
import androidx.camera.video.Recording
import androidx.camera.video.VideoCapture
import androidx.camera.video.VideoRecordEvent
import androidx.camera.view.PreviewView
import androidx.core.content.ContextCompat
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.Observer
import com.noma4i.medialayer.CameraFacts
import com.noma4i.medialayer.CameraLens
import com.noma4i.medialayer.CameraRefusal
import com.noma4i.medialayer.CaptureAspect
import com.noma4i.medialayer.CaptureEvent
import com.noma4i.medialayer.CaptureMode
import com.noma4i.medialayer.CaptureProfile
import com.noma4i.medialayer.PhotoFlash
import com.noma4i.medialayer.FaultKind
import com.noma4i.medialayer.FormatChoice
import com.noma4i.medialayer.FpsRange
import com.noma4i.medialayer.PixelSize
import com.noma4i.medialayer.PreviewPoint
import com.noma4i.medialayer.RecordEnd
import com.noma4i.medialayer.VideoStabilization
import com.noma4i.medialayer.captureFrontPreviewMirror
import com.noma4i.medialayer.formatCandidates
import com.noma4i.medialayer.pickFormat
import com.noma4i.medialayer.stabilizationMode
import java.io.File
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlin.math.pow
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext

/** A front lens preview is mirrored exactly when the core rule `captureFrontPreviewMirror` says so (explicit mirrorFrontPreview, else the file flag of the mode). */
internal fun previewMirrored(lens: CameraLens, mirror: Boolean): Boolean =
  lens == CameraLens.FRONT && mirror

internal fun CaptureProfile.mirrorsFrontPreview(): Boolean = captureFrontPreviewMirror(this)

/** The movie file mirror mode follows only mirrorFrontVideo, never the preview override. */
internal fun CaptureProfile.videoMirrorMode(): Int = if (mirrorFrontVideo) MirrorMode.MIRROR_MODE_ON_FRONT_ONLY else MirrorMode.MIRROR_MODE_OFF

/** The preview mirror mode of the flag that `mirrorsFrontPreview` computed once for the bind. */
internal fun previewMirrorMode(flag: Boolean): Int = if (flag) MirrorMode.MIRROR_MODE_ON_FRONT_ONLY else MirrorMode.MIRROR_MODE_OFF

/**
 * What one bind puts on the camera and when the sound is needed. The dual mode binds the photo and the video use cases together with one preview.
 * `audioAtBind` is the permission checked before the bind (single modes, as before); `audioAtStart` is the sound of the pending recording only.
 */
internal class BindPlan(val photo: Boolean, val video: Boolean, val audioAtBind: Boolean, val audioAtStart: Boolean)

internal fun CaptureProfile.bindPlan(): BindPlan = BindPlan(
  photo = mode == CaptureMode.PHOTO || mode == CaptureMode.PHOTO_VIDEO,
  video = mode == CaptureMode.VIDEO || mode == CaptureMode.PHOTO_VIDEO,
  audioAtBind = audio && mode != CaptureMode.PHOTO_VIDEO,
  audioAtStart = audio && (mode == CaptureMode.VIDEO || mode == CaptureMode.PHOTO_VIDEO),
)

/** The step of the plan the camera stopped at: each one is its own text in the failure, so a device report tells which one it was. */
internal enum class PlanRefusal(val step: String) {
  NO_STREAM_MAP("the camera has no SCALER_STREAM_CONFIGURATION_MAP"),
  NO_FORMAT("no format of the profile fits the sizes of the camera")
}

/** One Recorder quality with the video size it records at. */
internal class RecorderOffer(val quality: Quality, val size: PixelSize, val aspect: CaptureAspect? = null)

private const val ASPECT_TOLERANCE = 0.02

/** The long to short ratio an explicit aspect asks for; `null` for automatic, widest and no aspect. */
internal fun CaptureAspect?.explicitRatio(): Double? = when (this) {
  CaptureAspect.FOUR_THREE -> 4.0 / 3
  CaptureAspect.SIXTEEN_NINE -> 16.0 / 9
  else -> null
}

private fun PixelSize.ratio(): Double = maxOf(width, height).toDouble() / minOf(width, height).toDouble()

private fun PixelSize.area(): Long = width.toLong() * height.toLong()

private fun PixelSize.holds(target: Double): Boolean = width > 0u && height > 0u && kotlin.math.abs(ratio() - target) / target < ASPECT_TOLERANCE

private fun PixelSize.covers(frame: PixelSize): Boolean =
  minOf(width, height) >= minOf(frame.width, frame.height) && maxOf(width, height) >= maxOf(frame.width, frame.height)

/** The quality class of a stream by its short side, the CameraX table of the Recorder; `null` between the classes. */
private fun qualityOfHeight(height: UInt): Quality? = when (height.toInt()) {
  in 241..719 -> Quality.SD
  in 720..1079 -> Quality.HD
  in 1080..1439 -> Quality.FHD
  in 2160..4319 -> Quality.UHD
  else -> null
}

/**
 * The sizes the Recorder records at for an explicit aspect. Each supported quality takes, among the private streams of its class that hold the requested ratio,
 * the one nearest in area to its default size, as CameraX does, and carries that ratio. Where matches exist only they are offered, those that cover [frame] first
 * when any does. No explicit aspect, or no match at all, keeps the defaults without an aspect: the Recorder is never told a ratio the camera lacks.
 */
internal fun recorderOffers(defaults: List<RecorderOffer>, streams: List<PixelSize>, aspect: CaptureAspect?, frame: PixelSize?): List<RecorderOffer> {
  val target = aspect.explicitRatio() ?: return defaults
  val matched = defaults.mapNotNull { offer ->
    streams.filter { it.holds(target) && qualityOfHeight(minOf(it.width, it.height)) == offer.quality }
      .minByOrNull { kotlin.math.abs(it.area() - offer.size.area()) }?.let { RecorderOffer(offer.quality, it, aspect) }
  }
  if (matched.isEmpty()) return defaults
  return frame?.let { wanted -> matched.filter { it.size.covers(wanted) }.ifEmpty { null } } ?: matched
}

/** The explicit aspect of a video-only take, the only case that reads the private streams; automatic, widest, photo and the dual binding keep the defaults. */
internal fun CaptureProfile.explicitVideoAspect(): CaptureAspect? = captureAspect?.takeIf { it.explicitRatio() != null && !bindPlan().photo }

/** The one format of the profile among the Recorder offers, with the offer it came from. */
internal fun pickRecorder(defaults: List<RecorderOffer>, streams: List<PixelSize>, jpeg: List<PixelSize>, rates: List<FpsRange>, profile: CaptureProfile): Pair<RecorderOffer, FormatChoice>? {
  val offers = recorderOffers(defaults, streams, profile.explicitVideoAspect(), profile.videoSize)
  val choice = pickFormat(formatCandidates(offers.map { it.size }, jpeg, rates), profile) ?: return null
  return offers[choice.index.toInt()] to choice
}

/** What the camera offered when the plan was refused. */
internal class PlanFacts(val cameraId: String, val supported: List<String>)

internal class PlanRefused(val reason: PlanRefusal, facts: PlanFacts) :
  IllegalStateException("${reason.step}: camera ${facts.cameraId}, supported ${facts.supported}")

/** The zoom ramp of CameraX: equal ratio steps in equal time, so the zoom looks linear; the end is exactly the target. */
internal object ZoomRamp {
  fun ratioAt(from: Float, to: Float, fraction: Float): Float = when {
    fraction >= 1f -> to
    fraction <= 0f -> from
    else -> from * (to / from).pow(fraction)
  }
}

/** The writes of one ramp: a display frame writes a distinct ratio strictly between the ends; the end alone writes the exact target, once, and never after a cancel. */
internal class ZoomFrames(private val from: Float, private val to: Float) {
  private var last = from
  private var ended = false

  fun update(fraction: Float): Float? {
    if (ended) return null
    val ratio = ZoomRamp.ratioAt(from, to, fraction)
    if (ratio == from || ratio == to || ratio == last) return null
    last = ratio
    return ratio
  }

  fun end(cancelled: Boolean): Float? {
    val first = !ended
    ended = true
    return if (first && !cancelled) to else null
  }
}

/**
 * The hardware camera: CameraX use cases bound to the lifecycle of the preview. The binding runs on Main (CameraX requires it) and never waits for a future.
 * The format of the profile is picked by the one rule of the core, from the sizes this camera offers. A video take is the CameraX system Recorder: it turns,
 * mirrors, encodes and writes the file; this class sets only the mirror mode, the quality, the sound and the limit of the take.
 */
@androidx.annotation.OptIn(markerClass = [ExperimentalCamera2Interop::class])
internal class CameraXBackend(private val context: Context) : CaptureBackend {
  private class Plan(val quality: Quality, val photoSize: PixelSize?, val frameRate: FpsRange, val aspect: CaptureAspect? = null)

  private val main = ContextCompat.getMainExecutor(context)
  private val calculations = java.util.concurrent.Executors.newSingleThreadExecutor()
  private val session = java.util.concurrent.atomic.AtomicLong()
  @Volatile private var sink: (CaptureEvent) -> Unit = {}
  @Volatile private var audioIssue: (CaptureAudioIssue) -> Unit = {}
  private var view: PreviewView? = null
  private var owner: LifecycleOwner? = null
  private var cameras: ProcessCameraProvider? = null
  private var camera: Camera? = null
  /** The lens of the last successful bind; touched on Main only. */
  private var boundLens: CameraLens = CameraLens.BACK
  /** The running zoom ramp; touched on Main only. */
  private var ramp: ValueAnimator? = null
  private var preview: Preview? = null
  private var photo: ImageCapture? = null
  private var movie: VideoCapture<Recorder>? = null
  private var analysis: ImageAnalysis? = null
  private var recording: Recording? = null
  private var analyzer: ImageAnalysis.Analyzer? = null
  private var lastBind: Pair<CameraLens, CaptureProfile>? = null
  private var watchingStream = false
  @Volatile private var recordedNanos = 0L
  @Volatile override var photoSize: PixelSize? = null
    private set

  private val cameraObserver = Observer<CameraState> { state ->
    when {
      state.error != null -> sink(CaptureEvent.Fault(if (isRecoverable(state.error!!.code)) FaultKind.RESET else FaultKind.OTHER))
      state.type == CameraState.Type.OPEN -> announceOpened()
      else -> sink(CaptureEvent.CameraClosed)
    }
  }
  private val streamObserver = Observer<PreviewView.StreamState> { stream -> sink(CaptureEvent.Streaming(stream == PreviewView.StreamState.STREAMING)) }

  override fun setSink(sink: (CaptureEvent) -> Unit) {
    this.sink = sink
  }

  override fun setAudioIssueSink(sink: (CaptureAudioIssue) -> Unit) { audioIssue = sink }

  override fun setHost(view: PreviewView?, owner: LifecycleOwner?) {
    this.view = view
    this.owner = owner
  }

  override fun sensorToView(): Matrix? {
    val host = view ?: return null
    return host.sensorToViewTransform
  }

  override fun bind(lens: CameraLens, profile: CaptureProfile) {
    lastBind = lens to profile
    val generation = session.incrementAndGet()
    main.execute { bindNow(lens, profile, generation) }
  }

  private fun granted(permission: String) = context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

  private fun bindNow(lens: CameraLens, profile: CaptureProfile, generation: Long) {
    if (generation != session.get()) return
    val host = view
    val lifecycle = owner
    if (host == null || lifecycle == null) return sink(CaptureEvent.Refuse(CameraRefusal.CONFIGURE_FAILED))
    if (!granted(Manifest.permission.CAMERA) || (profile.bindPlan().audioAtBind && !granted(Manifest.permission.RECORD_AUDIO))) {
      return sink(CaptureEvent.Refuse(CameraRefusal.PERMISSION_DENIED))
    }
    val future = ProcessCameraProvider.getInstance(context)
    future.addListener({
      try {
        if (generation != session.get()) return@addListener
        val provider = future.get()
        val selector = if (lens == CameraLens.FRONT) CameraSelector.DEFAULT_FRONT_CAMERA else CameraSelector.DEFAULT_BACK_CAMERA
        if (!provider.hasCamera(selector)) return@addListener sink(CaptureEvent.Refuse(CameraRefusal.NO_CAMERA))
        val info = provider.getCameraInfo(selector)
        calculations.execute {
          try {
            val plan = plan(info, profile)
            main.execute {
              if (generation == session.get()) try { bindOn(provider, lens, profile, host, lifecycle, plan, generation) } catch (error: Exception) { configureFailed(error, generation) }
            }
          } catch (error: Exception) { configureFailed(error, generation) }
        }
      } catch (error: Exception) {
        configureFailed(error.cause ?: error, generation)
      }
    }, main)
  }

  private fun configureFailed(error: Throwable, generation: Long) {
    main.execute {
      if (generation != session.get()) return@execute
      Media.recordNativeFailure(com.noma4i.medialayer.FailureSource.CAMERA, error)
      sink(CaptureEvent.Refuse(CameraRefusal.CONFIGURE_FAILED))
    }
  }

  private fun bindOn(provider: ProcessCameraProvider, lens: CameraLens, profile: CaptureProfile, host: PreviewView, lifecycle: LifecycleOwner, plan: Result<Plan>, generation: Long) {
    cameras = provider
    release(provider)
    val selector = if (lens == CameraLens.FRONT) CameraSelector.DEFAULT_FRONT_CAMERA else CameraSelector.DEFAULT_BACK_CAMERA
    if (!provider.hasCamera(selector)) return sink(CaptureEvent.Refuse(CameraRefusal.NO_CAMERA))
    val outputs = profile.bindPlan()
    // A video plan is required whenever the video use case is bound: the dual mode never drops it silently.
    val ready = if (outputs.video) plan.getOrElse { return configureFailed(it, generation) } else plan.getOrNull()
    photoSize = ready?.photoSize
    host.scaleX = 1f
    val mirrorFront = profile.mirrorsFrontPreview()
    MediaTrace.emit("camera") { "preview lens=$lens mirrorFront=$mirrorFront previewMirrored=${previewMirrored(lens, mirrorFront)}" }
    val made = Preview.Builder().setResolutionSelector(previewSelector(ready, profile))
      .setMirrorMode(previewMirrorMode(mirrorFront)).build().apply { surfaceProvider = host.surfaceProvider }
    val cases = mutableListOf<UseCase>(made)
    preview = made
    if (outputs.photo) {
      val capture = ImageCapture.Builder().setCaptureMode(ImageCapture.CAPTURE_MODE_MINIMIZE_LATENCY).setJpegQuality(profile.photoQuality.toInt())
        .setResolutionSelector(photoSelector(ready)).build()
      photo = capture
      cases += capture
    }
    if (outputs.video) {
      val quality = ready?.quality ?: Quality.HD
      val recorder = Recorder.Builder().setQualitySelector(QualitySelector.from(quality, FallbackStrategy.lowerQualityOrHigherThan(quality)))
      ready?.aspect?.let { recorder.setAspectRatio(if (it == CaptureAspect.FOUR_THREE) AspectRatio.RATIO_4_3 else AspectRatio.RATIO_16_9) }
      val builder = VideoCapture.Builder(recorder.build())
        .setMirrorMode(profile.videoMirrorMode())
      ready?.let { builder.setTargetFrameRate(android.util.Range(it.frameRate.low.toInt(), it.frameRate.high.toInt())) }
      val offered = if (Recorder.getVideoCapabilities(provider.getCameraInfo(selector)).isStabilizationSupported) listOf(VideoStabilization.STANDARD, VideoStabilization.CINEMATIC) else emptyList()
      stabilizationMode(profile.stabilization, offered)?.let { builder.setVideoStabilizationEnabled(it != VideoStabilization.OFF) }
      val capture = builder.build()
      movie = capture
      cases += capture
    }
    analyzer?.let { tap ->
      val use = ImageAnalysis.Builder().setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST).build().apply { setAnalyzer(main, tap) }
      analysis = use
      cases += use
    }
    // An unsupported combination of the use cases is an explicit failure: no use case of the request is left out.
    val active = try {
      provider.bindToLifecycle(lifecycle, selector, *cases.toTypedArray())
    } catch (error: Exception) {
      preview = null
      photo = null
      movie = null
      analysis = null
      throw error
    }
    camera = active
    boundLens = lens
    if (outputs.photo && profile.reducesRedEye) enableRedEyeReduction(active)
    active.cameraInfo.cameraState.observe(lifecycle, cameraObserver)
    if (!watchingStream) {
      watchingStream = true
      host.previewStreamState.observe(lifecycle, streamObserver)
    }
  }

  private fun enableRedEyeReduction(bound: Camera) {
    val modes = Camera2CameraInfo.from(bound.cameraInfo).getCameraCharacteristic(CameraCharacteristics.CONTROL_AE_AVAILABLE_MODES) ?: return
    if (AE_MODE_ON_AUTO_FLASH_REDEYE !in modes) return
    androidx.camera.camera2.interop.Camera2CameraControl.from(bound.cameraControl).addCaptureRequestOptions(
      androidx.camera.camera2.interop.CaptureRequestOptions.Builder()
        .setCaptureRequestOption(android.hardware.camera2.CaptureRequest.CONTROL_AE_MODE, AE_MODE_ON_AUTO_FLASH_REDEYE).build()
    )
  }

  private fun announceOpened() {
    val bound = camera ?: return
    val zoom = bound.cameraInfo.zoomState.value
    val torch = bound.cameraInfo.hasFlashUnit()
    val regions = Camera2CameraInfo.from(bound.cameraInfo).getCameraCharacteristic(CameraCharacteristics.CONTROL_MAX_REGIONS_AF) ?: 0
    val facts = CameraFacts(
      hasTorch = torch,
      hasPhotoFlash = photo != null && torch,
      canFlipWhileRecording = false,
      canLockFocus = regions > 0,
      centerStageSupported = false,
      hasUltraWide = boundLens == CameraLens.BACK && (zoom?.minZoomRatio ?: 1f) < 1f,
      centerStageActive = null,
      stabilization = null,
      videoSize = movie?.resolutionInfo?.resolution?.let { PixelSize(it.width.toUInt(), it.height.toUInt()) },
      photoSize = photo?.resolutionInfo?.resolution?.let { PixelSize(it.width.toUInt(), it.height.toUInt()) },
      visibleShortSpan = null,
      stopHalf = false,
      stopOne = false,
      stopTwo = false,
      stopFive = false
    )
    sink(CaptureEvent.Opened(zoom?.minZoomRatio ?: 1f, zoom?.maxZoomRatio ?: 1f, facts))
  }

  private fun release(provider: ProcessCameraProvider) {
    stopRamp()
    camera?.let { it.cameraInfo.cameraState.removeObserver(cameraObserver) }
    val cases = listOfNotNull(preview, photo, movie, analysis)
    if (cases.isNotEmpty()) provider.unbind(*cases.toTypedArray())
    preview = null
    photo = null
    movie = null
    analysis = null
    camera = null
  }

  override fun unbind() {
    session.incrementAndGet()
    lastBind = null
    main.execute {
      stopRamp()
      recording?.close()
      recording = null
      cameras?.let(::release)
      if (watchingStream) {
        view?.previewStreamState?.removeObserver(streamObserver)
        watchingStream = false
      }
    }
  }

  override fun close() {
    calculations.shutdown()
  }

  override suspend fun takePhoto(file: File, flash: PhotoFlash, profile: CaptureProfile) {
    val capture = photo ?: throw IllegalStateException("no photo use case is bound")
    withContext(Dispatchers.Main.immediate) {
      val unit = camera?.cameraInfo?.hasFlashUnit() == true
      capture.flashMode = when {
        !unit -> ImageCapture.FLASH_MODE_OFF
        flash == PhotoFlash.ON -> ImageCapture.FLASH_MODE_ON
        flash == PhotoFlash.AUTO -> ImageCapture.FLASH_MODE_AUTO
        else -> ImageCapture.FLASH_MODE_OFF
      }
      suspendCancellableCoroutine<Unit> { continuation ->
        capture.takePicture(ImageCapture.OutputFileOptions.Builder(file).build(), main, object : ImageCapture.OnImageSavedCallback {
          override fun onImageSaved(outputFileResults: ImageCapture.OutputFileResults) = continuation.resume(Unit)

          override fun onError(exception: ImageCaptureException) = continuation.resumeWithException(exception)
        })
      }
    }
  }

  override fun beginRecording(file: File, profile: CaptureProfile, lens: CameraLens) {
    beginRecording(file, profile, lens) { it() }
  }

  override fun beginRecording(file: File, profile: CaptureProfile, lens: CameraLens, start: (() -> Unit) -> Unit) {
    val generation = session.get()
    main.execute {
      if (generation != session.get()) return@execute
      val output = movie?.output ?: return@execute sink(CaptureEvent.RecordFinished(RecordEnd.FAILED))
      start {
        try {
          recordedNanos = 0
          var pending = output.prepareRecording(context, FileOutputOptions.Builder(file).setDurationLimitMillis(profile.maxDurationMs.toLong()).build())
          if (profile.bindPlan().audioAtStart) pending = pending.withAudioEnabled()
          recording = pending.start(main) { event ->
            when (event) {
              is VideoRecordEvent.Start -> sink(CaptureEvent.RecordStarted)
              is VideoRecordEvent.Status -> {
                recordedNanos = event.recordingStats.recordedDurationNanos
                if (profile.audio) audioIssueOf(event.recordingStats.audioStats.audioState)?.let(audioIssue)
              }
              is VideoRecordEvent.Finalize -> {
                recording = null
                sink(CaptureEvent.RecordFinished(endOf(event.error)))
              }
              else -> Unit
            }
          }
        } catch (error: Exception) {
          Media.recordNativeFailure(com.noma4i.medialayer.FailureSource.RECORDER, error)
          if (error is SecurityException) audioIssue(CaptureAudioIssue.PERMISSION_DENIED)
          sink(CaptureEvent.RecordFinished(RecordEnd.FAILED))
        }
      }
    }
  }

  override fun endRecording() {
    main.execute { recording?.stop() }
  }

  override fun recordedMs(): Long = recordedNanos / 1_000_000

  override fun setTorch(on: Boolean) {
    main.execute { camera?.cameraControl?.enableTorch(on) }
  }

  override fun setTorch(on: Boolean, done: (Throwable?) -> Unit) {
    main.execute {
      val future = camera?.cameraControl?.enableTorch(on) ?: return@execute done(IllegalStateException("Camera is closed"))
      future.addListener({ try { future.get(); done(null) } catch (error: Exception) { done(error.cause ?: error) } }, main)
    }
  }

  override fun setZoom(ratio: Float) {
    val generation = session.get()
    main.execute {
      if (generation != session.get()) return@execute
      stopRamp()
      camera?.cameraControl?.setZoomRatio(ratio)
    }
  }

  override fun setZoom(ratio: Float, done: (Throwable?) -> Unit) {
    val generation = session.get()
    main.execute {
      if (generation != session.get()) return@execute
      stopRamp()
      val bound = camera ?: return@execute done(IllegalStateException("Camera is closed"))
      applyZoom(bound, generation, ratio, done)
    }
  }

  /** The camera of this bind still runs: a rebind, an unbind or a close made the work of an older one stale. */
  private fun live(generation: Long, bound: Camera) = generation == session.get() && bound === camera

  private fun applyZoom(bound: Camera, generation: Long, ratio: Float, done: (Throwable?) -> Unit) {
    val future = bound.cameraControl.setZoomRatio(ratio)
    future.addListener({
      if (!live(generation, bound)) return@addListener
      try { future.get(); done(null) } catch (error: Exception) { done(error.cause ?: error) }
    }, main)
  }

  /** The number of the latest focus request; Main only. A newer focus or a release retires an older one. */
  private var focusRequest = 0L

  /** The point is mapped by the preview view, which accounts for the crop, the rotation and the mirror. A locked focus does not cancel itself. */
  override fun focus(id: ULong, point: PreviewPoint, lock: Boolean, done: (Boolean) -> Unit) {
    val generation = session.get()
    main.execute {
      if (generation != session.get()) return@execute
      val request = ++focusRequest
      val bound = camera
      val host = view
      if (bound == null || host == null || host.width == 0 || host.height == 0) {
        MediaTrace.emit("camera") { "focus id=$id refused bound=${bound != null} view=${host?.width}x${host?.height}" }
        return@execute done(false)
      }
      val metering = host.meteringPointFactory.createPoint(point.x * host.width, point.y * host.height)
      val action = FocusMeteringAction.Builder(metering, FocusMeteringAction.FLAG_AF or FocusMeteringAction.FLAG_AE)
      if (lock) action.disableAutoCancel()
      val future = bound.cameraControl.startFocusAndMetering(action.build())
      future.addListener({
        if (!live(generation, bound) || request != focusRequest) return@addListener
        val result = try { future.get() } catch (error: Exception) { null }
        MediaTrace.emit("camera") { "focus id=$id lock=$lock result=${result?.isFocusSuccessful ?: "error"}" }
        done(result != null)
      }, main)
    }
  }

  override fun releaseFocus() {
    val generation = session.get()
    main.execute {
      if (generation != session.get()) return@execute
      focusRequest++
      camera?.cameraControl?.cancelFocusAndMetering()
    }
  }

  /** Steps the zoom in log space on the display frames; only the exact end reports to [done]. */
  override fun rampZoom(ratio: Float, rampMs: UInt, done: (Throwable?) -> Unit) {
    val generation = session.get()
    main.execute {
      if (generation != session.get()) return@execute
      stopRamp()
      val bound = camera ?: return@execute done(IllegalStateException("Camera is closed"))
      val from = bound.cameraInfo.zoomState.value?.zoomRatio ?: ratio
      if (rampMs == 0u || from <= 0f || from == ratio) return@execute applyZoom(bound, generation, ratio, done)
      val frames = ZoomFrames(from, ratio)
      val animator = ValueAnimator.ofFloat(0f, 1f)
      animator.duration = rampMs.toLong()
      animator.interpolator = LinearInterpolator()
      animator.addUpdateListener {
        if (live(generation, bound)) frames.update(it.animatedFraction)?.let(bound.cameraControl::setZoomRatio)
      }
      animator.addListener(object : AnimatorListenerAdapter() {
        private var cancelled = false
        override fun onAnimationCancel(animation: Animator) { cancelled = true }
        override fun onAnimationEnd(animation: Animator) {
          if (ramp === animation) ramp = null
          val target = frames.end(cancelled) ?: return
          if (live(generation, bound)) applyZoom(bound, generation, target, done)
        }
      })
      ramp = animator
      animator.start()
    }
  }

  private fun stopRamp() {
    val running = ramp ?: return
    ramp = null
    running.cancel()
  }

  override fun setFrameTap(analyzer: ImageAnalysis.Analyzer?) {
    main.execute {
      if (this.analyzer === analyzer) return@execute
      this.analyzer = analyzer
      if (analyzer != null && analysis != null) analysis?.setAnalyzer(main, analyzer)
      reconcileAnalysis()
    }
  }

  private fun reconcileAnalysis() {
    if (recording != null || camera == null || (analysis != null) == (analyzer != null)) return
    lastBind?.let { (lens, profile) -> bind(lens, profile) }
  }

  private fun plan(info: CameraInfo, profile: CaptureProfile): Result<Plan> {
    val camera2 = Camera2CameraInfo.from(info)
    val id = camera2.cameraId
    val map = camera2.getCameraCharacteristic(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP) ?: return Result.failure(PlanRefused(PlanRefusal.NO_STREAM_MAP, PlanFacts(id, emptyList())))
    val jpeg = map.getOutputSizes(ImageFormat.JPEG).orEmpty().map { PixelSize(it.width.toUInt(), it.height.toUInt()) }
    val rates = camera2.getCameraCharacteristic(CameraCharacteristics.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES).orEmpty().map { FpsRange(it.lower.toUInt(), it.upper.toUInt()) }
    val supported = Recorder.getVideoCapabilities(info).getSupportedQualities(DynamicRange.SDR)
    val defaults = QUALITIES.filter { it in supported }.mapNotNull { quality ->
      QualitySelector.getResolution(info, quality)?.let { RecorderOffer(quality, PixelSize(it.width.toUInt(), it.height.toUInt())) }
    }
    val streams = if (profile.explicitVideoAspect() == null) emptyList() else map.getOutputSizes(android.graphics.SurfaceTexture::class.java).orEmpty().map { PixelSize(it.width.toUInt(), it.height.toUInt()) }
    val (chosen, choice) = pickRecorder(defaults, streams, jpeg, rates, profile) ?: return Result.failure(PlanRefused(PlanRefusal.NO_FORMAT, PlanFacts(id, supported.map { it.toString() })))
    return Result.success(Plan(chosen.quality, choice.photoSize, choice.frameRate, chosen.aspect))
  }

  private fun aspect(size: PixelSize): AspectRatioStrategy {
    val wide = size.width.toDouble() / size.height.toDouble()
    val ratio = if (wide >= 1) wide else 1 / wide
    return if (kotlin.math.abs(ratio - 16.0 / 9) / (16.0 / 9) < ASPECT_TOLERANCE) AspectRatioStrategy.RATIO_16_9_FALLBACK_AUTO_STRATEGY else AspectRatioStrategy.RATIO_4_3_FALLBACK_AUTO_STRATEGY
  }

  private fun previewSelector(plan: Plan?, profile: CaptureProfile): ResolutionSelector {
    val builder = ResolutionSelector.Builder()
    when (plan?.aspect) {
      CaptureAspect.FOUR_THREE -> builder.setAspectRatioStrategy(AspectRatioStrategy.RATIO_4_3_FALLBACK_AUTO_STRATEGY)
      CaptureAspect.SIXTEEN_NINE -> builder.setAspectRatioStrategy(AspectRatioStrategy.RATIO_16_9_FALLBACK_AUTO_STRATEGY)
      else -> (plan?.photoSize ?: profile.videoSize)?.let { builder.setAspectRatioStrategy(aspect(it)) }
    }
    return builder.build()
  }

  private fun photoSelector(plan: Plan?): ResolutionSelector {
    val builder = ResolutionSelector.Builder()
    val size = plan?.photoSize ?: return builder.build()
    builder.setAspectRatioStrategy(aspect(size))
    builder.setResolutionFilter { supported, _ ->
      val exact = supported.filter { (it.width.toUInt() == size.width && it.height.toUInt() == size.height) || (it.width.toUInt() == size.height && it.height.toUInt() == size.width) }
      exact + (supported - exact.toSet())
    }
    return builder.build()
  }

  /** The end of the CameraX take as the core knows it: no error is a stop, the duration limit is the limit, any other error is a failed take. */
  private fun endOf(error: Int) = when (error) {
    VideoRecordEvent.Finalize.ERROR_NONE -> RecordEnd.COMPLETED
    VideoRecordEvent.Finalize.ERROR_DURATION_LIMIT_REACHED -> RecordEnd.LIMIT_REACHED
    else -> RecordEnd.FAILED
  }

  /** The state of the sound of a take, as CameraX reports it with every status: the core hears the sound flow and its loss from it. */
  private fun audioIssueOf(state: Int) = when (state) {
    AudioStats.AUDIO_STATE_ACTIVE -> CaptureAudioIssue.ACTIVE
    AudioStats.AUDIO_STATE_SOURCE_SILENCED -> CaptureAudioIssue.SILENCED
    AudioStats.AUDIO_STATE_SOURCE_ERROR -> CaptureAudioIssue.SOURCE_ERROR
    AudioStats.AUDIO_STATE_ENCODER_ERROR -> CaptureAudioIssue.ENCODER_ERROR
    else -> null
  }

  private fun isRecoverable(code: Int) = code == CameraState.ERROR_CAMERA_IN_USE || code == CameraState.ERROR_MAX_CAMERAS_IN_USE || code == CameraState.ERROR_OTHER_RECOVERABLE_ERROR

  private companion object {
    const val AE_MODE_ON_AUTO_FLASH_REDEYE = 4
    val QUALITIES = listOf(Quality.SD, Quality.HD, Quality.FHD, Quality.UHD)
  }
}
