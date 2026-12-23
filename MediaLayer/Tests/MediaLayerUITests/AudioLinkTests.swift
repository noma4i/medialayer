@preconcurrency import AVFoundation
import Foundation
import MediaLayer
import MediaLayerTesting
import Testing
@testable import MediaLayerCapture
@testable import MediaLayerUI

final class FakeSessionPort: AudioSessionPort, @unchecked Sendable {
  private let lock = NSLock()
  private var entries: [String] = []
  private var busy: Int
  private var sink: (@Sendable (SystemAudioEvent) -> Void)?

  init(busyDeactivations: Int = 0) { busy = busyDeactivations }

  private var onApplyHook: (@Sendable (SessionPlan) -> Void)?
  var onApply: (@Sendable (SessionPlan) -> Void)? {
    get { lock.withLock { onApplyHook } }
    set { lock.withLock { onApplyHook = newValue } }
  }

  var log: [String] { lock.withLock { entries } }

  private func note(_ entry: String) {
    lock.withLock { entries.append(entry) }
    TestSignal.shared.fire()
  }

  func systemEvents(_ sink: @escaping @Sendable (SystemAudioEvent) -> Void) -> @Sendable () -> Void {
    lock.withLock { self.sink = sink }
    return { [weak self] in self?.lock.withLock { self?.sink = nil } }
  }

  func send(_ event: SystemAudioEvent) { lock.withLock { sink }?(event) }

  private var applyFailures: [AVAudioSession.Category: Error] = [:]
  func failApply(_ category: AVAudioSession.Category, _ error: Error?) { lock.withLock { applyFailures[category] = error } }

  private var heldApply: (category: AVAudioSession.Category, error: Error, release: DispatchSemaphore)?
  /// The next apply of the category notes "apply held", waits for the returned semaphore and then throws the error.
  func holdApply(_ category: AVAudioSession.Category, then error: Error) -> DispatchSemaphore {
    let release = DispatchSemaphore(value: 0)
    lock.withLock { heldApply = (category, error, release) }
    return release
  }

  func apply(_ plan: SessionPlan, activate: Bool) throws {
    let held = lock.withLock { () -> (error: Error, release: DispatchSemaphore)? in
      guard let gate = heldApply, gate.category == plan.category else { return nil }
      heldApply = nil
      return (gate.error, gate.release)
    }
    if let held {
      note("apply held \(plan.category.rawValue)")
      held.release.wait()
      note("apply failed \(plan.category.rawValue)")
      throw held.error
    }
    if let failure = lock.withLock({ applyFailures[plan.category] }) {
      note("apply failed \(plan.category.rawValue)")
      throw failure
    }
    note("apply \(plan.category.rawValue) \(plan.mode.rawValue) activate=\(activate)")
    onApply?(plan)
  }

  private var deactivateFailure: Error?
  func failDeactivate(_ error: Error?) { lock.withLock { deactivateFailure = error } }

  func deactivate() throws {
    if let failure = lock.withLock({ deactivateFailure }) {
      note("deactivate failed")
      throw failure
    }
    let refused = lock.withLock { () -> Bool in
      guard busy > 0 else { return false }
      busy -= 1
      return true
    }
    if refused {
      note("deactivate BUSY")
      throw AudioSessionBusy()
    }
    note("deactivate")
  }

  private var speakerFailure: Error?
  func failSpeaker(_ error: Error) { lock.withLock { speakerFailure = error } }
  func overrideSpeaker(_ on: Bool) throws {
    if let failure = lock.withLock({ speakerFailure }) { note("speaker failed"); throw failure }
    note("speaker \(on)")
  }
  private var volumeSink: AsyncStream<Float>.Continuation?
  private var volumeEnded = false
  var volumeObserved: Bool { lock.withLock { volumeSink != nil && !volumeEnded } }
  func outputVolume() -> Float { 0.5 }
  func volumeChanges() -> AsyncStream<Float> {
    AsyncStream { continuation in
      lock.withLock { volumeSink = continuation; volumeEnded = false }
      continuation.onTermination = { [weak self] _ in self?.lock.withLock { self?.volumeEnded = true }; TestSignal.shared.fire() }
      TestSignal.shared.fire()
    }
  }
  func pressVolume(_ value: Float) { lock.withLock { volumeSink }?.yield(value) }
}

final class FakeCallObserver: CallObserverPort, @unchecked Sendable {
  private let lock = NSLock()
  private var sink: (@Sendable (Set<String>) -> Void)?
  private var current: Set<String> = []

