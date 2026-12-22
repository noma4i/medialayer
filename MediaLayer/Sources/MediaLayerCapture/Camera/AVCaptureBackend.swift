#if os(iOS)
@preconcurrency import AVFoundation
import CoreMedia
import Foundation
import MediaLayer
import MediaLayerUI

/// The two process-wide Center Stage controls of AVFoundation.
protocol CenterStageNative: AnyObject {
  var mode: AVCaptureDevice.CenterStageControlMode { get set }
  var enabled: Bool { get set }
}

final class SystemCenterStage: CenterStageNative {
  var mode: AVCaptureDevice.CenterStageControlMode {
    get { AVCaptureDevice.centerStageControlMode }
    set { AVCaptureDevice.centerStageControlMode = newValue }
  }

  var enabled: Bool {
    get { AVCaptureDevice.isCenterStageEnabled }
    set { AVCaptureDevice.isCenterStageEnabled = newValue }
  }
}

/// Shared owner of the process-wide Center Stage settings. The latest active request wins, the last release restores the user setting, and a setting changed by someone else is never overwritten.
final class CenterStageControl: @unchecked Sendable {
  static let shared = CenterStageControl(native: SystemCenterStage())

  private struct Setting: Equatable {
    var mode: AVCaptureDevice.CenterStageControlMode
    var enabled: Bool
  }

  private let native: CenterStageNative
  private let lock = NSLock()
  private var owners: [(token: UUID, enabled: Bool)] = []
  private var original: Setting?
  private var written: Setting?
  private var yielded = false

  init(native: CenterStageNative) {
    self.native = native
  }

  /// Only an explicit request on a format that supports the control; `System`, nil and unsupported formats make no request and no write.
  static func request(_ stage: CenterStage?, supported: Bool) -> Bool? {
    guard supported else { return nil }
    switch stage {
    case .off: return false
    case .on: return true
    case .system, nil: return nil
    }
  }

  func acquire(_ token: UUID, enabled: Bool) {
    lock.withLock {
      owners.removeAll { $0.token == token }
      if owners.isEmpty {
        let now = Setting(mode: native.mode, enabled: native.enabled)
        original = now
        written = now
        yielded = false
      }
      owners.append((token, enabled))
      apply()
    }
  }

  func release(_ token: UUID) {
    lock.withLock {
      guard let index = owners.firstIndex(where: { $0.token == token }) else { return }
      let wasLatest = index == owners.count - 1
      owners.remove(at: index)
      if !owners.isEmpty {
        if wasLatest { apply() }
        return
      }
      defer {
        original = nil
        written = nil
        yielded = false
      }
      guard !changedElsewhere(), let original, let written else { return }
      if written.enabled != original.enabled { native.enabled = original.enabled }
      if written.mode != original.mode { native.mode = original.mode }
    }
  }

  private func changedElsewhere() -> Bool {
    if yielded { return true }
    guard let written else { return false }
    yielded = native.mode != written.mode || native.enabled != written.enabled
    return yielded
  }

  /// Takes app control before the first enabled write; a write that differs from the stored value is skipped.
  private func apply() {
    guard !changedElsewhere(), var current = written, let want = owners.last?.enabled else { return }
    if current.mode != .app {
      native.mode = .app
      current.mode = .app
    }
    if current.enabled != want {
      native.enabled = want
      current.enabled = want
    }
    written = current
  }
}

/// What one bind puts on the session, and when the microphone joins it. The dual mode binds both outputs and no microphone: the microphone joins the running session for one movie only.
struct CaptureOutputPlan: Equatable {
  var photo: Bool
  var movie: Bool
  /// The microphone input is part of the bind (single modes, as before).
  var microphoneAtBind: Bool
  /// The microphone input joins the running session when a movie starts (dual mode with audio).
  var microphoneAtStart: Bool

  init(profile: CaptureProfile) {
    photo = profile.mode == .photo || profile.mode == .photoVideo
    movie = profile.mode == .video || profile.mode == .photoVideo
    microphoneAtBind = profile.audio && profile.mode != .photoVideo
    microphoneAtStart = profile.audio && profile.mode == .photoVideo
  }

}

/// Owner of the callbacks of the running dual movie, touched only on the session queue. A callback of any other take, of a finished take or of an invalidated session has no effect: no event and no detach.
final class MovieCallbackGate {
  private var current: UUID?

  func begin(_ token: UUID) { current = token }

  /// An unbind or a reconfigure ends the take: its late callbacks are stale.
  func invalidate() { current = nil }

  func start(_ token: UUID, emit: () -> Void) {
    guard current == token else { return }
    emit()
  }

  /// The finish is consumed once: the take's own microphone leaves the session first, then the result is told.
  func finish(_ token: UUID, detach: (() -> Void)?, emit: () -> Void) {
    guard current == token else { return }
    current = nil
    detach?()
    emit()
  }
}

/// The ramp rate of `AVCaptureDevice.ramp(toVideoZoomFactor:withRate:)`: the zoom scales by pow(2, rate * time), so the log2 distance over the seconds gives the rate.
enum ZoomRamp {
  static func rate(from: Float, to: Float, rampMs: UInt32) -> Float {
    guard from > 0, to > 0, from != to, rampMs > 0 else { return 0 }
    return abs(log2(to / from)) * 1000 / Float(rampMs)
  }
}

