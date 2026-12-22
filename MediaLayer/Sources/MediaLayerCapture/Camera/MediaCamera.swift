#if os(iOS)
import AVFoundation
import Foundation
import ImageIO
import MediaLayer
import MediaLayerUI

private final class CameraBindHolds: @unchecked Sendable {
  private let lock = NSLock()
  private var closed = false
  private var release: CameraServices.Release?
  private var ticket: RecordingTicket?

  func install(_ release: @escaping CameraServices.Release) -> Bool {
    let accepted = lock.withLock {
      guard !closed else { return false }
      self.release = release
      return true
    }
    if !accepted { release() }
    return accepted
  }

  func install(_ ticket: RecordingTicket) -> Bool {
    let accepted = lock.withLock {
      guard !closed else { return false }
      self.ticket = ticket
      return true
    }
    if !accepted { ticket.end() }
    return accepted
  }

  func take() -> (CameraServices.Release?, RecordingTicket?)? {
    lock.withLock {
      guard !closed else { return nil }
      closed = true
      let result = (release, ticket)
      release = nil
      ticket = nil
      return result
    }
  }

  func close() {
    guard let (release, ticket) = take() else { return }
    release?()
    ticket?.end()
  }
}

/// One `startRecording` call: its cancel finds the take it started and the waiter it left, on the camera queue only.
private final class StartGate: @unchecked Sendable {
  var cancelled = false
  var take: UInt64?
}

/// A photo from the camera: an upright JPEG file (the EXIF turn is applied, the mirror only when mirrorFrontPhoto is set for the front lens), its size after the turn and the side it was taken from.
public struct CapturedPhoto: Sendable, Equatable {
  public let url: URL
  public let width: Int
  public let height: Int
  public let lens: CameraLens
}

/// A recorded clip: an mp4 file, its length and its frame as the screen shows it. The file belongs to the app from now on.
public struct CapturedClip: Sendable, Equatable {
  public let url: URL
  public let durationMs: UInt64
  public let frame: ImageSize?
  public let lens: CameraLens
  /// How the take ended: stopped or at the length limit.
  public let end: RecordEnd
}

extension CaptureProfile {
  public static var photo: CaptureProfile { captureProfile(kind: .photo) }
  public static var moment: CaptureProfile { captureProfile(kind: .moment) }
  public static var circle: CaptureProfile { captureProfile(kind: .circle) }
}

extension CameraState {
  public var isReady: Bool { phase == .ready }
  public var isRecording: Bool { phase == .recording }
}

extension CameraFacts {
  /// The zoom stops reachable on the open camera, ascending among 0.5, 1, 2 and 5, computed by core.
  public var zoomStops: [Float] {
    [(0.5, stopHalf), (1, stopOne), (2, stopTwo), (5, stopFive)].filter(\.1).map(\.0)
  }
}

/// The place of a camera: it takes photos and records video with the profile it was made with. The session runs only while a `MediaCameraPreview` of this camera is on screen
/// and the app is in front, so the app never prepares, resumes or closes the camera. A command that does not fit the state is ignored and the state shows the result.
/// A refused permission, a busy camera, a recording that is too short and a refusal of the memory budget are a `MediaError.Camera` with the reason and the text of the core.
public final class MediaCamera: @unchecked Sendable {
  private let profile: CaptureProfile
  var limitMs: UInt64 { profile.maxDurationMs }
  private let services: CameraServices
  private let backend: CaptureBackend
  private let queue = DispatchQueue(label: "com.noma4i.medialayer.camera")
  private let lock = NSLock()
  private var published: CameraState
  private let awake: ScreenAwakeHold
  private var sinks: [UUID: AsyncStream<CameraState>.Continuation] = [:]

  private var run: CaptureRun
  private var demand = 0
  private var foreground = true
  private var engaged = false
  private var epoch = 0
  private var sessionHold: CameraServices.Release?
  private var audioHold: RecordingTicket?
  private var takeTicket: RecordingTicket?
  private var revokedAudio: RecordingTicket?
  private var binding: Task<Void, Never>?
  private var shooting: Task<Void, Never>?
  private var reading: Task<Void, Never>?
  private var ticker: Task<Void, Never>?
  private var recordingURL: URL?
  private var clipInfo: MediaInfo?
  private var ended: Result<CapturedClip, Error>?
  /// How the last take ended, kept from `recordFinished` until the clip of that take is delivered.
  private var finishedEnd = RecordEnd.completed
  private var photoWaiter: CheckedContinuation<CapturedPhoto, Error>?
  private var startWaiter: (gate: StartGate, continuation: CheckedContinuation<Void, Error>)?
  private var kept: [UInt64: CapturedClip] = [:]
  private var closed = false
  private var stopWaiter: CheckedContinuation<CapturedClip, Error>?
  private var signalTokens: [NSObjectProtocol] = []
  private var observers: [UUID: (rate: Double, last: UInt64?, handler: @Sendable (CameraFrame) -> Void)] = [:]