  func calls(_ sink: @escaping @Sendable (Set<String>) -> Void) -> @Sendable () -> Void {
    lock.withLock { self.sink = sink }
    return { [weak self] in self?.lock.withLock { self?.sink = nil } }
  }

  func send(_ calls: Set<String>) { lock.withLock { sink }?(calls) }
  func setCurrent(_ calls: Set<String>) { lock.withLock { current = calls } }
  func refresh() { let calls = lock.withLock { current }; send(calls) }
}

struct GrantedMicrophone: MicrophonePermissionPort {
  func state() -> MicrophonePermission { .granted }
}

final class AudioRig: @unchecked Sendable {
  let core: MediaLayer
  let session: FakeSessionPort
  let calls = FakeCallObserver()
  let link: AudioLink
  private let lock = NSLock()
  private var seen: [MicrophoneAvailability] = []
  private var follower: Task<Void, Never>?

  init(session: FakeSessionPort = FakeSessionPort(), microphone: any MicrophonePermissionPort = GrantedMicrophone()) throws {
    self.session = session
    core = try MediaLayer.open(config: OpenConfig(
      dir: FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString).path,
      fetcher: TestFetcher(), settings: QuietSettings(), slots: nil,
      device: DeviceMemory(totalMb: 4096, heapClassMb: nil, lowRam: false),
      defaults: defaultLimits(), pool: defaultPoolSettings(), audioFocus: .exclusive
    ))
    link = AudioLink(core: core, ports: AudioPorts(session: session, calls: calls, permission: microphone))
    let stream = link.availability
    follower = Task { [weak self] in
      for await value in stream {
        self?.lock.withLock { self?.seen.append(value) }
        TestSignal.shared.fire()
      }
    }
  }

  var availability: [MicrophoneAvailability] { lock.withLock { seen } }

  deinit {
    follower?.cancel()
    link.close()
    core.close()
  }
}

private func plan(_ category: AVAudioSession.Category, _ mode: AVAudioSession.Mode, _ options: AVAudioSession.CategoryOptions) -> SessionPlan {
  SessionPlan(category: category, mode: mode, options: options)
}

extension GlobalMedia {
  @Suite(.serialized, .timeLimit(.minutes(1)))
  struct AudioLinkMuteTests {
    @Test
    func inv_audio_36_system_events_reach_the_core_and_its_actions_reach_the_session() async throws {
      let rig = try AudioRig()
      rig.link.audible(slot: 0, true)
      await eventually("playback applied") { rig.session.log == ["apply AVAudioSessionCategoryPlayback AVAudioSessionModeMoviePlayback activate=true"] }

      rig.session.send(.interruptionBegan)
      await eventually("the core heard the interruption") { rig.availability.last == .otherApp }
      rig.link.foreground(true)
      await eventually("the foreground left it") { rig.availability.last == .available }

      rig.session.send(.routeChanged(.oldDeviceUnavailable, hadPrivateOutput: true))
      rig.link.audible(slot: 0, false)
      await eventually("idle releases nothing more: the system already deactivated") { rig.availability.last == .available }
      #expect(Media.muted == false, "a lost output never writes the user flag")
    }
  }
}

extension GlobalMedia {
@Suite(.serialized, .timeLimit(.minutes(1)))
struct AudioLinkTests {
  @Test
  func inv_audio_75_the_first_grant_of_the_system_prompt_reaches_the_availability_when_the_app_becomes_active() async throws {
    let microphone = SwitchMicrophone(state: .notAsked)
    let rig = try AudioRig(microphone: microphone)
    await eventually("never asked at open") { rig.availability.last == .permissionNotAsked }
    let center = NotificationCenter()
    let active = Notification.Name("test.active")
    let signals = SystemSignals(
      events: rig.core.playerEvents(), center: center,
      names: SystemSignalNames(memoryWarning: Notification.Name("test.memory"), background: Notification.Name("test.background"), foreground: Notification.Name("test.foreground"), active: active),
      audio: rig.link
    )
    microphone.setSilently(.denied)
    center.post(name: active, object: nil)
    await eventually("refused by the prompt") { rig.availability.last == .permissionDenied }
    microphone.setSilently(.granted)
    center.post(name: active, object: nil)
    await eventually("granted by the prompt") { rig.availability.last == .available }
    #expect(rig.availability == [.permissionNotAsked, .permissionDenied, .available])
    signals.stop()
  }