/// The hardware camera: one `AVCaptureSession` with the photo output and the movie output of the profile mode. Every call runs on its own serial queue, never on Main.
final class AVCaptureBackend: NSObject, CaptureBackend, @unchecked Sendable {
  let session = AVCaptureSession()
  private let queue = DispatchQueue(label: "com.noma4i.medialayer.camera.session")
  private let frames = DispatchQueue(label: "com.noma4i.medialayer.camera.frames")
  private let lock = NSLock()
  private var sink: (@Sendable (CaptureEvent) -> Void)?
  private var camera: AVCaptureDevice?
  /// Native zoom factors per main-lens unit of the bound device; session queue only.
  private var zoomScale: CGFloat = 1
  /// The device with a zoom ramp of this backend running; session queue only.
  private var rampingCamera: AVCaptureDevice?
  private var photoOutput: AVCapturePhotoOutput?
  private var movieOutput: AVCaptureMovieFileOutput?
  private var lensRotation: AVCaptureDevice.RotationCoordinator?
  private var poseRotation: AVCaptureDevice.RotationCoordinator?
  private var portraitAngle: CGFloat?
  private var movieDefaultAngle: CGFloat = 0
  private var frameOutput: AVCaptureVideoDataOutput?
  private var recording: MovieDelegate?
  /// The microphone input of the running dual movie, touched only on the session queue.
  private var takeMicrophone: (token: UUID, input: AVCaptureDeviceInput)?
  private let movieGate = MovieCallbackGate()
  private var photoDelegates: [UUID: PhotoDelegate] = [:]
  private var tap: (@Sendable (CVPixelBuffer, UInt64) -> Void)?
  private var chosenPhotoSize: PixelSize?
  private var tokens: [NSObjectProtocol] = []
  private var previews: [ObjectIdentifier: WeakPreview] = [:]
  /// Layers of queued attach and detach calls, guarded by `lock`.
  private var pendingPreviews: [UUID: AVCaptureVideoPreviewLayer] = [:]
  private var previewLinks: [ObjectIdentifier: AVCaptureConnection] = [:]
  private var videoPort: AVCaptureInput.Port?
  /// Front lens and the core rule `captureFrontPreviewMirror` (explicit mirrorFrontPreview, else the file flag of the mode). The movie and photo connections stay unmirrored.
  private var previewMirrored = false
  private var previewLens: CameraLens = .back
  private var previewMirrorFrontVideo = false
  /// The one observation of the focus in flight and the number of the latest focus request; session queue only.
  private var focusWatch: NSKeyValueObservation?
  private var focusRequest: UInt64 = 0
  /// The one observer of the scene change under an unlocked focus; session queue only.
  private var sceneWatch: NSObjectProtocol?
  private var focusReleased: (@Sendable () -> Void)?

  private let centerStage: CenterStageControl
  /// The request of the current bind, touched only on the session queue.
  private var centerStageToken: UUID?

  init(centerStage: CenterStageControl = .shared) {
    self.centerStage = centerStage
    super.init()
    session.automaticallyConfiguresApplicationAudioSession = false
    let center = NotificationCenter.default
    tokens = [
      center.addObserver(forName: AVCaptureSession.didStartRunningNotification, object: session, queue: nil) { [weak self] _ in self?.emit(.streaming(on: true)) },
      center.addObserver(forName: AVCaptureSession.didStopRunningNotification, object: session, queue: nil) { [weak self] _ in self?.emit(.streaming(on: false)) },
      center.addObserver(forName: AVCaptureSession.wasInterruptedNotification, object: session, queue: nil) { [weak self] _ in self?.emit(.streaming(on: false)) },
      center.addObserver(forName: AVCaptureSession.interruptionEndedNotification, object: session, queue: nil) { [weak self] _ in
        guard let self else { return }
        self.emit(.streaming(on: self.session.isRunning))
      },
      center.addObserver(forName: AVCaptureSession.runtimeErrorNotification, object: session, queue: nil) { [weak self] note in
        let error = note.userInfo?[AVCaptureSessionErrorKey] as? AVError
        self?.emit(.fault(kind: error?.code == .mediaServicesWereReset ? .reset : .other))
      }
    ]
  }

  deinit {
    tokens.forEach(NotificationCenter.default.removeObserver)
    session.stopRunning()
  }

  var photoSize: PixelSize? { lock.withLock { chosenPhotoSize } }

  func setSink(_ sink: @escaping @Sendable (CaptureEvent) -> Void) {
    lock.withLock { self.sink = sink }
  }

  func setFocusReleased(_ handler: @escaping @Sendable () -> Void) {
    lock.withLock { focusReleased = handler }
  }

  private func emit(_ event: CaptureEvent) {
    let sink = lock.withLock { self.sink }
    sink?(event)
  }

  /// The preview connection mirror of a bind: the front lens only, by the core rule.
  /// One core call: `flag` is the rule of the profile, `mirrored` is the flag on the front lens only.
  static func previewMirror(lens: CameraLens, profile: CaptureProfile) -> (flag: Bool, mirrored: Bool) {
    let flag = captureFrontPreviewMirror(profile: profile)
    return (flag, lens == .front && flag)
  }

  /// The short-axis field of a format for the widest ranking: only that aspect asks, and the field is the corrected one while distortion correction is on.
  /// The field closures run only for `.widest`, so default and explicit ratios read no per-format field and make no core call.
  static func visibleShortSpan(frame: PixelSize, aspect: CaptureAspect?, correction: Bool, field: () -> Float, correctedField: () -> Float) -> UInt32? {
    guard aspect == .widest else { return nil }
    return captureShortField(frame: frame, horizontalDegrees: Double(correction ? correctedField() : field()))
  }