  public convenience init(profile: CaptureProfile, lens: CameraLens = .back) throws {
    try self.init(profile: profile, lens: lens, backend: AVCaptureBackend(), services: .live, screen: .shared)
  }

  init(profile: CaptureProfile, lens: CameraLens, backend: CaptureBackend, services: CameraServices, screen: ScreenAwake = .shared) throws {
    awake = ScreenAwakeHold(kind: .always, awake: screen)
    self.profile = try checkCaptureProfile(profile: profile)
    self.services = services
    self.backend = backend
    run = captureRun(lens: lens)
    published = run.state
    backend.setSink { [weak self] event in self?.post(event) }
    backend.setFocusReleased { [weak self] in self?.post(.releaseFocus) }
    signalTokens = [
      services.center.addObserver(forName: services.signals.background, object: nil, queue: nil) { [weak self] _ in self?.setForeground(false) },
      services.center.addObserver(forName: services.signals.foreground, object: nil, queue: nil) { [weak self] _ in self?.setForeground(true) }
    ]
    services.link()?.onClose { [weak self] in self?.closeFromLayer() }
  }

  deinit {
    signalTokens.forEach(services.center.removeObserver)
    let backend = backend
    backend.setSink { _ in }
    backend.setFocusReleased {}
    backend.setFrameTap(nil)
    let hold = sessionHold
    let ticket = audioHold
    backend.unbind { hold?(); ticket?.end() }
    for task in [binding, shooting, reading, ticker] { task?.cancel() }
    if let url = recordingURL { removeFile(url) }
    kept.values.forEach { removeFile($0.url) }
  }

  public static func isAvailable(_ lens: CameraLens) -> Bool {
    AVCaptureDevice.default(.builtInWideAngleCamera, for: .video, position: lens == .front ? .front : .back) != nil
  }

  /// The state now: readiness, recording and its length, flash, zoom, the side and the last refusal.
  public var state: CameraState { lock.withLock { published } }

  func tickerTask() async -> Task<Void, Never>? {
    await withCheckedContinuation { continuation in
      queue.async { continuation.resume(returning: self.ticker) }
    }
  }

  /// The states as they change. The stream gives the current state at once and ends when the observer stops listening.
  public var states: AsyncStream<CameraState> {
    let id = UUID()
    return AsyncStream(bufferingPolicy: .bufferingNewest(1)) { continuation in
      lock.withLock {
        continuation.yield(published)
        if closed { continuation.finish() } else { sinks[id] = continuation }
      }
      continuation.onTermination = { [weak self] _ in self?.lock.withLock { self?.sinks[id] = nil } }
    }
  }

  public func takePhoto() async throws -> CapturedPhoto {
    try await withCheckedThrowingContinuation { continuation in
      queue.async {
        guard self.photoWaiter == nil else { return continuation.resume(throwing: Self.refusal(.notReady)) }
        self.apply(.photo)
        if self.run.state.shooting { self.photoWaiter = continuation } else { continuation.resume(throwing: Self.refusal(.notReady)) }
      }
    }
  }