  @Test
  func inv_audio_78_a_permission_never_asked_is_not_a_denied_one() async throws {
    let microphone = SwitchMicrophone(state: .notAsked)
    let rig = try AudioRig(microphone: microphone)
    await eventually("never asked") { rig.availability.last == .permissionNotAsked }
    guard case .failure = await rig.link.admit(.voice) else { Issue.record("a never asked permission admitted a recording"); return }
    microphone.set(.denied)
    await eventually("denied") { rig.availability.last == .permissionDenied }
    microphone.set(.granted)
    await eventually("granted") { rig.availability.last == .available }
    #expect(rig.availability == [.permissionNotAsked, .permissionDenied, .available])
  }

  @Test
  func inv_heal_04_foreground_rereads_calls() async throws {
    let rig = try AudioRig()
    rig.calls.send(["external"])
    await eventually("external call") { rig.availability.last == .externalCall }
    rig.calls.setCurrent([])
    rig.link.foreground(true)
    await eventually("call list reread") { rig.availability.last == .available }
  }

  @Test
  func inv_audio_34_every_wish_of_the_core_has_one_session_plan() {
    let table: [(SessionWant, SessionPlan)] = [
      (.playback(focus: .exclusive), plan(.playback, .moviePlayback, [])),
      (.playback(focus: .mix), plan(.playback, .moviePlayback, [.mixWithOthers])),
      (.playback(focus: .duck), plan(.playback, .moviePlayback, [.mixWithOthers, .duckOthers])),
      (.recording(kind: .voice), plan(.playAndRecord, .default, [.allowBluetoothA2DP])),
      (.recording(kind: .video), plan(.playAndRecord, .videoRecording, [.allowBluetoothA2DP])),
      (.call(kind: .unmanaged, speaker: false), plan(.playAndRecord, .voiceChat, [])),
      (.call(kind: .callKit(uuid: "a"), speaker: true), plan(.playAndRecord, .voiceChat, [])),
    ]
    for (want, expected) in table {
      #expect(SessionPlan.of(want) == expected, "\(want)")
    }
  }

  @Test
  func inv_audio_35_a_private_output_is_read_from_the_previous_route() {
    let table: [(AVAudioSession.Port, Bool)] = [
      (.headphones, true), (.bluetoothA2DP, true), (.bluetoothHFP, true), (.bluetoothLE, true), (.usbAudio, true),
      (.carAudio, true), (.airPlay, true), (.lineOut, true), (.HDMI, true),
      (.builtInSpeaker, false), (.builtInReceiver, false),
    ]
    for (port, private_) in table {
      #expect(hadPrivateOutput([port]) == private_, "\(port.rawValue)")
    }
    #expect(!hadPrivateOutput([]))
  }

  @Test
  func inv_audio_37_a_busy_deactivation_is_finished_by_the_next_session_event() async throws {
    let rig = try AudioRig(session: FakeSessionPort(busyDeactivations: 1))
    rig.link.audible(slot: 0, true)
    rig.link.audible(slot: 0, false)
    await eventually("busy once") { rig.session.log.last == "deactivate BUSY" }

    rig.session.send(.routeChanged(.categoryChange, hadPrivateOutput: false))

    await eventually("released by the next event") { rig.session.log.last == "deactivate" }
  }

  @Test
  func inv_audio_38_a_callkit_call_only_configures_the_session_and_its_object_ends_the_call() async throws {
    let rig = try AudioRig()
    rig.link.audible(slot: 0, true)
    await eventually("playing") { rig.session.log.count == 1 }
    let clip = MediaItem(kind: .video, url: "https://o.test/v.mp4", headers: [:], cover: nil, blurHash: nil, strategy: .window)
    var call: MediaCallAudio? = try await rig.link.call(.callKit(UUID()))
    let states = StatesSeen(call!.states)
    await eventually("configured for CallKit") {
      Array(rig.session.log.suffix(2)) == ["deactivate", "apply AVAudioSessionCategoryPlayAndRecord AVAudioSessionModeVoiceChat activate=false"]
    }
    call?.systemActivated()
    await eventually("live") { states.values == [.connecting, .live] }
    let player = try await rig.core.playUrl(source: clip)
    try player.play()
    let refused = Collected(player.states)
    await eventually("a play during the call is refused") { refused.last?.refused == .inCall }

    call = nil

    await eventually("the released object ended the call") { states.values.last == .ended }
    try player.play()
    await eventually("a play after the call is not refused") { refused.last?.refused == nil && refused.last?.wish == true }
    player.release()
  }

  @Test
  func inv_audio_39_an_unmanaged_speaker_overrides_the_output_again_after_each_route_change() async throws {
    let rig = try AudioRig()
    let call = try await rig.link.call(.unmanaged)
    call.setSpeaker(true)
    await eventually("speaker") { rig.session.log.last == "speaker true" }

    rig.session.send(.routeChanged(.newDeviceAvailable, hadPrivateOutput: false))

    await eventually("applied again after the route") { rig.session.log.filter { $0 == "speaker true" }.count == 2 }
    call.end()
  }