  /// What the bound device measures after `startRunning`; what the hardware does not tell stays nil. The stop flags are the core's.
  static func facts(device: AVCaptureDevice, lens: CameraLens, photo: AVCapturePhotoOutput?, movie: AVCaptureMovieFileOutput?) -> CameraFacts {
    let format = device.activeFormat
    let video = format.formatDescription.dimensions
    let videoSize = PixelSize(width: UInt32(max(video.width, 0)), height: UInt32(max(video.height, 0)))
    let photoMax = photo?.maxPhotoDimensions
    let photoSize = photoMax.flatMap { $0.width > 0 && $0.height > 0 ? PixelSize(width: UInt32($0.width), height: UInt32($0.height)) : nil }
    let degrees = device.isGeometricDistortionCorrectionEnabled ? format.geometricDistortionCorrectedVideoFieldOfView : format.videoFieldOfView
    let stabilization = movie?.connection(with: .video).flatMap { VideoStabilization(avMode: $0.activeVideoStabilizationMode) }
    return CameraFacts(
      hasTorch: device.hasTorch,
      hasPhotoFlash: photo?.supportedFlashModes.contains(.on) ?? false,
      canFlipWhileRecording: false,
      canLockFocus: device.isFocusModeSupported(.locked) && device.isFocusPointOfInterestSupported,
      centerStageSupported: format.isCenterStageSupported,
      hasUltraWide: lens == .back && device.isVirtualDevice && device.constituentDevices.contains { $0.deviceType == .builtInUltraWideCamera },
      centerStageActive: device.isCenterStageActive,
      stabilization: stabilization,
      videoSize: movie != nil ? videoSize : nil,
      photoSize: photoSize,
      visibleShortSpan: captureShortField(frame: videoSize, horizontalDegrees: Double(degrees)),
      stopHalf: false,
      stopOne: false,
      stopTwo: false,
      stopFive: false
    )
  }

  func bind(lens: CameraLens, profile: CaptureProfile) {
    queue.async { self.configure(lens: lens, profile: profile) }
  }

  private func authorized(_ type: AVMediaType) -> Bool {
    AVCaptureDevice.authorizationStatus(for: type) == .authorized
  }

  private func releaseCenterStage() {
    guard let token = centerStageToken else { return }
    centerStageToken = nil
    centerStage.release(token)
  }

  private func configure(lens: CameraLens, profile: CaptureProfile) {
    cancelRamp()
    supersedeFocus()
    releaseCenterStage()
    let plan = CaptureOutputPlan(profile: profile)
    guard authorized(.video), !plan.microphoneAtBind || authorized(.audio) else { return emit(.refuse(reason: .permissionDenied)) }
    let wide = AVCaptureDevice.default(.builtInWideAngleCamera, for: .video, position: lens == .front ? .front : .back)
    let picked = lens == .back && profile.ultraWide
      ? AVCaptureDevice.default(.builtInTripleCamera, for: .video, position: .back) ?? AVCaptureDevice.default(.builtInDualWideCamera, for: .video, position: .back) ?? wide
      : wide
    guard let device = picked else {
      return emit(.refuse(reason: .noCamera))
    }
    let scale = Self.zoomScale(device)
    zoomScale = scale
    let inputs: [AVCaptureDeviceInput]
    do {
      var made = [try AVCaptureDeviceInput(device: device)]
      if plan.microphoneAtBind {
        guard let microphone = AVCaptureDevice.default(for: .audio) else { return emit(.refuse(reason: .configureFailed)) }
        made.append(try AVCaptureDeviceInput(device: microphone))
      }
      inputs = made
    } catch {
      Media.recordNativeFailure(error, source: .camera)
      return emit(.refuse(reason: .busy))
    }
    let photo = plan.photo ? AVCapturePhotoOutput() : nil
    let movie = plan.movie ? AVCaptureMovieFileOutput() : nil
    // A fragmented movie (default every 10 s) hides its audio track from AVFoundation: write one plain movie.
    movie?.movieFragmentInterval = .invalid
    session.beginConfiguration()
    session.inputs.forEach(session.removeInput)
    session.outputs.forEach(session.removeOutput)
    previewLinks = [:]
    videoPort = nil
    frameOutput = nil
    takeMicrophone = nil
    movieGate.invalidate()
    var outputs: [AVCaptureOutput] = []
    if let photo { outputs.append(photo) }
    if let movie { outputs.append(movie) }
    // Each add is checked right before it, against the session as the earlier adds left it: the dual combination is judged with its own inputs in place.
    var added = true
    for input in inputs where added {
      added = session.canAddInput(input)
      if added { session.addInput(input) }
    }
    for output in outputs where added {
      added = session.canAddOutput(output)
      if added { session.addOutput(output) }
    }
    guard added else {
      session.inputs.forEach(session.removeInput)
      session.outputs.forEach(session.removeOutput)
      session.commitConfiguration()
      return emit(.refuse(reason: .configureFailed))
    }
    videoPort = inputs.first?.ports(for: .video, sourceDeviceType: device.deviceType, sourceDevicePosition: device.position).first
    let mirror = Self.previewMirror(lens: lens, profile: profile)
    let mirrorFront = mirror.flag
    previewMirrored = mirror.mirrored
    previewLens = lens
    previewMirrorFrontVideo = mirrorFront
    previews.keys.forEach(linkPreview)
    // The movie file and the photo never carry a platform mirror: mirroring is the library's own step (stop path for video, MirrorPhoto for photo). The connections are set once per bind: a take only starts writing, the running session is not touched at its start.
    for output in [movie as AVCaptureOutput?, photo] {
      guard let connection = output?.connection(with: .video), connection.isVideoMirroringSupported else { continue }
      connection.automaticallyAdjustsVideoMirroring = false
      connection.isVideoMirrored = false
    }
    session.commitConfiguration()
    camera = device
    photoOutput = photo
    movieOutput = movie
    let lensCoordinator = AVCaptureDevice.RotationCoordinator(device: device, previewLayer: nil)
    lensRotation = lensCoordinator
    poseRotation = lens == .back ? lensCoordinator : AVCaptureDevice.default(.builtInWideAngleCamera, for: .video, position: .back).map { AVCaptureDevice.RotationCoordinator(device: $0, previewLayer: nil) }
    portraitAngle = nil
    movieDefaultAngle = movie?.connection(with: .video)?.videoRotationAngle ?? 0
    let choice: FormatChoice?
    do { choice = try applyFormat(device, profile: profile) }
    catch {
      Media.recordNativeFailure(error, source: .camera)
      choice = nil
    }
    if let enabled = CenterStageControl.request(profile.centerStage, supported: device.activeFormat.isCenterStageSupported) {
      let token = UUID()
      centerStageToken = token
      centerStage.acquire(token, enabled: enabled)
    }
    // Stabilization depends on the active format, so it is set after applyFormat, still inside the bind.
    if let connection = movie?.connection(with: .video) {
      let supported = [VideoStabilization.standard, .cinematic].filter { device.activeFormat.isVideoStabilizationModeSupported($0.avMode) }
      if let mode = stabilizationMode(requested: profile.stabilization, supported: supported) {
        session.beginConfiguration()
        connection.preferredVideoStabilizationMode = mode.avMode
        session.commitConfiguration()
      }
    }
    if let photo, let size = choice?.photoSize {
      photo.maxPhotoDimensions = CMVideoDimensions(width: Int32(size.width), height: Int32(size.height))
    }
    lock.withLock { chosenPhotoSize = choice?.photoSize }
    installFrameOutput()
    if !session.isRunning { session.startRunning() }
    _ = takeAngle()
    let facts = Self.facts(device: device, lens: lens, photo: photo, movie: movie)
    emit(.opened(zoomMin: Float(device.minAvailableVideoZoomFactor * scale), zoomMax: Float(device.maxAvailableVideoZoomFactor * scale), facts: facts))
    emit(.streaming(on: session.isRunning))
  }