  /// Returns after the hardware started the recording. `NotReady` when the camera is not ready or the profile holds no video.
  /// A cancelled call throws `CancellationError` and throws its own take away.
  public func startRecording() async throws {
    if profile.audio { try await ensureAudioTicket() }
    let gate = StartGate()
    do {
      try await withTaskCancellationHandler {
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
          queue.async {
            if gate.cancelled { return continuation.resume(throwing: CancellationError()) }
            guard self.startWaiter == nil else { return continuation.resume(throwing: Self.refusal(.notReady)) }
            if self.profile.audio && self.audioHold == nil { return continuation.resume(throwing: Self.refusal(.notReady)) }
            let wasReady = self.run.state.phase == .ready && (self.profile.mode == .video || (self.profile.mode == .photoVideo && !self.run.state.shooting))
            if wasReady { self.ended = nil }
            self.apply(.start)
            gate.take = self.run.state.take
            if self.run.starting { self.startWaiter = (gate, continuation) } else { continuation.resume(throwing: Self.refusal(wasReady ? self.run.state.fault ?? .notReady : .notReady)) }
          }
        }
      } onCancel: {
        queue.async {
          gate.cancelled = true
          guard let waiter = self.startWaiter, waiter.gate === gate else { return }
          self.startWaiter = nil
          waiter.continuation.resume(throwing: CancellationError())
          if let take = gate.take, self.run.state.take == take, self.run.starting || self.run.started { self.apply(.cancel) }
        }
      }
    } catch {
      await withCheckedContinuation { continuation in
        queue.async {
          if !self.run.started && !self.run.starting {
            if let url = self.recordingURL { self.removeFile(url) }
            self.recordingURL = nil
          }
          continuation.resume()
        }
      }
      throw error
    }
  }

  /// Ends the recording and gives the clip. A recording that is too short or failed, or was thrown away, is a `MediaError.Camera`; a recording that is too short carries its length in `recordedMs`.
  /// After the limit ended the recording, gives the outcome of that recording.
  public func stopRecording() async throws -> CapturedClip {
    try await withCheckedThrowingContinuation { continuation in
      queue.async {
        if let outcome = self.ended {
          self.ended = nil
          if case let .success(clip) = outcome { self.kept = self.kept.filter { $0.value.url != clip.url } }
          return continuation.resume(with: outcome)
        }
        guard self.stopWaiter == nil, self.run.started || self.run.starting else { return continuation.resume(throwing: Self.refusal(.notReady)) }
        self.stopWaiter = continuation
        self.apply(.stop)
      }
    }
  }

  public func clip(take: UInt64) -> CapturedClip? {
    queue.sync {
      guard let clip = kept.removeValue(forKey: take) else { return nil }
      if case let .success(current)? = ended, current.url == clip.url { ended = nil }
      return clip
    }
  }

  /// Throws the recording away and deletes its file.
  public func cancelRecording() {
    post(.cancel)
  }

  public func setLens(_ lens: CameraLens) {
    post(.setLens(lens: lens))
  }

  public func setTorch(_ on: Bool) {
    post(.setTorch(on: on))
  }

  public func setPhotoFlash(_ mode: PhotoFlash) {
    post(.setPhotoFlash(mode: mode))
  }

  public func zoom(by factor: Double) {
    post(.zoomBy(factor: Float(factor)))
  }

  /// Zooms to `factor` in the units of the main lens, over about `rampMs` milliseconds. A newer zoom request, a pinch or the release replaces a ramp. A nonpositive or non-finite factor does nothing.
  public func setZoom(_ factor: Double, rampMs: UInt32 = 0) {
    post(.zoomTo(factor: Float(factor), rampMs: rampMs))
  }

  /// Focuses and meters at `point`, normalized to the visible preview (0...1, origin top left). `lock` holds the focus only when `state.facts.canLockFocus` is true.
  public func focus(at point: PreviewPoint, lock: Bool = false) {
    post(.focus(point: point, lock: lock))
  }

  /// Returns focus and exposure to the continuous mode at the center and clears `state.focus`.
  public func releaseFocus() {
    post(.releaseFocus)
  }

  /// Tells the camera that the white screen of `state.screenFlash` is on screen. Without it the photo is taken after the profile's `screenFlashTimeoutMs`.
  public func screenFlashReady(_ id: UInt64) {
    post(.screenFlashReady(id: id))
  }

  /// Gives the frames of the preview to `handler`, at most `maxPerSecond` a second, for the search of a face. The camera holds no frame output while nobody listens.
  public func observeFrames(maxPerSecond: Double, _ handler: @escaping @Sendable (CameraFrame) -> Void) -> CameraFrameObservation {
    let id = UUID()
    lock.withLock { observers[id] = (maxPerSecond, nil, handler) }
    queue.async { self.installTap() }
    return CameraFrameObservation { [weak self] in
      guard let self else { return }
      self.lock.withLock { self.observers[id] = nil }
      self.queue.async { self.installTap() }
    }
  }

  func attachPreview() {
    queue.async {
      self.demand += 1
      self.awake.set(playing: true)
      self.reconcile()
    }
  }

  func detachPreview() {
    queue.async {
      self.demand = max(0, self.demand - 1)
      self.awake.set(playing: self.demand > 0)
      self.reconcile()
    }
  }

  func registerPreview(_ layer: AVCaptureVideoPreviewLayer) {
    let backend = backend
    queue.async { backend.attachPreviewLayer(layer) }
  }

  func unregisterPreview(_ layer: AVCaptureVideoPreviewLayer) {
    let backend = backend
    queue.async { backend.detachPreviewLayer(layer) }
  }

  private static func refusal(_ reason: CameraRefusal, recordedMs: UInt64? = nil) -> MediaError {
    MediaError.Camera(reason: reason, detail: cameraRefusalText(reason: reason), recordedMs: recordedMs)
  }

  private static func microphoneReason(_ reason: RecordingRefusal) -> CameraRefusal {
    switch reason {
    case .inCall: return .inCall
    case .interrupted: return .interrupted
    case .microphoneSilent: return .microphoneSilent
    case .permissionDenied: return .permissionDenied
    case .microphoneBusy: return .microphoneBusy
    }
  }

  private func post(_ event: CaptureEvent) {
    queue.async { self.apply(event) }
  }

  private func closeFromLayer() {
    queue.sync {
      apply(.layerClosed)
      awake.set(playing: false)
      kept.values.forEach { removeFile($0.url) }
      kept = [:]
      ended = nil
      let sinks = lock.withLock { closed = true; let all = Array(sinks.values); sinks.removeAll(); return all }
      sinks.forEach { $0.finish() }
    }
  }

  private func setForeground(_ value: Bool) {
    queue.async {
      self.foreground = value
      self.reconcile()
    }
  }

  private func reconcile() {
    let wanted = demand > 0 && foreground
    guard wanted != engaged else { return }
    engaged = wanted
    apply(wanted ? .demandOn : .demandOff)
  }

  private func apply(_ event: CaptureEvent) {
    if case let .recordFinished(end) = event {
      finishedEnd = end
      revokedAudio?.end()
      revokedAudio = nil
    }
    let taking = run.starting || run.started
    let before = run.state
    let step = captureStep(run: run, event: event, profile: profile)
    run = step.run
    for action in step.actions { perform(action, before: before) }
    syncTake()
    if taking && !run.starting && !run.started && run.state.phase == .ready { installTap() }
    if run.discard, run.end != nil, reading != nil {
      reading?.cancel()
      reading = nil
      apply(.recordSettled(durationMs: nil))
      return
    }
    publish(run.state)
    settleWaiters()
    syncTicker()
  }

  // The core hears every take of the camera: a voice is busy during it and takes the microphone of the idle preview after it.
  private func syncTake() {
    let recording = run.starting || run.started
    if recording, takeTicket == nil, let ticket = audioHold { takeTicket = ticket; ticket.taking(true) }
    else if !recording, let ticket = takeTicket { takeTicket = nil; ticket.taking(false) }
  }

  private func publish(_ state: CameraState) {
    let sinks: [AsyncStream<CameraState>.Continuation] = lock.withLock {
      guard published != state else { return [] }
      published = state
      return Array(self.sinks.values)
    }
    for sink in sinks { sink.yield(state) }
  }

  private func settleWaiters() {
    if let waiter = startWaiter, run.state.phase == .recording || (!run.starting && !run.started) {
      startWaiter = nil
      if run.state.phase == .recording { waiter.continuation.resume() } else { waiter.continuation.resume(throwing: Self.refusal(run.state.fault ?? .notReady)) }
    }
    if let waiter = photoWaiter, !run.state.shooting {
      photoWaiter = nil
      waiter.resume(with: photoOutcome ?? .failure(Self.refusal(run.state.fault ?? .notReady)))
      photoOutcome = nil
    }
    if let waiter = stopWaiter, let outcome = ended {
      stopWaiter = nil
      ended = nil
      if case let .success(clip) = outcome { kept = kept.filter { $0.value.url != clip.url } }
      waiter.resume(with: outcome)
    }
  }

  private var photoOutcome: Result<CapturedPhoto, Error>?

  private func syncTicker() {
    guard run.state.phase == .recording else {
      ticker?.cancel()
      ticker = nil
      return
    }
    guard ticker == nil else { return }
    let step = captureTickMs()
    ticker = Task { [weak self] in
      while !Task.isCancelled {
        try? await Task.sleep(for: .milliseconds(step))
        guard !Task.isCancelled, let self else { return }
        self.post(.tick(recordedMs: self.backend.recordedMs()))
      }
    }
  }

  private func perform(_ action: CaptureAction, before: CameraState) {
    switch action {
    case let .bind(lens):
      open(lens)
    case let .restart(lens):
      if stopWaiter != nil { ended = .failure(Self.refusal(.interrupted)) }
      teardownHardware()
      open(lens)
    case .unbind:
      epoch += 1
      binding?.cancel()
      shooting?.cancel()
      let ticket = audioHold
      audioHold = nil
      let hold = sessionHold
      sessionHold = nil
      // The memory and the microphone go back only after the hardware stopped, so no new camera is admitted beside a session that still runs.
      teardownHardware { hold?(); ticket?.end() }
      failWaiters()
    case .takePhoto:
      shoot()
    case .beginRecording:
      let url = CaptureFiles.name(.clip, in: services.directory)
      recordingURL = url
      clipInfo = nil
      backend.beginRecording(to: url, profile: profile, lens: run.state.lens, ticket: audioHold) { [weak self] reason in
        self?.post(.revoked(reason: Self.microphoneReason(reason)))
        self?.post(.recordFinished(end: .failed))
      }
    case .endRecording:
      backend.endRecording()
    case .readClip:
      readClip()
    case .deliver:
      deliver()
    case .discard:
      discard()
    case let .setTorch(on):
      do { try backend.setTorch(on) } catch {
        Media.recordNativeFailure(error, source: .camera)
        run.state.torch = before.torch
      }
    case let .setZoom(ratio):
      do { try backend.setZoom(ratio) } catch {
        Media.recordNativeFailure(error, source: .camera)
        run.state.zoom = before.zoom
      }
    case let .rampZoom(ratio, rampMs):
      do { try backend.rampZoom(ratio, rampMs: rampMs) } catch {
        Media.recordNativeFailure(error, source: .camera)
        run.state.zoom = before.zoom
      }
    case let .focus(id, point, lock):
      backend.focus(id: id, point: point, lock: lock) { [weak self] ok in self?.post(.focusDone(id: id, ok: ok)) }
    case .releaseFocus:
      backend.releaseFocus()
    case let .screenFlash(id, timeoutMs):
      let current = epoch
      queue.asyncAfter(deadline: .now() + .milliseconds(Int(timeoutMs))) { [weak self] in
        guard let self, self.epoch == current else { return }
        self.post(.screenFlashTimeout(id: id))
      }
    }
  }

  private func teardownHardware(completion: @escaping @Sendable () -> Void = {}) {
    let revoked = revokedAudio
    revokedAudio = nil
    reading?.cancel()
    reading = nil
    if let url = recordingURL { removeFile(url) }
    recordingURL = nil
    clipInfo = nil
    // The clip of a thrown-away take is gone before any hold goes back: a released hold never sees its file.
    backend.unbind { revoked?.end(); completion() }
  }

  private func audioRevoked(_ reason: RecordingRefusal, ticket: RecordingTicket) {
    queue.async {
      guard self.audioHold === ticket else { return }
      self.audioHold = nil
      if self.run.starting || self.run.started { self.revokedAudio = ticket }
      else { ticket.end() }
      self.apply(.revoked(reason: Self.microphoneReason(reason)))
    }
  }

  private func watch(_ ticket: RecordingTicket) {
    Task { [weak self] in
      for await reason in ticket.revoked { self?.audioRevoked(reason, ticket: ticket) }
    }
  }

  private func ensureAudioTicket() async throws {
    let needed: Bool = try await withCheckedThrowingContinuation { continuation in
      queue.async {
        guard !self.run.starting, !self.run.started else { continuation.resume(throwing: Self.refusal(.notReady)); return }
        if let ticket = self.audioHold, !ticket.isActive { self.audioHold = nil }
        continuation.resume(returning: self.audioHold == nil)
      }
    }
    guard needed else { return }
    guard let link = services.link() else { throw Self.refusal(.notReady) }
    let ticket: RecordingTicket
    switch await link.admit(.video) {
    case let .success(value): ticket = value
    case let .failure(error):
      if let reason = error as? RecordingRefusal { throw Self.refusal(Self.microphoneReason(reason)) }
      throw error
    }
    let accepted = await withCheckedContinuation { continuation in
      queue.async {
        guard self.audioHold == nil, self.engaged else { continuation.resume(returning: false); return }
        self.audioHold = ticket
        self.watch(ticket)
        continuation.resume(returning: true)
      }
    }
    if !accepted { ticket.end(); throw Self.refusal(.notReady) }
  }

  private func failWaiters() {
    let failure = Self.refusal(.notReady)
    if let waiter = photoWaiter { photoWaiter = nil; waiter.resume(throwing: failure) }
    if let waiter = stopWaiter {
      stopWaiter = nil
      waiter.resume(throwing: Self.refusal(.interrupted))
    }
  }

  private func open(_ lens: CameraLens) {
    epoch += 1
    let current = epoch
    let needsHold = sessionHold == nil
    let needsAudio = profile.audio && profile.mode != .photoVideo && audioHold == nil
    binding?.cancel()
    let holds = CameraBindHolds()
    binding = Task { [services, profile, holds] in
      await withTaskCancellationHandler {
        await self.bindHolds(services: services, profile: profile, lens: lens, current: current, needsHold: needsHold, needsAudio: needsAudio, holds: holds)
      } onCancel: { holds.close() }
    }
  }

  private func bindHolds(services: CameraServices, profile: CaptureProfile, lens: CameraLens, current: Int, needsHold: Bool, needsAudio: Bool, holds: CameraBindHolds) async {
    defer { holds.close() }
    if needsHold {
      do {
        let release = try await services.admitSession(captureCost(profile: profile))
        guard holds.install(release) else { return }
      } catch {
        let reason = Self.reservationReason(error)
        queue.async { if self.epoch == current { self.apply(.refuse(reason: reason)) } }
        return
      }
    }
    if needsAudio {
      guard let link = services.link() else {
        queue.async { if self.epoch == current { self.apply(.refuse(reason: .notReady)) } }
        return
      }
      switch await link.admit(.video) {
      case let .success(ticket): guard holds.install(ticket) else { return }
      case let .failure(error):
        let reason = (error as? RecordingRefusal).map(Self.microphoneReason) ?? .notReady
        queue.async { if self.epoch == current { self.apply(.refuse(reason: reason)) } }
        return
      }
    }
    await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
      queue.async {
        defer { continuation.resume() }
        guard self.epoch == current, let (release, session) = holds.take() else { return }
        if let release { self.sessionHold = release }
        if let session { self.audioHold = session; self.watch(session) }
        self.backend.bind(lens: lens, profile: self.profile)
        self.installTap()
      }
    }
  }

  private func shoot() {
    let current = epoch
    let flash = run.state.photoFlash
    let lens = run.state.lens
    let sizeBytes = backend.photoSize.flatMap { shotCost(width: $0.width, height: $0.height) } ?? captureCost(profile: profile)
    shooting = Task { [services, profile, backend] in
      func finish(_ outcome: Result<CapturedPhoto, Error>) {
        self.queue.async {
          guard self.epoch == current else {
            if case let .success(photo) = outcome { NativeFailures.removeFile(photo.url) }
            return
          }
          self.photoOutcome = outcome
          self.apply(.photoDone(ok: (try? outcome.get()) != nil))
        }
      }
      let hold: CameraServices.Release
      do {
        hold = try await services.admitShot(sizeBytes)
      } catch {
        return finish(.failure(Self.refusal(Self.reservationReason(error))))
      }
      let file = CaptureFiles.name(.photo, in: services.directory)
      let raw = file.deletingPathExtension().appendingPathExtension("raw")
      defer { NativeFailures.removeFile(raw) }
      do {
        let data = try await backend.takePhoto(flash: flash, profile: profile)
        try data.write(to: raw, options: .atomic)
        hold()
        let quality = Double(profile.photoQuality) / 100
        var sized: URL?
        if let target = profile.photoSize { sized = try await services.presetPhoto(raw, target, quality, services.admitShot) }
        let made: URL
        if let sized { made = sized } else { made = try await services.upright(raw, quality) }
        NativeFailures.removeFile(raw)
        if lens == .front && profile.mirrorFrontPhoto {
          do { try await services.mirrorPhoto(made, Double(profile.photoQuality) / 100) } catch { NativeFailures.removeFile(made); throw error }
        }
        try FileManager.default.moveItem(at: made, to: file)
        let size = Self.pixelSize(of: file)
        finish(.success(CapturedPhoto(url: file, width: size.width, height: size.height, lens: lens)))
      } catch {
        hold()
        NativeFailures.removeFile(file)
        if !(error is CancellationError) { Media.recordNativeFailure(error, source: .camera) }
        finish(.failure(Self.refusal(.photoFailed)))
      }
    }
  }

  /// A refused reservation tells its cause: a closed layer is not ready, an overloaded one is memory, anything else is a native failure that is recorded.
  static func reservationReason(_ error: Error) -> CameraRefusal {
    switch error as? MediaError {
    case .Closed?: return .notReady
    case .Overloaded?: return .memory
    default:
      if !(error is CancellationError) { Media.recordNativeFailure(error, source: .camera) }
      return .notReady
    }
  }

  private static func pixelSize(of file: URL) -> (width: Int, height: Int) {
    guard let source = CGImageSourceCreateWithURL(file as CFURL, nil),
          let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
          let width = properties[kCGImagePropertyPixelWidth] as? Int,
          let height = properties[kCGImagePropertyPixelHeight] as? Int
    else { return (0, 0) }
    return (width, height)
  }

  private func readClip() {
    guard let url = recordingURL else { return }
    reading?.cancel()
    let mirror = run.takeLens == .front && profile.mirrorFrontVideo
    let square = profile.outputCrop == .square
    let outputSize = profile.outputSize
    let preset = profile.videoSize
    let checkSound = profile.audio
    reading = Task { [services] in
      let outcome: (silent: Bool, info: MediaInfo?)
      do {
        if checkSound, !(try await services.takeHeard(url)) {
          outcome = (true, nil)
        } else {
          try await services.uprightTake(url, mirror, square, outputSize, preset)
          outcome = (false, try await services.clipInfo(url))
        }
      } catch {
        if !(error is CancellationError) { Media.recordNativeFailure(error, source: .camera) }
        outcome = (false, nil)
      }
      let (silent, info) = outcome
      guard !Task.isCancelled else { return }
      self.queue.async {
        guard self.recordingURL == url else { return }
        if silent {
          guard !self.run.discard else { return }
          self.reading = nil
          self.apply(.revoked(reason: .microphoneSilent))
          self.apply(.recordSettled(durationMs: nil))
          return
        }
        self.reading = nil
        self.clipInfo = info
        self.apply(.recordSettled(durationMs: info?.durationMs))
      }
    }
  }

  private func deliver() {
    guard let url = recordingURL, let info = clipInfo, let length = info.durationMs else {
      discard()
      return
    }
    recordingURL = nil
    clipInfo = nil
    let clip = CapturedClip(url: url, durationMs: length, frame: info.frame, lens: run.takeLens, end: finishedEnd)
    if let take = run.state.take { kept[take] = clip }
    ended = .success(clip)
  }

  private func discard() {
    reading?.cancel()
    reading = nil
    if let url = recordingURL { removeFile(url) }
    recordingURL = nil
    clipInfo = nil
    ended = .failure(Self.refusal(run.state.fault ?? .notReady, recordedMs: run.state.refusedMs))
  }

  private func removeFile(_ url: URL) {
    NativeFailures.removeFile(url)
  }

  private func installTap() {
    guard !run.starting && !run.started else { return }
    guard !lock.withLock({ observers.isEmpty }) else {
      backend.setFrameTap(nil)
      return
    }
    backend.setFrameTap { [weak self] buffer, millis in self?.deliver(buffer, at: millis) }
  }

  private func deliver(_ buffer: CVPixelBuffer, at millis: UInt64) {
    let (lens, targets): (CameraLens, [@Sendable (CameraFrame) -> Void]) = lock.withLock {
      var passing: [@Sendable (CameraFrame) -> Void] = []
      for (id, entry) in observers where frameGate(lastMs: entry.last, nowMs: millis, perSecond: entry.rate) {
        observers[id]?.last = millis
        passing.append(entry.handler)
      }
      return (published.lens, passing)
    }
    let orientation = tapOrientation(lens: lens)
    let frame = CameraFrame(pixelBuffer: buffer, orientation: orientation, lens: lens)
    for handler in targets { handler(frame) }
  }
}

/// How a frame of the tap is turned against an upright picture: the buffer is as the platform delivers it, the sensor orientation of the lens (a front lens is also a selfie view).
func tapOrientation(lens: CameraLens) -> CGImagePropertyOrientation {
  lens == .front ? .leftMirrored : .right
}
#endif