  @Test
  func inv_call_10_an_external_call_seen_by_the_observer_refuses_a_recording_until_it_ends() async throws {
    let rig = try AudioRig()
    rig.calls.send(["cellular"])
    await eventually("external") { rig.availability.last == .externalCall }
    switch await rig.link.admit(.voice) {
    case .success: Issue.record("a recording was admitted during an external call")
    case let .failure(error): #expect(error as? RecordingRefusal == .inCall)
    }

    rig.calls.send([])
    await eventually("free") { rig.availability.last == .available }

    guard case let .success(ticket) = await rig.link.admit(.voice) else {
      Issue.record("refused after the call")
      return
    }
    ticket.end()
  }

  #if os(iOS)
  @Test
  func inv_audio_42_a_recording_without_an_open_layer_is_refused_and_records_nothing() async throws {
    let capture = WritingCapture()
    let recorder = MediaVoiceRecorder(capture: capture, maxDurationMs: 60_000, link: { nil }, clock: { 1000 }, levelInterval: .milliseconds(5))
    let target = FileManager.default.temporaryDirectory.appendingPathComponent("\(UUID().uuidString).m4a")
    await #expect(throws: MediaError.self) { try await recorder.start(to: target) }
    #expect(capture.starts == 0)
    #expect(!FileManager.default.fileExists(atPath: target.path))
  }

  @Test
  func inv_audio_51_a_call_that_arrives_with_the_admission_leaves_the_microphone_untouched() async throws {
    let rig = try AudioRig()
    let capture = WritingCapture()
    let recorder = MediaVoiceRecorder(capture: capture, maxDurationMs: 60_000, link: { rig.link }, clock: { 1000 }, levelInterval: .milliseconds(5))
    for round in 0..<20 {
      let calls = rig.calls
      rig.session.onApply = { plan in if plan.category == .playAndRecord { calls.send(["cellular"]) } }
      let target = FileManager.default.temporaryDirectory.appendingPathComponent("\(UUID().uuidString).m4a")
      do {
        try await recorder.start(to: target)
        Issue.record("round \(round): a recording started during the call")
        _ = try? await recorder.stop()
      } catch let MediaError.Voice(detail, reason) {
        #expect((detail, reason) == (voiceRefusalText(reason: .inCall), .inCall), "round \(round)")
      }
      #expect(capture.starts == 0, "round \(round): the microphone was started during the call")
      #expect(!FileManager.default.fileExists(atPath: target.path))
      rig.session.onApply = nil
      rig.calls.send([])
      await eventually("free after round \(round)") { rig.availability.last == .available }
    }
  }
  #endif

  #if os(tvOS)
  @Test
  func inv_api_76_a_tvos_call_observer_reports_no_calls_and_the_speaker_request_fails() {
    let sets = CallSets()
    let cancel = SystemCallObserver().calls { sets.add($0) }

    #expect(sets.values == [[]])
    #expect(throws: NSError.self) { try SystemAudioSession(focus: .mix).overrideSpeaker(true) }
    cancel()
  }
  #endif

}
}

final class StatesSeen: @unchecked Sendable {
  private let lock = NSLock()
  private var seen: [CallState] = []
  private var task: Task<Void, Never>?

  init(_ states: AsyncStream<CallState>) {
    task = Task { [weak self] in
      for await state in states {
        self?.lock.withLock { self?.seen.append(state) }
        TestSignal.shared.fire()
      }
    }
  }

  var values: [CallState] { lock.withLock { seen } }
  deinit { task?.cancel() }

}

#if os(tvOS)
private final class CallSets: @unchecked Sendable {
  private let lock = NSLock()
  private var seen: [Set<String>] = []
  func add(_ calls: Set<String>) { lock.withLock { seen.append(calls) } }
  var values: [Set<String>] { lock.withLock { seen } }
}
#else
final class WritingCapture: VoiceCapture, @unchecked Sendable {
  private let lock = NSLock()
  private var started = 0
  var starts: Int { lock.withLock { started } }

  func start(file: URL, maxDurationMs: UInt64, onLimit: @escaping @Sendable () -> Void, onFailure: @escaping @Sendable (Error) -> Void) async throws {
    lock.withLock { started += 1 }
    try Data([1, 2, 3]).write(to: file)
  }

  func peak() -> Float { 0.5 }
  func stop() throws {}
}
#endif