  private func applyFormat(_ device: AVCaptureDevice, profile: CaptureProfile) throws -> FormatChoice? {
    let corrected = profile.captureAspect == .widest && device.isGeometricDistortionCorrectionEnabled
    let candidates = device.formats.map { format in
      let video = format.formatDescription.dimensions
      let videoSize = PixelSize(width: UInt32(video.width), height: UInt32(video.height))
      return FormatCandidate(
        videoSize: videoSize,
        photoSizes: format.supportedMaxPhotoDimensions.map { PixelSize(width: UInt32($0.width), height: UInt32($0.height)) },
        frameRates: format.videoSupportedFrameRateRanges.map { FpsRange(low: UInt32($0.minFrameRate), high: UInt32($0.maxFrameRate.rounded(.down))) },
        highPhotoQuality: format.isHighPhotoQualitySupported,
        highestPhotoQuality: format.isHighestPhotoQualitySupported,
        visibleShortSpan: Self.visibleShortSpan(
          frame: videoSize,
          aspect: profile.captureAspect,
          correction: corrected,
          field: { format.videoFieldOfView },
          correctedField: { format.geometricDistortionCorrectedVideoFieldOfView }
        )
      )
    }
    guard let choice = pickFormat(candidates: candidates, profile: profile) else { return nil }
    let chosen = candidates[Int(choice.index)]
    let area: (PixelSize) -> UInt64 = { UInt64($0.width) * UInt64($0.height) }
    let wanted = profile.photoSize.map(area) ?? 0
    let larger = candidates.filter { $0.videoSize == chosen.videoSize && $0.photoSizes.contains { area($0) >= wanted } }.count
    let sizes = chosen.photoSizes.map { "\($0.width)x\($0.height)" }.joined(separator: ",")
    let photo = choice.photoSize.map { "\($0.width)x\($0.height)" } ?? "none"
    MediaTrace.emit("camera", "format chosen=\(choice.index) video=\(chosen.videoSize.width)x\(chosen.videoSize.height) photo=\(photo) photos=[\(sizes)] larger=\(larger)")
    try device.lockForConfiguration()
    device.activeFormat = device.formats[Int(choice.index)]
    let duration = CMTime(value: 1, timescale: CMTimeScale(profile.fps))
    let supported = device.activeFormat.videoSupportedFrameRateRanges.contains { $0.minFrameDuration <= duration && duration <= $0.maxFrameDuration }
    if supported {
      device.activeVideoMinFrameDuration = duration
      device.activeVideoMaxFrameDuration = duration
    }
    device.videoZoomFactor = min(max(1 / zoomScale, device.minAvailableVideoZoomFactor), device.maxAvailableVideoZoomFactor)
    device.unlockForConfiguration()
    return choice
  }

