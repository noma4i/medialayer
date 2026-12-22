import AVFoundation
import MediaLayer
@testable import MediaLayerCapture
@testable import MediaLayerProbe
@testable import MediaLayerUI
import UIKit
import XCTest

/// Every check runs on the phone with the real camera and microphone, through the public API the app uses. The only seam is `MediaTrace.observer`, which reads the library's own trace lines.
final class ProbeTests: XCTestCase {
  private static let lock = NSLock()
  /// One folder per run: scripts/check_device_ios.sh passes PROBE_RUN, so a relaunch of the app after a failed test keeps the clips, probe.log and trace.log of the earlier tests.
  private static let folder: URL = {
    let run = ProcessInfo.processInfo.environment["PROBE_RUN"] ?? "manual"
    let url = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0].appendingPathComponent("probe").appendingPathComponent(run)
    try? FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
    return url
  }()

  override class func setUp() {
    MediaTrace.observer = { line in
      lock.withLock {
        let file = folder.appendingPathComponent("trace.log")
        if let handle = try? FileHandle(forWritingTo: file) {
          _ = try? handle.seekToEnd(); handle.write(Data((line + "\n").utf8)); try? handle.close()
        } else {
          try? Data((line + "\n").utf8).write(to: file)
        }
      }
    }
  }

  override func setUp() { continueAfterFailure = false }

  private static var collected: [String] {
    lock.withLock { ((try? String(contentsOf: folder.appendingPathComponent("trace.log"), encoding: .utf8)) ?? "").split(separator: "\n").map(String.init) }
  }

  private static var takeCount: Int {
    ((try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? []).filter { $0.hasPrefix("take_") && $0.hasSuffix(".mp4") }.count
  }

  private func probe(_ name: String, _ values: [(String, Any)]) {
    let text = "PROBE \(name) " + values.map { "\($0.0)=\($0.1)" }.joined(separator: " ")
    print(text)
    if let handle = try? FileHandle(forWritingTo: Self.folder.appendingPathComponent("probe.log")) {
      _ = try? handle.seekToEnd(); handle.write(Data((text + "\n").utf8)); try? handle.close()
    } else {
      try? Data((text + "\n").utf8).write(to: Self.folder.appendingPathComponent("probe.log"))
    }
    Task { @MainActor in ProbeScreen.shared.report += "\n" + text }
  }

  private struct NotGranted: Error, CustomStringConvertible {
    let description = "permission missing: run the ProbeGrants scheme (GrantTests/testGrants) first"
  }

  /// Hosted tests never raise a prompt: a missing grant stops the test here.
  private func permissions(_ types: [AVMediaType] = [.video, .audio]) throws {
    for type in types where AVCaptureDevice.authorizationStatus(for: type) != .authorized { throw NotGranted() }
  }

  /// Opens a camera on the probe screen and waits for READY. Returns the camera and the wait in ms.
  @MainActor private func open(_ profile: CaptureProfile, _ lens: CameraLens) async throws -> (MediaCamera, Int) {
    try permissions()
    _ = try await ProbeApp.opening.value
    let camera = try MediaCamera(profile: profile, lens: lens)
    let started = Date()
    ProbeScreen.shared.camera = camera
    while !camera.state.isReady {
      if camera.state.phase == .failed || Date().timeIntervalSince(started) > 30 { XCTFail("camera not ready: \(camera.state)"); break }
      try await Task.sleep(nanoseconds: 20_000_000)
    }
    return (camera, Int(Date().timeIntervalSince(started) * 1000))
  }

  @MainActor private func close(_ camera: MediaCamera) async throws {
    ProbeScreen.shared.camera = nil
    try await Task.sleep(nanoseconds: 700_000_000)
    _ = camera
  }

  private struct Facts { var size = CGSize.zero; var decoded = CGSize.zero; var identity = false; var audioTracks = 0; var videoSeconds = 0.0; var audioSeconds = 0.0 }

  private func facts(of url: URL) async throws -> Facts {
    let asset = AVURLAsset(url: url)
    var facts = Facts()
    if let video = try await asset.loadTracks(withMediaType: .video).first {
      let transform = try await video.load(.preferredTransform)
      let shown = try await video.load(.naturalSize).applying(transform)
      facts.size = CGSize(width: abs(shown.width), height: abs(shown.height))
      facts.identity = transform == .identity
      facts.videoSeconds = try await video.load(.timeRange).duration.seconds
    }
    let audio = try await asset.loadTracks(withMediaType: .audio)
    facts.audioTracks = audio.count
    if let first = audio.first { facts.audioSeconds = try await first.load(.timeRange).duration.seconds }
    let generator = AVAssetImageGenerator(asset: asset)
    generator.appliesPreferredTrackTransform = true
    let image = try await generator.image(at: .zero).image
    facts.decoded = CGSize(width: image.width, height: image.height)
    try UIImage(cgImage: image).pngData()?.write(to: Self.folder.appendingPathComponent(url.deletingPathExtension().lastPathComponent + ".png"))
    return facts
  }

  @MainActor private func take(_ name: String, profile: CaptureProfile, lens: CameraLens, seconds: Double, square: Bool = false) async throws {
    let (camera, _) = try await open(profile, lens)
    try await camera.startRecording()
    // A long take waits in segments of at most 20 s on a monotonic deadline; the measured recordedMs is printed only when it grew, so the run shows real progress.
    let deadline = ContinuousClock.now + .seconds(seconds)
    var lastRecordedMs: UInt64 = 0
    while ContinuousClock.now < deadline {
      try await Task.sleep(for: min(.seconds(20), deadline - ContinuousClock.now))
      let recordedMs = camera.state.recordedMs
      if seconds > 20, recordedMs > lastRecordedMs { lastRecordedMs = recordedMs; probe(name, [("recordedMs", recordedMs)]) }
    }
    let stopped = Date()
    let clip = try await camera.stopRecording()
    let stopToClipMs = Int(Date().timeIntervalSince(stopped) * 1000)
    let kept = Self.folder.appendingPathComponent("\(name).mp4")
    try? FileManager.default.removeItem(at: kept)
    try FileManager.default.copyItem(at: clip.url, to: kept)
    let facts = try await facts(of: kept)
    probe(name, [("stopToClipMs", stopToClipMs), ("uprightMs", stopToClipMs), ("size", "\(Int(facts.size.width))x\(Int(facts.size.height))"), ("identity", facts.identity), ("audioTracks", facts.audioTracks),
                 ("videoS", String(format: "%.2f", facts.videoSeconds)), ("audioS", String(format: "%.2f", facts.audioSeconds)), ("clipMs", clip.durationMs),
                 ("decoded", "\(Int(facts.decoded.width))x\(Int(facts.decoded.height))"), ("frame", String(describing: clip.frame))])
    try await close(camera)
    if square {
      XCTAssertEqual(facts.decoded, CGSize(width: 480, height: 480), "the decoded first image is 480x480")
      XCTAssertEqual(facts.size, CGSize(width: 480, height: 480), "the displayed size is 480x480")
      XCTAssertEqual(clip.frame, ImageSize(width: 480, height: 480), "clip.frame is 480x480")
      XCTAssertTrue(facts.identity, "the delivered square take has an identity matrix")
    }
    // Only a mirrored front take is re-encoded, so only it has an identity matrix and upright pixels; the other takes keep their rotation tag.
    if lens == .front && profile.mirrorFrontVideo && !square {
      XCTAssertTrue(facts.identity, "the delivered mirrored take has an identity matrix")
      XCTAssertGreaterThan(facts.size.height, facts.size.width)
    }
    XCTAssertLessThanOrEqual(stopToClipMs, 1500)
    XCTAssertEqual(facts.audioTracks, 1)
    XCTAssertEqual(facts.videoSeconds, seconds, accuracy: seconds == 5 ? 0.7 : 1.0)
    XCTAssertEqual(facts.audioSeconds, seconds, accuracy: seconds == 5 ? 0.7 : 1.0)
    XCTAssertLessThanOrEqual(abs(facts.audioSeconds - facts.videoSeconds), 0.15)
  }

  @MainActor func test1_open() async throws {
    let (camera, readyMs) = try await open(.circle, .front)
    _ = try await ProbeApp.opening.value
    probe("open", [("layerOpenMs", ProbeApp.openMs), ("readyMs", readyMs)])
    try await close(camera)
    XCTAssertLessThanOrEqual(readyMs, 5000)
  }

  @MainActor func test2_takeFront5s() async throws { try await take("take_front_5s", profile: .circle, lens: .front, seconds: 5) }
  @MainActor func test3_takeFront5sAgain() async throws { try await take("take_front_5s_b", profile: .circle, lens: .front, seconds: 5) }
  @MainActor func test4_takeBack5s() async throws { try await take("take_back_5s", profile: .moment, lens: .back, seconds: 5) }
  @MainActor func test5_takeFront5sAfterMoment() async throws { try await take("take_front_5s_after_moment", profile: .circle, lens: .front, seconds: 5) }
  @MainActor func test6_takeMomentFront5s() async throws { try await take("take_moment_front_5s", profile: .moment, lens: .front, seconds: 5) }
  @MainActor func test7_takeFrontMirrored5s() async throws {
    var profile = CaptureProfile.circle
    profile.mirrorFrontVideo = true
    try await take("take_front_mirrored_5s", profile: profile, lens: .front, seconds: 5)
  }
  /// 480 square circle take with audio, through the public profile: front is mirrored, back is not.
  private func squareProfile(mirrorFront: Bool) -> CaptureProfile {
    var profile = CaptureProfile.circle
    profile.mirrorFrontVideo = mirrorFront
    profile.outputCrop = .square
    profile.outputSize = PixelSize(width: 480, height: 480)
    return profile
  }

  @MainActor func testSquareFront() async throws { try await take("take_square_front_5s", profile: squareProfile(mirrorFront: true), lens: .front, seconds: 5, square: true) }
  @MainActor func testSquareBack() async throws { try await take("take_square_back_5s", profile: squareProfile(mirrorFront: false), lens: .back, seconds: 5, square: true) }

  private struct PCMLevel { var samples = 0; var peak = 0; var rms = 0.0 }

  /// Reads the first audio track as signed 16-bit interleaved linear PCM in 64 KiB pieces, so memory stays bounded. Call it off the main thread.
  private static func pcmLevel(of url: URL) throws -> PCMLevel {
    let asset = AVURLAsset(url: url)
    guard let track = asset.tracks(withMediaType: .audio).first else { throw ReturnProbeError.noAudioTrack }
    let reader = try AVAssetReader(asset: asset)
    let output = AVAssetReaderTrackOutput(track: track, outputSettings: [
      AVFormatIDKey: kAudioFormatLinearPCM, AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false,
      AVLinearPCMIsBigEndianKey: false, AVLinearPCMIsNonInterleaved: false,
    ])
    guard reader.canAdd(output) else { throw ReturnProbeError.noAudioTrack }
    reader.add(output)
    guard reader.startReading() else { throw reader.error ?? ReturnProbeError.noAudioTrack }
    var level = PCMLevel()
    var squares = 0.0
    var piece = [Int16](repeating: 0, count: 32_768)
    while let buffer = output.copyNextSampleBuffer() {
      guard let block = CMSampleBufferGetDataBuffer(buffer) else { throw ReturnProbeError.noAudioTrack }
      let length = CMBlockBufferGetDataLength(block)
      var offset = 0
      while offset < length {
        let count = min(piece.count * 2, length - offset) & ~1
        if count == 0 { break }
        let status = piece.withUnsafeMutableBytes { CMBlockBufferCopyDataBytes(block, atOffset: offset, dataLength: count, destination: $0.baseAddress!) }
        guard status == kCMBlockBufferNoErr else { throw ReturnProbeError.noAudioTrack }
        for index in 0..<(count / 2) {
          let value = Int(piece[index])
          level.peak = max(level.peak, abs(value))
          squares += Double(value * value)
        }
        level.samples += count / 2
        offset += count
      }
    }
    guard reader.status == .completed, level.samples > 0 else { throw reader.error ?? ReturnProbeError.noAudioTrack }
    level.rms = (squares / Double(level.samples)).squareRoot() / 32768
    return level
  }

  /// Order gate for the return probe: the active event counts only after a background event, and each event fires once.
  @MainActor private final class ReturnGate {
    private var backgrounded = false
    private var activated = false
    private let onBackground: () -> Void
    private let onActive: () -> Void
    init(onBackground: @escaping () -> Void, onActive: @escaping () -> Void) { self.onBackground = onBackground; self.onActive = onActive }
    func enteredBackground() {
      guard !backgrounded else { return }
      backgrounded = true
      onBackground()
    }
    func becameActive() {
      guard backgrounded, !activated else { return }
      activated = true
      onActive()
    }
  }

  /// A take of 4 s on the open camera. Reports duration, size, audio track count and PCM level, then deletes the delivered file. A failure is reported with its error codes and fails the test.
  /// `requireAudio` demands decoded PCM samples and a nonzero peak, checked before the clip is removed.
  @MainActor private func returnTake(_ name: String, _ camera: MediaCamera, requireAudio: Bool = false) async throws {
    do {
      try await camera.startRecording()
      try await Task.sleep(nanoseconds: 4_000_000_000)
      let clip = try await camera.stopRecording()
      defer { try? FileManager.default.removeItem(at: clip.url) }
      let asset = AVURLAsset(url: clip.url)
      let seconds = try await asset.load(.duration).seconds
      let audioTracks = try await asset.loadTracks(withMediaType: .audio).count
      let bytes = (try? FileManager.default.attributesOfItem(atPath: clip.url.path)[.size] as? Int) ?? 0
      let clipURL = clip.url
      let pcm = await Task.detached { try? Self.pcmLevel(of: clipURL) }.value
      let level: [(String, Any)] = pcm.map { [("pcmSamples", $0.samples), ("pcmPeak", $0.peak), ("pcmRms", String(format: "%.5f", $0.rms))] } ?? [("pcm", "unavailable")]
      probe(name, [("durationS", String(format: "%.2f", seconds)), ("clipMs", clip.durationMs), ("bytes", bytes), ("audioTracks", audioTracks), ("frame", String(describing: clip.frame))] + level)
      XCTAssertGreaterThan(seconds, 0)
      XCTAssertGreaterThan(audioTracks, 0)
      if requireAudio {
        XCTAssertGreaterThan(pcm?.samples ?? 0, 0, "the take has decoded PCM samples")
        XCTAssertGreaterThan(pcm?.peak ?? 0, 0, "the take has nonzero audio")
      }
    } catch {
      let nsError = error as NSError
      let underlying = (nsError.userInfo[NSUnderlyingErrorKey] as? NSError).map { "\($0.domain)#\($0.code)" } ?? "none"
      probe(name + "_failed", [("error", "\(nsError.domain)#\(nsError.code)"), ("underlying", underlying)])
      throw error
    }
  }

  private enum ReturnProbeError: Error { case notReturned, notReady, noAudioTrack }

  /// Home and return of the app, driven from outside: the mirrored front take must work again on the same mounted camera.
  /// `controlTake` records a take before Home. `settleSeconds` is the wait after the camera is ready again.
  @MainActor private func frontMirrorAfterReturn(controlTake: Bool, minTakeMs: UInt64?, settleSeconds: Double) async throws {
    var profile = CaptureProfile.circle
    profile.mirrorFrontVideo = true
    if let minTakeMs { profile.minTakeMs = minTakeMs }
    let (camera, _) = try await open(profile, .front)
    var observers: [NSObjectProtocol] = []
    defer { observers.forEach { NotificationCenter.default.removeObserver($0) } }
    do {
      if controlTake { try await returnTake("return_control", camera) }
      let background = expectation(description: "didEnterBackground")
      let active = expectation(description: "didBecomeActive")
      let gate = ReturnGate(onBackground: { background.fulfill() }, onActive: { active.fulfill() })
      observers.append(NotificationCenter.default.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { _ in MainActor.assumeIsolated { gate.enteredBackground() } })
      observers.append(NotificationCenter.default.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { _ in MainActor.assumeIsolated { gate.becameActive() } })
      probe("await_home", [("timeoutS", 75)])
      let outcome = await XCTWaiter().fulfillment(of: [background, active], timeout: 75, enforceOrder: true)
      probe("returned", [("outcome", outcome.rawValue)])
      guard outcome == .completed else { throw ReturnProbeError.notReturned }
      let started = Date()
      while !camera.state.isReady {
        if camera.state.phase == .failed || Date().timeIntervalSince(started) > 30 { throw ReturnProbeError.notReady }
        try await Task.sleep(nanoseconds: 20_000_000)
      }
      try await Task.sleep(nanoseconds: UInt64(settleSeconds * 1_000_000_000))
      try await returnTake("return_after", camera)
    } catch {
      try? await close(camera)
      throw error
    }
    try await close(camera)
  }

  @MainActor func testD_frontMirrorAfterReturn() async throws {
    try XCTSkipUnless(ProcessInfo.processInfo.environment["PROBE_RETURN"] == "1")
    try await frontMirrorAfterReturn(controlTake: true, minTakeMs: nil, settleSeconds: 2)
  }

  /// First take on the newly opened camera comes after Home: no take before it, minTakeMs 500 as in YUPI, 3.5 s wait after return.
  @MainActor func testE_firstFrontMirrorAfterReturn() async throws {
    try XCTSkipUnless(ProcessInfo.processInfo.environment["PROBE_RETURN"] == "1")
    try await frontMirrorAfterReturn(controlTake: false, minTakeMs: 500, settleSeconds: 3.5)
  }

  /// An external caller deactivates the shared audio session on Main after the camera is ready and before the first take (TimTam diag3). No Home step.
  @MainActor func testG_externalAudioDeactivationBeforeFirstTake() async throws {
    try XCTSkipUnless(ProcessInfo.processInfo.environment["PROBE_FOREIGN"] == "1")
    var profile = CaptureProfile.circle
    profile.mirrorFrontVideo = true
    profile.minTakeMs = 500
    let (camera, _) = try await open(profile, .front)
    do {
      try await externalDeactivationStimulus()
      try await returnTake("foreign_after", camera, requireAudio: true)
    } catch {
      try? await close(camera)
      throw error
    }
    try await close(camera)
  }

  /// Shared by G and H: waits for an active app, deactivates the shared audio session as an external caller, then waits 3.5 s.
  @MainActor private func externalDeactivationStimulus() async throws {
    let started = Date()
    while UIApplication.shared.applicationState != .active {
      if Date().timeIntervalSince(started) > 30 { throw ReturnProbeError.notReady }
      try await Task.sleep(nanoseconds: 20_000_000)
    }
    try await Task.sleep(nanoseconds: 200_000_000)
    do {
      try AVAudioSession.sharedInstance().setActive(false, options: [.notifyOthersOnDeactivation])
      probe("external_deactivate", [("status", "ok")])
    } catch {
      let nsError = error as NSError
      probe("external_deactivate", [("status", "failed"), ("domain", nsError.domain), ("code", nsError.code)])
      guard AVAudioSession.ErrorCode(rawValue: nsError.code) == .isBusy else { throw error }
    }
    try await Task.sleep(nanoseconds: 3_500_000_000)
  }

  /// Same stimulus and profile as G. The first take may be refused with `microphoneSilent` but must never deliver silence. A fresh camera then records with audio and no further deactivation.
  @MainActor func testH_refuseSilentThenReopen() async throws {
    try XCTSkipUnless(ProcessInfo.processInfo.environment["PROBE_REOPEN"] == "1")
    var profile = CaptureProfile.circle
    profile.mirrorFrontVideo = true
    profile.minTakeMs = 500
    let (camera, _) = try await open(profile, .front)
    do {
      try await externalDeactivationStimulus()
      do {
        try await returnTake("reopen_first", camera, requireAudio: true)
      } catch MediaError.Camera(.microphoneSilent, _, _) {
        probe("foreign_refused", [("reason", "microphoneSilent")])
      }
    } catch {
      try? await close(camera)
      throw error
    }
    try await close(camera)
    let (fresh, _) = try await open(profile, .front)
    do {
      try await returnTake("reopened", fresh, requireAudio: true)
    } catch {
      try? await close(fresh)
      throw error
    }
    try await close(fresh)
  }

  /// Activation before Home is ignored, repeats are ignored: exactly one background and one active, in that order.
  @MainActor func testF_returnGateOrder() {
    var events: [String] = []
    let gate = ReturnGate(onBackground: { events.append("background") }, onActive: { events.append("active") })
    gate.becameActive()
    gate.enteredBackground()
    gate.enteredBackground()
    gate.becameActive()
    gate.becameActive()
    XCTAssertEqual(events, ["background", "active"])
  }

  @MainActor func testA_takeFront15s() async throws { try await take("take_front_15s", profile: .circle, lens: .front, seconds: 15) }

  @MainActor func testB_takeFront60s() async throws { try await take("take_front_60s", profile: .circle, lens: .front, seconds: 60) }

  /// A running session must not hiccup when a take starts: the largest gap between frames around the start stays far under 100 ms.
  @MainActor private func startContinuity(_ name: String, profile: CaptureProfile, lens: CameraLens) async throws {
    let (camera, _) = try await open(profile, lens)
    let times = NSMutableArray()
    let guardLock = NSLock()
    let observation = camera.observeFrames(maxPerSecond: 120) { _ in
      let now = CACurrentMediaTime()
      guardLock.lock(); times.add(now); guardLock.unlock()
    }
    try await Task.sleep(nanoseconds: 1_000_000_000)
    let t0 = CACurrentMediaTime()
    try await camera.startRecording()
    try await Task.sleep(nanoseconds: 2_000_000_000)
    _ = try await camera.stopRecording()
    observation.cancel()
    guardLock.lock()
    let stamps = (times as? [Double] ?? []).filter { $0 >= t0 - 0.5 && $0 <= t0 + 1.5 }
    guardLock.unlock()
    var maxGapMs = 0.0
    for index in stamps.indices.dropFirst() { maxGapMs = max(maxGapMs, (stamps[index] - stamps[index - 1]) * 1000) }
    probe(name, [("maxGapMs", String(format: "%.1f", maxGapMs)), ("frames", stamps.count)])
    try await close(camera)
    XCTAssertLessThan(maxGapMs, 100)
  }

  @MainActor func testC_startContinuity() async throws {
    try await startContinuity("start_front_circle", profile: .circle, lens: .front)
    try await startContinuity("start_back_moment", profile: .moment, lens: .back)
  }

  func test8_noRefusals() {
    let refused = Self.collected.filter { $0.contains(" camera refuse ") }
    for line in refused { print("PROBE refused \(line)") }
    XCTAssertTrue(refused.isEmpty, "a take was refused")
  }

  @MainActor func test9_voice5s() async throws {
    try permissions([.audio])
    _ = try await ProbeApp.opening.value
    let recorder = MediaVoiceRecorder()
    let file = Self.folder.appendingPathComponent("voice_5s.m4a")
    try? FileManager.default.removeItem(at: file)
    try await recorder.start(to: file)
    try await Task.sleep(nanoseconds: 5_000_000_000)
    let recording = try await recorder.stop()
    let asset = AVURLAsset(url: recording.url)
    let seconds = try await asset.load(.duration).seconds
    let tracks = try await asset.loadTracks(withMediaType: .audio).count
    probe("voice_5s", [("durationS", String(format: "%.2f", seconds)), ("audioTracks", tracks), ("durationMs", recording.durationMs)])
    XCTAssertTrue(FileManager.default.fileExists(atPath: recording.url.path))
    XCTAssertEqual(seconds, 5, accuracy: 0.7)
    XCTAssertEqual(tracks, 1)
    try? FileManager.default.copyItem(at: recording.url, to: file)
  }

  /// The Moment API profile: photo and movie on one preview, the ultra-wide set on the back lens.
  private func momentProfile(screenFlash: Bool = false) -> CaptureProfile {
    var profile = CaptureProfile.moment
    profile.mode = .photoVideo
    profile.photoSize = PixelSize(width: 1080, height: 1920)
    profile.maxDurationMs = 60_000
    profile.minTakeMs = 0
    profile.ultraWide = true
    profile.screenFlashEnabled = screenFlash
    return profile
  }

  /// Opens the camera, runs `body` and closes it on every path, also on a thrown error or a cancelled test.
  @MainActor private func withCamera(_ profile: CaptureProfile, _ lens: CameraLens, _ body: (MediaCamera) async throws -> Void) async throws {
    let (camera, _) = try await open(profile, lens)
    defer { ProbeScreen.shared.camera = nil }
    do {
      try await body(camera)
    } catch {
      try? await close(camera)
      throw error
    }
    try await close(camera)
  }

  /// Polls every 20 ms until `condition` holds. Returns the wait in ms, or nil after `seconds`.
  @MainActor private func waitMs(_ seconds: Double, _ condition: () -> Bool) async throws -> Int? {
    let started = Date()
    while !condition() {
      if Date().timeIntervalSince(started) > seconds { return nil }
      try await Task.sleep(nanoseconds: 20_000_000)
    }
    return Int(Date().timeIntervalSince(started) * 1000)
  }

  /// Copies a delivered file into the run folder like `take()` does.
  private func keep(_ url: URL, as name: String) throws -> URL {
    let kept = Self.folder.appendingPathComponent(name)
    try? FileManager.default.removeItem(at: kept)
    try FileManager.default.copyItem(at: url, to: kept)
    return kept
  }

  /// Opens a photo-and-movie camera: its facts at READY, a photo, a 3 s movie, a photo again, all on the same READY back camera.
  @MainActor func testM1_photoVideoFactsPhotoMoviePhoto() async throws {
    try await withCamera(momentProfile(), .back) { camera in
      let facts = try XCTUnwrap(camera.state.facts)
      probe("m1_facts", [("zoomStops", facts.zoomStops), ("hasTorch", facts.hasTorch), ("hasPhotoFlash", facts.hasPhotoFlash), ("canLockFocus", facts.canLockFocus),
                         ("hasUltraWide", facts.hasUltraWide), ("centerStageSupported", facts.centerStageSupported), ("centerStageActive", String(describing: facts.centerStageActive)),
                         ("stabilization", String(describing: facts.stabilization)), ("videoSize", String(describing: facts.videoSize)), ("photoSize", String(describing: facts.photoSize)),
                         ("visibleShortSpan", String(describing: facts.visibleShortSpan)), ("zoomMin", camera.state.zoomMin), ("zoomMax", camera.state.zoomMax)])
      let first = try await camera.takePhoto()
      let firstFile = try keep(first.url, as: "m1_photo_1.jpg")
      probe("m1_photo_1", [("size", "\(first.width)x\(first.height)"), ("lens", String(describing: first.lens))])
      XCTAssertTrue(FileManager.default.fileExists(atPath: firstFile.path))
      XCTAssertEqual(first.width, 1080, "the photo is the preset size")
      XCTAssertEqual(first.height, 1920, "the photo is the preset size")
      try await camera.startRecording()
      try await Task.sleep(nanoseconds: 3_000_000_000)
      let clip = try await camera.stopRecording()
      let movie = try keep(clip.url, as: "m1_movie.mp4")
      let movieFacts = try await self.facts(of: movie)
      probe("m1_movie", [("audioTracks", movieFacts.audioTracks), ("videoS", String(format: "%.2f", movieFacts.videoSeconds)), ("audioS", String(format: "%.2f", movieFacts.audioSeconds)),
                         ("size", "\(Int(movieFacts.size.width))x\(Int(movieFacts.size.height))"), ("clipMs", clip.durationMs)])
      XCTAssertEqual(Int(movieFacts.size.width), 720, "the movie shows the preset size")
      XCTAssertEqual(Int(movieFacts.size.height), 1280, "the movie shows the preset size")
      XCTAssertEqual(movieFacts.audioTracks, 1)
      XCTAssertEqual(movieFacts.videoSeconds, 3, accuracy: 0.7)
      let second = try await camera.takePhoto()
      let secondFile = try keep(second.url, as: "m1_photo_2.jpg")
      probe("m1_photo_2", [("size", "\(second.width)x\(second.height)"), ("lens", String(describing: second.lens))])
      XCTAssertTrue(FileManager.default.fileExists(atPath: secondFile.path))
      XCTAssertEqual(second.width, 1080, "the photo is the preset size")
      XCTAssertEqual(second.height, 1920, "the photo is the preset size")
      probe("m1_end", [("phase", String(describing: camera.state.phase)), ("lens", String(describing: camera.state.lens))])
      XCTAssertTrue(camera.state.isReady, "the camera stays ready: \(camera.state)")
      XCTAssertEqual(camera.state.lens, .back)
      XCTAssertNotEqual(camera.state.phase, .failed)
    }
  }

  /// Zoom in the units of the main lens: 2, then 0.5 when the ultra-wide stop exists, then 1.
  @MainActor func testM2_zoomMainLensUnits() async throws {
    try await withCamera(momentProfile(), .back) { camera in
      let facts = try XCTUnwrap(camera.state.facts)
      probe("m2_facts", [("zoomStops", facts.zoomStops), ("zoomMin", camera.state.zoomMin), ("zoomMax", camera.state.zoomMax)])
      XCTAssertLessThanOrEqual(camera.state.zoomMin, 1)
      XCTAssertGreaterThanOrEqual(camera.state.zoomMax, 1)
      camera.setZoom(2, rampMs: 200)
      let twoMs = try await waitMs(3) { camera.state.zoom == 2 }
      probe("m2_zoom_2", [("settledMs", String(describing: twoMs)), ("zoom", camera.state.zoom)])
      XCTAssertNotNil(twoMs, "zoom 2 not reached: \(camera.state)")
      if facts.zoomStops.contains(0.5) {
        camera.setZoom(0.5)
        let halfMs = try await waitMs(3) { camera.state.zoom == 0.5 }
        probe("m2_zoom_0.5", [("settledMs", String(describing: halfMs)), ("zoom", camera.state.zoom)])
        XCTAssertNotNil(halfMs, "zoom 0.5 not reached: \(camera.state)")
      } else {
        probe("m2_zoom_0.5", [("result", "no ultra-wide")])
      }
      camera.setZoom(1)
      let oneMs = try await waitMs(3) { camera.state.zoom == 1 }
      probe("m2_zoom_1", [("settledMs", String(describing: oneMs)), ("zoom", camera.state.zoom)])
      XCTAssertNotNil(oneMs, "zoom 1 not reached: \(camera.state)")
    }
  }

  /// Tap focus settles: the center with the lock the lens allows, then a release, then a second point without a lock.
  @MainActor func testM3_focusSettles() async throws {
    try await withCamera(momentProfile(), .back) { camera in
      let facts = try XCTUnwrap(camera.state.facts)
      camera.focus(at: PreviewPoint(x: 0.5, y: 0.5), lock: facts.canLockFocus)
      let doneMs = try await waitMs(5) { camera.state.focus?.done == true }
      probe("m3_focus_center", [("canLockFocus", facts.canLockFocus), ("doneMs", doneMs.map(String.init) ?? "not done"), ("focus", String(describing: camera.state.focus))])
      guard doneMs != nil else { return XCTFail("the focus never reported done: \(camera.state)") }
      XCTAssertEqual(camera.state.focus?.locked, facts.canLockFocus)
      camera.releaseFocus()
      let releasedMs = try await waitMs(2) { camera.state.focus == nil }
      probe("m3_focus_release", [("releasedMs", String(describing: releasedMs))])
      XCTAssertNotNil(releasedMs, "the focus was not released: \(camera.state)")
      camera.focus(at: PreviewPoint(x: 0.2, y: 0.8), lock: false)
      let cornerMs = try await waitMs(5) { camera.state.focus?.done == true }
      probe("m3_focus_corner", [("doneMs", cornerMs.map(String.init) ?? "not done"), ("focus", String(describing: camera.state.focus))])
      XCTAssertNotNil(cornerMs, "the second focus never reported done: \(camera.state)")
    }
  }

  /// Torch and photo flash follow the facts of the lens.
  @MainActor func testM4_torchAndPhotoFlash() async throws {
    try await withCamera(momentProfile(), .back) { camera in
      let facts = try XCTUnwrap(camera.state.facts)
      camera.setTorch(true)
      let torchOnMs = try await waitMs(2) { camera.state.torch == facts.hasTorch }
      probe("m4_torch_on", [("hasTorch", facts.hasTorch), ("settledMs", String(describing: torchOnMs)), ("torch", camera.state.torch)])
      XCTAssertNotNil(torchOnMs, "torch not \(facts.hasTorch): \(camera.state)")
      camera.setTorch(false)
      let torchOffMs = try await waitMs(2) { !camera.state.torch }
      probe("m4_torch_off", [("settledMs", String(describing: torchOffMs)), ("torch", camera.state.torch)])
      XCTAssertNotNil(torchOffMs, "torch not off: \(camera.state)")
      let expected: PhotoFlash = facts.hasPhotoFlash ? .auto : .off
      camera.setPhotoFlash(.auto)
      let flashMs = try await waitMs(2) { camera.state.photoFlash == expected }
      probe("m4_photo_flash", [("hasPhotoFlash", facts.hasPhotoFlash), ("settledMs", String(describing: flashMs)), ("photoFlash", String(describing: camera.state.photoFlash))])
      XCTAssertNotNil(flashMs, "photo flash not \(expected): \(camera.state)")
      let photo = try await camera.takePhoto()
      let file = try keep(photo.url, as: "m4_photo.jpg")
      probe("m4_photo", [("size", "\(photo.width)x\(photo.height)"), ("lens", String(describing: photo.lens))])
      XCTAssertTrue(FileManager.default.fileExists(atPath: file.path))
    }
  }

  /// The front lens with the flash on: the library asks for a lit screen, or the lens has its own flash.
  @MainActor func testM5_frontScreenFlash() async throws {
    try await withCamera(momentProfile(screenFlash: true), .front) { camera in
      let facts = try XCTUnwrap(camera.state.facts)
      camera.setPhotoFlash(.on)
      var result: Result<CapturedPhoto, Error>?
      let shot = Task { @MainActor in
        do { result = .success(try await camera.takePhoto()) } catch { result = .failure(error) }
      }
      defer { shot.cancel() }
      let seenMs = try await waitMs(2) { camera.state.screenFlash != nil || result != nil }
      if let id = camera.state.screenFlash {
        probe("m5_screen_flash", [("id", id), ("seenMs", String(describing: seenMs)), ("hasPhotoFlash", facts.hasPhotoFlash)])
        camera.screenFlashReady(id)
        let photoMs = try await waitMs(3) { result != nil }
        probe("m5_photo", [("photoMs", String(describing: photoMs)), ("screenFlash", String(describing: camera.state.screenFlash))])
        let photo = try XCTUnwrap(result, "no photo after screenFlashReady: \(camera.state)").get()
        XCTAssertTrue(FileManager.default.fileExists(atPath: try keep(photo.url, as: "m5_photo.jpg").path))
        XCTAssertNil(camera.state.screenFlash, "the screen flash stays after the photo")
      } else if facts.hasPhotoFlash {
        let photoMs = try await waitMs(5) { result != nil }
        probe("m5_native_front_flash", [("photoMs", String(describing: photoMs)), ("screenFlash", String(describing: camera.state.screenFlash))])
        let photo = try XCTUnwrap(result, "no photo with the native front flash: \(camera.state)").get()
        XCTAssertTrue(FileManager.default.fileExists(atPath: try keep(photo.url, as: "m5_photo.jpg").path))
        XCTAssertNil(camera.state.screenFlash)
      } else {
        probe("m5_failed", [("state", String(describing: camera.state))])
        XCTFail("neither a screen flash nor a native front flash: \(camera.state)")
      }
    }
  }
}