  /// The preview layer joins the session here, on the session queue: both the join and its connection take the session lock, so Main never touches the session.
  func attachPreviewLayer(_ layer: AVCaptureVideoPreviewLayer) {
    let token = hold(layer)
    queue.async {
      guard let layer = self.take(token) else { return }
      let id = ObjectIdentifier(layer)
      layer.setSessionWithNoConnection(self.session)
      self.previews[id] = WeakPreview(layer)
      guard self.videoPort != nil else { return }
      self.session.beginConfiguration()
      self.linkPreview(id)
      self.session.commitConfiguration()
    }
  }

  func detachPreviewLayer(_ layer: AVCaptureVideoPreviewLayer) {
    let token = hold(layer)
    queue.async {
      guard let layer = self.take(token) else { return }
      let id = ObjectIdentifier(layer)
      self.previews[id] = nil
      if let link = self.previewLinks.removeValue(forKey: id) {
        self.session.beginConfiguration()
        self.session.removeConnection(link)
        self.session.commitConfiguration()
      }
      layer.session = nil // a layer that still holds the session configures it on the thread that releases it
    }
  }

  /// Keeps the layer alive until the queued operation takes it. The queue block carries only the token.
  private func hold(_ layer: AVCaptureVideoPreviewLayer) -> UUID {
    let token = UUID()
    lock.withLock { pendingPreviews[token] = layer }
    return token
  }

  private func take(_ token: UUID) -> AVCaptureVideoPreviewLayer? {
    lock.withLock { pendingPreviews.removeValue(forKey: token) }
  }

  private func linkPreview(_ id: ObjectIdentifier) {
    guard previewLinks[id] == nil, let port = videoPort else { return }
    guard let layer = previews[id]?.layer else {
      previews[id] = nil
      return
    }
    let link = AVCaptureConnection(inputPort: port, videoPreviewLayer: layer)
    guard session.canAddConnection(link) else { return }
    session.addConnection(link)
    if link.isVideoMirroringSupported {
      link.automaticallyAdjustsVideoMirroring = false
      link.isVideoMirrored = previewMirrored
    }
    MediaTrace.emit("camera", "preview lens=\(previewLens == .front ? "FRONT" : "BACK") mirrorFront=\(previewMirrorFrontVideo) previewMirrored=\(link.isVideoMirrored)")
    previewLinks[id] = link
  }

  /// The take angle of the lens is Apple's capture angle of that lens while the phone is upright, so a take keeps the portrait frame in any pose.
  private func takeAngle() -> CGFloat {
    let capture = lensRotation?.videoRotationAngleForHorizonLevelCapture
    let upright = poseRotation.map { $0.videoRotationAngleForHorizonLevelCapture == 90 } ?? true
    if upright, let capture { portraitAngle = capture }
    let angle = portraitAngle ?? capture.flatMap { upright ? $0 : nil } ?? (movieDefaultAngle + 90).truncatingRemainder(dividingBy: 360)
    MediaTrace.emit("camera", "take angle=\(angle) capture=\(capture.map { "\($0)" } ?? "none") pose=\(poseRotation.map { "\($0.videoRotationAngleForHorizonLevelCapture)" } ?? "none") default=\(movieDefaultAngle) learned=\(portraitAngle != nil)")
    return angle
  }

  func unbind() {
    unbind(completion: {})
  }

  func unbind(completion: @escaping @Sendable () -> Void) {
    queue.async {
      if self.movieOutput?.isRecording == true { self.movieOutput?.stopRecording() }
      self.cancelRamp()
      self.supersedeFocus()
      self.session.stopRunning()
      self.session.beginConfiguration()
      self.session.inputs.forEach(self.session.removeInput)
      self.session.outputs.forEach(self.session.removeOutput)
      self.session.commitConfiguration()
      self.previewLinks = [:]
      self.videoPort = nil
      self.camera = nil
      self.photoOutput = nil
      self.movieOutput = nil
      self.lensRotation = nil
      self.poseRotation = nil
      self.portraitAngle = nil
      self.frameOutput = nil
      self.recording = nil
      self.takeMicrophone = nil
      self.movieGate.invalidate()
      self.releaseCenterStage()
      completion()
    }
  }

  func takePhoto(flash: PhotoFlash, profile: CaptureProfile) async throws -> Data {
    try await withCheckedThrowingContinuation { continuation in
      queue.async {
        guard let output = self.photoOutput, self.session.isRunning else {
          return continuation.resume(throwing: MediaError.Camera(reason: .notReady, detail: cameraRefusalText(reason: .notReady), recordedMs: nil))
        }
        let settings = AVCapturePhotoSettings(format: [
          AVVideoCodecKey: AVVideoCodecType.jpeg,
          AVVideoCompressionPropertiesKey: [AVVideoQualityKey: Double(profile.photoQuality) / 100]
        ])
        settings.maxPhotoDimensions = output.maxPhotoDimensions
        let wanted: AVCaptureDevice.FlashMode
        switch flash {
        case .off: wanted = .off
        case .on: wanted = .on
        case .auto: wanted = .auto
        }
        settings.flashMode = output.supportedFlashModes.contains(wanted) ? wanted : .off
        if profile.reducesRedEye, output.isAutoRedEyeReductionSupported { settings.isAutoRedEyeReductionEnabled = true }
        let id = UUID()
        let delegate = PhotoDelegate { result in
          self.queue.async { self.photoDelegates[id] = nil }
          continuation.resume(with: result)
        }
        self.photoDelegates[id] = delegate
        MediaTrace.emit("camera", "photo lens=\(self.previewLens == .front ? "FRONT" : "BACK") connectionMirrored=\(output.connection(with: .video)?.isVideoMirrored ?? false) mirrorFrontPhoto=\(profile.mirrorFrontPhoto)")
        output.capturePhoto(with: settings, delegate: delegate)
      }
    }
  }

  func beginRecording(to url: URL, profile: CaptureProfile, lens: CameraLens) {
    queue.async { [weak self] in
      guard let self else { return }
      guard let output = self.movieOutput, !output.isRecording, self.session.isRunning else { return self.emit(.recordFinished(end: .failed)) }
      if let connection = output.connection(with: .video) {
        let angle = self.takeAngle()
        if connection.isVideoRotationAngleSupported(angle) { connection.videoRotationAngle = angle }
      }
      let plan = CaptureOutputPlan(profile: profile)
      let token = UUID()
      if plan.microphoneAtStart, let refusal = self.attachMicrophone(token: token, output: output) {
        self.emit(.revoked(reason: refusal))
        return self.emit(.recordFinished(end: .failed))
      }
      // The movie output writes the sound itself: the core only needs to hear that the microphone of this take is live.
      if profile.audio { self.emit(.audioFlow(flowing: true)) }
      output.maxRecordedDuration = CMTime(value: CMTimeValue(profile.maxDurationMs), timescale: 1000)
      let attached = plan.microphoneAtStart
      // The dual movie shares the session with photos: its callbacks reach the sink only through the gate, on the session queue.
      let dual = plan.photo && plan.movie
      if dual { self.movieGate.begin(token) }
      let delegate = MovieDelegate(onStart: { [weak self] in
        guard let self else { return }
        let started = {
          if let connection = self.movieOutput?.connection(with: .video) {
            NSLog("movie stabilization preferred=%ld active=%ld", connection.preferredVideoStabilizationMode.rawValue, connection.activeVideoStabilizationMode.rawValue)
          }
          self.emit(.recordStarted)
        }
        guard dual else { return started() }
        self.queue.async { self.movieGate.start(token, emit: started) }
      }, onFinish: { [weak self] end in
        guard let self else { return }
        let finished = { self.emit(.recordFinished(end: end)) }
        guard dual else { return finished() }
        self.queue.async {
          self.movieGate.finish(token, detach: attached ? { self.detachMicrophone(token: token) } : nil, emit: finished)
        }
      })
      self.recording = delegate
      output.startRecording(to: url, recordingDelegate: delegate)
    }
  }

  /// Joins the microphone of one dual movie to the running session, in one balanced configuration, and checks the movie audio connection before the start. A refusal leaves the session as it was. Session queue only.
  private func attachMicrophone(token: UUID, output: AVCaptureMovieFileOutput) -> CameraRefusal? {
    guard authorized(.audio) else { return .permissionDenied }
    guard let device = AVCaptureDevice.default(for: .audio) else { return .configureFailed }
    let input: AVCaptureDeviceInput
    do { input = try AVCaptureDeviceInput(device: device) }
    catch {
      Media.recordNativeFailure(error, source: .camera)
      return microphoneRefusal(error) == .permissionDenied ? .permissionDenied : .configureFailed
    }
    session.beginConfiguration()
    guard session.canAddInput(input) else {
      session.commitConfiguration()
      return .configureFailed
    }
    session.addInput(input)
    session.commitConfiguration()
    guard let connection = output.connection(with: .audio), connection.isEnabled else {
      session.beginConfiguration()
      session.removeInput(input)
      session.commitConfiguration()
      return .configureFailed
    }
    takeMicrophone = (token, input)
    return nil
  }

  /// Removes only the microphone of this take: after an unbind or a rebind the token no longer matches and nothing is touched.
  private func detachMicrophone(token: UUID) {
    guard let attached = takeMicrophone, attached.token == token else { return }
    let input = attached.input
    takeMicrophone = nil
    session.beginConfiguration()
    session.removeInput(input)
    session.commitConfiguration()
  }

  func endRecording() {
    queue.async { if self.movieOutput?.isRecording == true { self.movieOutput?.stopRecording() } }
  }

  func recordedMs() -> UInt64 {
    let seconds = movieOutput?.recordedDuration.seconds ?? 0
    return seconds.isFinite && seconds > 0 ? UInt64(seconds * 1000) : 0
  }

  func setTorch(_ on: Bool) throws {
    try queue.sync {
      guard let camera = self.camera, camera.hasTorch else { throw NSError(domain: AVFoundationErrorDomain, code: -1) }
      try camera.lockForConfiguration()
      camera.torchMode = on ? .on : .off
      camera.unlockForConfiguration()
    }
  }

  func setZoom(_ ratio: Float) throws {
    try queue.sync {
      guard let camera = self.camera else { throw NSError(domain: AVFoundationErrorDomain, code: -1) }
      try camera.lockForConfiguration()
      defer { camera.unlockForConfiguration() }
      camera.videoZoomFactor = try Self.zoomTarget(camera, ratio, scale: zoomScale)
      rampingCamera = nil
    }
  }

  func rampZoom(_ ratio: Float, rampMs: UInt32) throws {
    try queue.sync {
      guard let camera = self.camera else { throw NSError(domain: AVFoundationErrorDomain, code: -1) }
      try camera.lockForConfiguration()
      defer { camera.unlockForConfiguration() }
      let target = try Self.zoomTarget(camera, ratio, scale: zoomScale)
      let rate = ZoomRamp.rate(from: Float(camera.videoZoomFactor * zoomScale), to: ratio, rampMs: rampMs)
      if rate > 0 {
        camera.ramp(toVideoZoomFactor: target, withRate: rate)
        rampingCamera = camera
      } else {
        camera.videoZoomFactor = target
        rampingCamera = nil
      }
    }
  }

  /// The ratio inside the zoom range the device offers now, read under the configuration lock; a value outside it is refused before any native write.
  private static func zoomTarget(_ camera: AVCaptureDevice, _ ratio: Float, scale: CGFloat) throws -> CGFloat {
    let native = CGFloat(ratio) / scale
    guard ratio.isFinite, native >= camera.minAvailableVideoZoomFactor, native <= camera.maxAvailableVideoZoomFactor else {
      throw NSError(domain: AVFoundationErrorDomain, code: -1)
    }
    return min(max(native, camera.minAvailableVideoZoomFactor), camera.maxAvailableVideoZoomFactor)
  }

  /// Main-lens units of a native zoom factor: the system multiplier when it gives one, else a virtual device starts on its wide lens at the first switch-over, else 1.
  static func zoomScale(multiplier: CGFloat?, switchOver: [NSNumber], isVirtual: Bool) -> CGFloat {
    if let multiplier, multiplier > 0 { return multiplier }
    if isVirtual, let first = switchOver.first?.doubleValue, first > 1 { return CGFloat(1 / first) }
    return 1
  }

  private static func zoomScale(_ device: AVCaptureDevice) -> CGFloat {
    var multiplier: CGFloat?
    if #available(iOS 18.0, *) { multiplier = device.displayVideoZoomFactorMultiplier }
    return zoomScale(multiplier: multiplier, switchOver: device.virtualDeviceSwitchOverVideoZoomFactors, isVirtual: device.isVirtualDevice)
  }

  /// Ends the ramp this backend started, on the session queue and under the configuration lock; a device with no ramp of ours is not touched.
  private func cancelRamp() {
    guard let camera = rampingCamera else { return }
    rampingCamera = nil
    do { try camera.lockForConfiguration() } catch { return Media.recordNativeFailure(error, source: .camera) }
    defer { camera.unlockForConfiguration() }
    camera.cancelVideoZoomRamp()
  }

  /// Ends the watch of the focus in flight and numbers the next request, so a hop that started earlier finds itself stale. Session queue only.
  @discardableResult
  private func supersedeFocus() -> UInt64 {
    focusWatch?.invalidate()
    focusWatch = nil
    if let sceneWatch { NotificationCenter.default.removeObserver(sceneWatch) }
    sceneWatch = nil
    focusRequest &+= 1
    return focusRequest
  }

  /// The point is mapped on Main by the first live preview layer, which accounts for the aspect fill crop, the rotation and the mirror. The device is written on the session queue, only if the same device is still bound and no newer request came.
  func focus(id: UInt64, point: PreviewPoint, lock: Bool, done: @escaping @Sendable (Bool) -> Void) {
    queue.async {
      let request = self.supersedeFocus()
      guard let camera = self.camera, let preview = self.previews.values.first(where: { $0.layer != nil }) else { return done(false) }
      DispatchQueue.main.async {
        guard let layer = preview.layer, layer.bounds.width > 0, layer.bounds.height > 0 else { return done(false) }
        let size = layer.bounds.size
        let devicePoint = layer.captureDevicePointConverted(fromLayerPoint: CGPoint(x: CGFloat(point.x) * size.width, y: CGFloat(point.y) * size.height))
        self.queue.async { self.applyFocus(camera, at: devicePoint, lock: lock, request: request, done: done) }
      }
    }
  }

  private func applyFocus(_ camera: AVCaptureDevice, at point: CGPoint, lock: Bool, request: UInt64, done: @escaping @Sendable (Bool) -> Void) {
    guard self.camera === camera, request == focusRequest else { return }
    guard camera.isFocusPointOfInterestSupported else {
      MediaTrace.emit("camera", "focus id=\(request) lock=\(lock) result=refused")
      return done(false)
    }
    do { try camera.lockForConfiguration() } catch {
      Media.recordNativeFailure(error, source: .camera)
      MediaTrace.emit("camera", "focus id=\(request) lock=\(lock) result=refused")
      return done(false)
    }
    focusWatch = camera.observe(\.isAdjustingFocus, options: [.new]) { [weak self] _, change in
      guard change.newValue == false else { return }
      self?.queue.async {
        guard let self, request == self.focusRequest, self.focusWatch != nil else { return }
        self.focusWatch?.invalidate()
        self.focusWatch = nil
        MediaTrace.emit("camera", "focus id=\(request) lock=\(lock) result=done")
        done(true)
      }
    }
    camera.focusPointOfInterest = point
    if camera.isFocusModeSupported(.autoFocus) { camera.focusMode = .autoFocus }
    camera.isSubjectAreaChangeMonitoringEnabled = !lock
    if !lock {
      sceneWatch = NotificationCenter.default.addObserver(forName: AVCaptureDevice.subjectAreaDidChangeNotification, object: camera, queue: nil) { [weak self] _ in
        self?.queue.async {
          guard let self, request == self.focusRequest else { return }
          MediaTrace.emit("camera", "focus id=\(request) lock=\(lock) result=released")
          self.lock.withLock { self.focusReleased }?()
        }
      }
    }
    if camera.isExposurePointOfInterestSupported {
      camera.exposurePointOfInterest = point
      if camera.isExposureModeSupported(.continuousAutoExposure) { camera.exposureMode = .continuousAutoExposure }
    }
    camera.unlockForConfiguration()
  }

  func releaseFocus() {
    queue.async {
      self.supersedeFocus()
      guard let camera = self.camera else { return }
      do { try camera.lockForConfiguration() } catch { return Media.recordNativeFailure(error, source: .camera) }
      defer { camera.unlockForConfiguration() }
      let center = CGPoint(x: 0.5, y: 0.5)
      if camera.isFocusPointOfInterestSupported { camera.focusPointOfInterest = center }
      if camera.isExposurePointOfInterestSupported { camera.exposurePointOfInterest = center }
      if camera.isFocusModeSupported(.continuousAutoFocus) { camera.focusMode = .continuousAutoFocus }
      camera.isSubjectAreaChangeMonitoringEnabled = false
    }
  }

  func setFrameTap(_ tap: (@Sendable (CVPixelBuffer, UInt64) -> Void)?) {
    lock.withLock { self.tap = tap }
    queue.async { self.installFrameOutput() }
  }

  private func installFrameOutput() {
    if lock.withLock({ tap }) == nil {
      guard let output = frameOutput else { return }
      session.beginConfiguration()
      session.removeOutput(output)
      session.commitConfiguration()
      frameOutput = nil
      return
    }
    guard frameOutput == nil, camera != nil else { return }
    let output = AVCaptureVideoDataOutput()
    output.alwaysDiscardsLateVideoFrames = true
    output.setSampleBufferDelegate(self, queue: frames)
    session.beginConfiguration()
    if session.canAddOutput(output) {
      session.addOutput(output)
      frameOutput = output
    }
    session.commitConfiguration()
  }
}

extension AVCaptureBackend: AVCaptureVideoDataOutputSampleBufferDelegate {
  func captureOutput(_ output: AVCaptureOutput, didOutput sampleBuffer: CMSampleBuffer, from connection: AVCaptureConnection) {
    guard let handler = lock.withLock({ tap }), let buffer = CMSampleBufferGetImageBuffer(sampleBuffer) else { return }
    let seconds = CMSampleBufferGetPresentationTimeStamp(sampleBuffer).seconds
    handler(buffer, seconds.isFinite && seconds > 0 ? UInt64(seconds * 1000) : 0)
  }
}

private struct WeakPreview: @unchecked Sendable {
  weak var layer: AVCaptureVideoPreviewLayer?

  init(_ layer: AVCaptureVideoPreviewLayer) {
    self.layer = layer
  }
}

private final class PhotoDelegate: NSObject, AVCapturePhotoCaptureDelegate, @unchecked Sendable {
  private let done: @Sendable (Result<Data, Error>) -> Void

  init(done: @escaping @Sendable (Result<Data, Error>) -> Void) {
    self.done = done
  }

  func photoOutput(_ output: AVCapturePhotoOutput, didFinishProcessingPhoto photo: AVCapturePhoto, error: Error?) {
    if let error { return done(.failure(error)) }
    guard let data = photo.fileDataRepresentation() else {
      return done(.failure(MediaError.Camera(reason: .photoFailed, detail: cameraRefusalText(reason: .photoFailed), recordedMs: nil)))
    }
    done(.success(data))
  }
}

private final class MovieDelegate: NSObject, AVCaptureFileOutputRecordingDelegate, @unchecked Sendable {
  private let onStart: @Sendable () -> Void
  private let onFinish: @Sendable (RecordEnd) -> Void

  init(onStart: @escaping @Sendable () -> Void, onFinish: @escaping @Sendable (RecordEnd) -> Void) {
    self.onStart = onStart
    self.onFinish = onFinish
  }

  func fileOutput(_ output: AVCaptureFileOutput, didStartRecordingTo fileURL: URL, from connections: [AVCaptureConnection]) {
    onStart()
  }

  func fileOutput(_ output: AVCaptureFileOutput, didFinishRecordingTo outputFileURL: URL, from connections: [AVCaptureConnection], error: Error?) {
    onFinish(Self.end(of: error))
  }

  static func end(of error: Error?) -> RecordEnd {
    guard let error else { return .completed }
    let failure = error as NSError
    if failure.code == AVError.maximumDurationReached.rawValue { return .limitReached }
    if failure.userInfo[AVErrorRecordingSuccessfullyFinishedKey] as? Bool == true { return .completed }
    return .failed
  }
}

private extension VideoStabilization {
  var avMode: AVCaptureVideoStabilizationMode {
    switch self {
    case .off: .off
    case .standard: .standard
    case .cinematic: .cinematic
    }
  }

  /// The reverse of `avMode`: any other raw mode is not a measured library mode.
  init?(avMode: AVCaptureVideoStabilizationMode) {
    switch avMode {
    case .off: self = .off
    case .standard: self = .standard
    case .cinematic: self = .cinematic
    default: return nil
    }
  }
}
#endif
