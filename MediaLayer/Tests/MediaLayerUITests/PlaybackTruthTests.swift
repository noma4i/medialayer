#if canImport(UIKit)
import AVFoundation
import Foundation
import MediaLayer
import Observation
import SwiftUI
import Testing
import UIKit
@testable import MediaLayerCapture
@testable import MediaLayerUI

private struct Clip: MediaSource {
  let url: String
  let kind: Kind
  var headers: [String: String] { [:] }
}

private let audioClip = appFixture("tone", "m4a")
private let videoClip = appFixture("silent", "mp4")
private let playerClip = appFixture("rotated90", "mp4")
private let barrierClip = appFixture("rotated-recording", "mp4")

private func item(_ url: String) -> MediaItem {
  MediaItem(kind: .video, url: url, headers: [:], cover: nil, blurHash: nil, strategy: .window)
}

@MainActor
@Observable
private final class Places {
  var audio: AudioPlayback?
  var videoPlaying = false
  var videoStates: [PlaybackState] = []
  var videoPlays: [Bool] { videoStates.map(\.playing).reduce(into: []) { if $0.last != $1 { $0.append($1) } } }
}

private struct PlacesView: View {
  let places: Places
  let context: MediaContext

  var body: some View {
    VStack(spacing: 0) {
      MediaAudio(Clip(url: audioClip, kind: .audio)) { playback in
        Color.clear.onAppear { places.audio = playback }
      }
      .frame(width: 100, height: 20)
      MediaVideo(Clip(url: videoClip, kind: .video), playing: places.videoPlaying, onPlaybackChange: { places.videoStates.append($0) })
        .frame(width: 100, height: 100)
    }
    .environment(\.mediaContext, context)
  }
}

/// The real audio and video wrappers and a `playUrl` player of one layer opened the way the app opens it.
@MainActor
private final class Screen {
  let app: AppLayer
  let places = Places()
  let player: MediaPlayer
  let states: Collected<PlaybackState>
  private let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 100, height: 120))
  private var watch: Watched?

  private init(app: AppLayer, player: MediaPlayer) {
    self.app = app
    self.player = player
    states = Collected(player.states)
  }

  static func open(slots: (any PlayerSlotFactory)? = nil, mounts: Bool = true) async throws -> Screen {
    let app = try await AppLayer.open(slots: slots)
    let screen = Screen(app: app, player: try await app.media.playUrl(source: item(playerClip)))
    if mounts { screen.mount() }
    return screen
  }

  private func mount() {
    let places = places
    watch = Watched { _ = places.audio?.playback; _ = places.audio?.isSounding; _ = places.videoStates }
    window.rootViewController = UIHostingController(rootView: PlacesView(places: places, context: MediaContext(places: app.media)))
    window.isHidden = false
  }

  var audio: AudioPlayback? { places.audio }

  /// The user presses Play on the player and it plays; one key plays at a time, so the other places stay paused.
  func playPlayer() async throws {
    try player.play()
    await eventually("the player plays") { player.state.playing }
  }

  /// The core shows `playing` before the native player sounds. An audible edge after an interruption began would end it (INV-HEAL-05).
  func awaitSound() async {
    await eventually("the player sounds") { successfulApplies(app.session).count == 1 }
  }

  func close() async {
    watch?.stop()
    window.isHidden = true
    window.rootViewController = nil
    player.release()
    await app.close()
  }
}

enum PauseSource: CaseIterable, CustomStringConvertible {
  case interruption, call, recording, outputLoss, suspension, reset

  var description: String {
    switch self {
    case .interruption: "interruption"
    case .call: "call"
    case .recording: "recording"
    case .outputLoss: "output loss"
    case .suspension: "suspension"
    case .reset: "reset"
    }
  }
}

/// Makes the system or the app take the sound away. The returned object keeps the cause alive.
@MainActor
private func takeSound(_ source: PauseSource, _ app: AppLayer) async throws -> Any? {
  switch source {
  case .interruption:
    app.session.send(.interruptionBegan)
    return nil
  case .call:
    return try await app.media.callAudio(.unmanaged)
  case .recording:
    #if os(iOS)
    let recorder = MediaVoiceRecorder(capture: WritingCapture(), maxDurationMs: 60_000)
    try await recorder.start(to: temporaryFile("m4a"))
    return recorder
    #else
    Issue.record("this platform records nothing")
    return nil
    #endif
  case .outputLoss:
    app.session.send(.routeChanged(.oldDeviceUnavailable, hadPrivateOutput: true))
    return nil
  case .suspension:
    return try app.media.suspendPlayback(allowGroups: [])
  case .reset:
    app.session.send(.mediaServicesReset)
    return nil
  }
}

private final class ProbeSlots: PlayerSlotFactory, @unchecked Sendable {
  private let lock = NSLock()
  private var made = 0
  private var disposed = 0
  private var plays: [Int] = []
  private var marked = 0
  private let sounds: Bool
  private let markerUrl: String?
  var created: Int { lock.withLock { made } }
  var disposals: Int { lock.withLock { disposed } }
  var playCommands: Int { lock.withLock { plays.reduce(0, +) } }
  /// Play commands of every native player, in creation order. The marker clip is not counted.
  var playsByPlayer: [Int] { lock.withLock { plays } }
  var markerPlays: Int { lock.withLock { marked } }
  /// The pool slot of the last Play command.
  var playedSlot: UInt32? { lock.withLock { slot } }
  private var slot: UInt32?

  /// `sounds`: a playing player reports audibility as a native one does. The marker clip stays silent.
  init(sounds: Bool = false, markerUrl: String? = nil) {
    self.sounds = sounds
    self.markerUrl = markerUrl
  }

  func create(slot: UInt32) async -> CreatedPlayer {
    let index = lock.withLock { () -> Int in
      made += 1
      plays.append(0)
      return plays.count - 1
    }
    TestSignal.shared.fire()
    return CreatedPlayer(player: Probe(owner: self, index: index, slot: slot))
  }

  fileprivate func played(_ index: Int, slot: UInt32, marker: Bool) {
    lock.withLock {
      self.slot = slot
      if marker { marked += 1 } else { plays[index] += 1 }
    }
    TestSignal.shared.fire()
  }
  fileprivate func audible(_ slot: UInt32, _ on: Bool) { if sounds { Media.audio?.setAudible(slot: slot, on) } }
  fileprivate func isMarker(_ url: String) -> Bool { url == markerUrl }
  fileprivate func gone() { lock.withLock { disposed += 1 }; TestSignal.shared.fire() }

  private final class Probe: PlayerSlot, @unchecked Sendable {
    private weak var owner: ProbeSlots?
    private let index: Int
    private let slot: UInt32
    private var marker = false
    init(owner: ProbeSlots, index: Int, slot: UInt32) {
      self.owner = owner
      self.index = index
      self.slot = slot
    }
    func apply(command: SlotCall) async {
      switch command {
      case let .load(_, route, _): marker = owner?.isMarker(route.url) ?? false
      case .play:
        owner?.played(index, slot: slot, marker: marker)
        if !marker { owner?.audible(slot, true) }
      case .pause, .unload: owner?.audible(slot, false)
      default: break
      }
    }
    func dispose() async {
      owner?.audible(slot, false)
      owner?.gone()
    }
    func sample() -> SlotSample { SlotSample(positionMs: 0, durationMs: nil, isLooping: false, viewAttached: false, frameRendered: false) }
  }
}

private var pauseByTheLibraryCases: [(PauseSource, Bool, PauseReason?)] {
  var cases: [(PauseSource, Bool, PauseReason?)] = [
    (.interruption, true, .interrupted),
    (.call, false, .inCall),
    (.outputLoss, false, .outputLost),
    (.suspension, true, .suspended),
    // A reset pauses for one step: the library plays the wanted player again itself (INV-AUDIO-121).
    (.reset, true, nil),
  ]
  #if os(iOS)
  cases.append((.recording, true, .capture))
  #endif
  return cases
}

private let playbackCategory = AVAudioSession.Category.playback.rawValue

private var deadMediaServer: NSError { refusedApply(AVAudioSession.ErrorCode.mediaServicesFailed.rawValue) }

private func successfulApplies(_ session: FakeSessionPort, after mark: Int = 0) -> [String] {
  session.log.dropFirst(mark).filter { $0.hasPrefix("apply ") && !$0.hasPrefix("apply failed") && !$0.hasPrefix("apply held") }
}

private func shownState(_ playing: Bool, _ wish: Bool, _ reason: PauseReason? = nil) -> PlaybackState {
  PlaybackState(playing: playing, wish: wish, reason: reason, refused: nil, attempt: 0)
}

/// Everything sent to the audio inbox and every session call made before this is done. It asks no session while a slot sounds.
private func settleSoundingSession() async {
  _ = await Media.audio?.readVolume()
  _ = await Media.audio?.readVolume()
}

/// The reset is processed and a player declared after it plays: every command of the reset reached the core before.
@MainActor
private func settleReset(_ screen: Screen, _ slots: ProbeSlots) async throws -> MediaPlayer {
  let inbox = Collected(screen.app.media.microphoneAvailability)
  await eventually("the audio inbox passed the reset") { inbox.last != nil }
  let marker = try await screen.app.media.playUrl(source: item(barrierClip))
  try marker.play()
  await eventually("the marker player plays") { slots.markerPlays == 1 }
  return marker
}

extension GlobalMedia {
  @MainActor
  @Suite(.serialized, .timeLimit(.minutes(3)))
  struct PlaybackTruthTests {
    // P1
    @Test
    func inv_api_49_a_user_play_and_pause_show_the_core_truth_on_audio_video_and_player() async throws {
      let screen = try await Screen.open()
      #expect(screen.player.state == PlaybackState(playing: false, wish: false, reason: nil, refused: nil, attempt: 0))
      await eventually("the audio place is mounted") { screen.audio != nil }

      screen.audio?.play()
      await eventually("the audio plays") { screen.audio?.isPlaying == true }
      screen.audio?.pause()
      await eventually("the audio shows paused") { screen.audio?.isPlaying == false && screen.audio?.isSounding == false }

      screen.places.videoPlaying = true
      await eventually("the video plays") { screen.places.videoPlays.last == true }
      screen.places.videoPlaying = false
      await eventually("the video shows paused") { screen.places.videoPlays.last == false }

      try await screen.playPlayer()
      #expect(screen.player.state == PlaybackState(playing: true, wish: true, reason: nil, refused: nil, attempt: 0))
      try screen.player.pause()
      await eventually("the player shows paused") { !screen.player.state.playing }
      #expect(screen.player.state == PlaybackState(playing: false, wish: false, reason: nil, refused: nil, attempt: 0))
      #expect(Array(screen.places.videoPlays.drop(while: { !$0 })) == [true, false], "the video showed play then pause: \(screen.places.videoStates)")
      #expect(screen.places.videoStates.last == PlaybackState(playing: false, wish: false, reason: nil, refused: nil, attempt: 0))
      await screen.close()
    }

    // P2
    @Test(arguments: pauseByTheLibraryCases)
    func inv_api_50_every_pause_by_the_library_shows_paused_with_its_reason(source: PauseSource, keepsWish: Bool, reason: PauseReason?) async throws {
      let slots = source == .reset ? ProbeSlots() : nil
      let screen = try await Screen.open(slots: slots, mounts: false)
      try await screen.playPlayer()
      if source == .interruption { await screen.awaitSound() }

      let cause = try await takeSound(source, screen.app)

      let expected = shownState(source == .reset, keepsWish, reason)
      if let slots {
        await eventually("\(source): a new native player plays") { slots.playCommands == 2 && screen.player.state == expected }
      } else {
        await eventually("\(source): the player shows paused") { !screen.player.state.playing }
      }
      #expect(screen.player.state == expected, "\(source)")
      withExtendedLifetime(cause) {}
      await screen.close()
    }

    // P3
    @Test(arguments: [PauseSource.interruption, .suspension])
    func inv_api_51_a_resume_with_permission_shows_the_same_places_playing(source: PauseSource) async throws {
      let screen = try await Screen.open(mounts: false)
      try await screen.playPlayer()
      if source == .interruption { await screen.awaitSound() }
      var cause = try await takeSound(source, screen.app)
      await eventually("\(source): paused") { !screen.player.state.playing }

      switch source {
      case .interruption: screen.app.session.send(.interruptionEnded(shouldResume: true))
      default: (cause as? PlaybackSuspension)?.release(); cause = nil
      }

      await eventually("\(source): the player plays again without a new Play") { screen.player.state.playing }
      #expect(screen.player.state == PlaybackState(playing: true, wish: true, reason: nil, refused: nil, attempt: 0))
      withExtendedLifetime(cause) {}
      await screen.close()
    }

    // P4
    @Test(arguments: ["interruption without resume", "output loss", "call"])
    func inv_api_52_a_forgotten_wish_shows_paused_and_one_play_plays_again(cause: String) async throws {
      let screen = try await Screen.open(mounts: false)
      try await screen.playPlayer()
      switch cause {
      case "interruption without resume":
        screen.app.session.send(.interruptionBegan)
        screen.app.session.send(.interruptionEnded(shouldResume: false))
      case "output loss":
        screen.app.session.send(.routeChanged(.oldDeviceUnavailable, hadPrivateOutput: true))
      default:
        let call = try await screen.app.media.callAudio(.unmanaged)
        await eventually("in call") { screen.player.state.reason == .inCall }
        call.end()
      }
      await eventually("\(cause): the wish is forgotten") { !screen.player.state.wish && !screen.player.state.playing }

      try screen.player.play()

      await eventually("\(cause): one Play plays") { screen.player.state.playing }
      #expect(screen.player.state == PlaybackState(playing: true, wish: true, reason: nil, refused: nil, attempt: 0))
      await screen.close()
    }

    // P5
    @Test(arguments: [(PauseSource.call, PlayRefusal.inCall)])
    func inv_api_53_a_play_during_a_call_is_refused(source: PauseSource, refusal: PlayRefusal) async throws {
      let screen = try await Screen.open()
      await eventually("the audio place is mounted") { screen.audio != nil }
      let cause = try await takeSound(source, screen.app)

      screen.audio?.play()
      try screen.player.play()

      await eventually("\(source): the refusal reached the player") { screen.player.state.refused == refusal }
      #expect(screen.player.state == PlaybackState(playing: false, wish: false, reason: nil, refused: refusal, attempt: 0))
      #expect(screen.audio?.isPlaying == false && screen.audio?.isSounding == false)
      withExtendedLifetime(cause) {}
      await screen.close()
    }

    // P6
    @Test
    func inv_api_54_a_mute_change_after_a_forgotten_wish_plays_nothing() async throws {
      let screen = try await Screen.open(mounts: false)
      try screen.player.play()
      await eventually("playing") { screen.player.state.playing }
      screen.app.session.send(.routeChanged(.oldDeviceUnavailable, hadPrivateOutput: true))
      await eventually("forgotten") { !screen.player.state.wish }
      let forgotten = screen.states.values.count

      try Media.setMuted(true)
      try Media.setMuted(false)
      let barrier = try await screen.app.media.playUrl(source: item(barrierClip))
      let barrierStates = Collected(barrier.states)
      try barrier.play()
      await eventually("the barrier player plays: the mute changes were applied before it") { barrierStates.last?.playing == true }

      #expect(screen.states.values.count == forgotten, "a mute change made a new state: \(screen.states.values)")
      #expect(screen.player.state == PlaybackState(playing: false, wish: false, reason: .outputLost, refused: nil, attempt: 0))
      barrier.release()
      await screen.close()
    }

    // P7
    @Test
    func inv_api_55_a_play_url_player_is_paused_by_a_call_and_one_play_after_it_plays() async throws {
      let screen = try await Screen.open(mounts: false)
      try screen.player.play()
      await eventually("playing") { screen.player.state.playing }

      let call = try await screen.app.media.callAudio(.unmanaged)
      await eventually("paused by the call") { !screen.player.state.playing }
      #expect(screen.player.state == PlaybackState(playing: false, wish: false, reason: .inCall, refused: nil, attempt: 0))
      call.end()
      try screen.player.play()

      await eventually("one Play after the call plays") { screen.player.state.playing }
      let shown = screen.states.values.map(\.playing).reduce(into: [Bool]()) { if $0.last != $1 { $0.append($1) } }
      #expect(shown == [false, true, false, true])
      await screen.close()
    }

    // P8
    @Test
    func inv_api_56_a_media_reset_disposes_the_native_players_and_builds_new_ones_for_the_wanted_places() async throws {
      let slots = ProbeSlots()
      let screen = try await Screen.open(slots: slots, mounts: false)
      try screen.player.play()
      await eventually("a native player plays") { screen.player.state.playing && slots.playCommands == 1 }
      let built = slots.created

      screen.app.session.send(.mediaServicesReset)

      await eventually("every native player is disposed") { slots.disposals == built }
      await eventually("a new native player plays without a new Play") { screen.player.state == shownState(true, true) && slots.playCommands == 2 }
      #expect(slots.created > built)
      await screen.close()
    }

    @Test(arguments: [AVAudioSession.ErrorCode.mediaServicesFailed.rawValue, 561210739])
    func inv_audio_121_a_play_refused_by_a_dead_media_server_plays_after_the_reset_without_a_new_play(code: Int) async throws {
      let slots = ProbeSlots(sounds: true)
      let screen = try await Screen.open(slots: slots, mounts: false)
      let failures = Collected(Media.failures)
      screen.app.session.failApply(.playback, refusedApply(code))

      try screen.player.play()

      await eventually("refused") { screen.app.session.log.contains("apply failed \(playbackCategory)") }
      await eventually("paused with the wish kept") { screen.player.state == shownState(false, true, .interrupted) }
      #expect(screen.player.state == shownState(false, true, .interrupted))
      let built = slots.created
      let played = slots.playCommands

      screen.app.session.failApply(.playback, nil)
      screen.app.session.send(.mediaServicesReset)

      await eventually("plays again") { screen.player.state == shownState(true, true) && slots.playCommands > played && successfulApplies(screen.app.session).count == 1 }
      await settleSoundingSession()
      #expect(screen.player.state == shownState(true, true))
      #expect(slots.created > built && slots.playsByPlayer.dropFirst(built).reduce(0, +) == 1, "\(slots.playsByPlayer)")
      #expect(successfulApplies(screen.app.session).count == 1, "\(screen.app.session.log)")
      #expect(failures.values.isEmpty, "\(failures.values)")
      await screen.close()
    }

    @Test(arguments: [AVAudioSession.ErrorCode.mediaServicesFailed.rawValue, 561210739])
    func inv_audio_121_a_play_refused_by_a_dead_media_server_plays_on_the_foreground_return_without_a_reset(code: Int) async throws {
      let slots = ProbeSlots(sounds: true)
      let screen = try await Screen.open(slots: slots, mounts: false)
      let failures = Collected(Media.failures)
      screen.app.session.failApply(.playback, refusedApply(code))
      try screen.player.play()
      await eventually("paused with the wish kept") { screen.player.state == shownState(false, true, .interrupted) }
      let played = slots.playCommands

      screen.app.session.failApply(.playback, nil)
      NotificationCenter.default.post(name: SystemSignalNames.system.background, object: nil)
      NotificationCenter.default.post(name: SystemSignalNames.system.foreground, object: nil)

      // One activation on the foreground return before the resume, one on the audible edge after it.
      await eventually("plays again") { screen.player.state == shownState(true, true) && slots.playCommands > played && successfulApplies(screen.app.session).count == 2 }
      await settleSoundingSession()
      #expect(screen.player.state == shownState(true, true))
      #expect(slots.playCommands == played + 1, "\(slots.playsByPlayer)")
      #expect(successfulApplies(screen.app.session).count == 2, "\(screen.app.session.log)")
      #expect(failures.values.isEmpty, "\(failures.values)")
      await screen.close()
    }

    @Test(arguments: ["pause", "release"])
    func inv_audio_121_a_place_that_left_before_the_reset_is_not_resumed(leave: String) async throws {
      let slots = ProbeSlots(sounds: true, markerUrl: barrierClip)
      let screen = try await Screen.open(slots: slots, mounts: false)
      let failures = Collected(Media.failures)
      screen.app.session.failApply(.playback, deadMediaServer)
      try screen.player.play()
      await eventually("refused") { screen.player.state == shownState(false, true, .interrupted) }

      if leave == "pause" {
        try screen.player.pause()
        await eventually("no wish") { !screen.player.state.wish }
      } else {
        screen.player.release()
        await eventually("released") { screen.states.finished }
      }
      let played = slots.playCommands
      screen.app.session.failApply(.playback, nil)
      let mark = screen.app.session.log.count
      screen.app.session.send(.mediaServicesReset)

      let marker = try await settleReset(screen, slots)
      #expect(slots.playCommands == played, "\(leave): \(slots.playsByPlayer)")
      #expect(successfulApplies(screen.app.session, after: mark).isEmpty, "\(leave): \(screen.app.session.log)")
      #expect(failures.values.isEmpty, "\(failures.values)")
      marker.release()
      await screen.close()
    }

    @Test
    func inv_audio_121_another_activation_error_is_still_a_failure() async throws {
      let slots = ProbeSlots(sounds: true)
      let screen = try await Screen.open(slots: slots, mounts: false)
      let failures = Collected(Media.failures)
      screen.app.session.failApply(.playback, refusedApply(9, domain: "session"))

      try screen.player.play()

      await eventually("the failure") { !failures.values.isEmpty }
      await eventually("paused") { screen.player.state == shownState(false, true, .interrupted) }
      #expect(failures.values.map { "\($0.source) \($0.domain) \($0.code)" } == ["session session 9"])
      await screen.close()
    }

    @Test
    func inv_audio_121_a_sounding_player_plays_again_by_itself_after_a_reset() async throws {
      let slots = ProbeSlots(sounds: true)
      let screen = try await Screen.open(slots: slots, mounts: false)
      try screen.player.play()
      await eventually("sounds") { screen.player.state.playing && successfulApplies(screen.app.session).count == 1 }
      let built = slots.created

      screen.app.session.send(.mediaServicesReset)

      await eventually("sounds again") { slots.disposals == built && slots.playCommands == 2 && screen.player.state == shownState(true, true) && successfulApplies(screen.app.session).count == 2 }
      await settleSoundingSession()
      #expect(screen.player.state == shownState(true, true))
      #expect(slots.playCommands == 2 && successfulApplies(screen.app.session).count == 2, "\(slots.playsByPlayer) \(screen.app.session.log)")
      await screen.close()
    }

    @Test
    func inv_audio_121_a_reset_during_an_interruption_resumes_nothing() async throws {
      let slots = ProbeSlots(sounds: true, markerUrl: barrierClip)
      let screen = try await Screen.open(slots: slots, mounts: false)
      try screen.player.play()
      await eventually("sounds") { screen.player.state.playing && successfulApplies(screen.app.session).count == 1 }
      screen.app.session.send(.interruptionBegan)
      await eventually("interrupted") { screen.player.state == shownState(false, true, .interrupted) }
      let mark = screen.app.session.log.count

      screen.app.session.send(.mediaServicesReset)

      await eventually("the wish is forgotten") { screen.player.state == shownState(false, false, .mediaReset) }
      let marker = try await settleReset(screen, slots)
      #expect(screen.player.state == shownState(false, false, .mediaReset))
      #expect(slots.playCommands == 1, "\(slots.playsByPlayer)")
      #expect(successfulApplies(screen.app.session, after: mark).isEmpty, "\(screen.app.session.log)")
      marker.release()
      await screen.close()
    }

    @Test
    func inv_audio_121_a_late_answer_of_the_old_activation_after_the_reset_changes_nothing() async throws {
      let slots = ProbeSlots(sounds: true)
      let screen = try await Screen.open(slots: slots, mounts: false)
      let failures = Collected(Media.failures)
      let release = screen.app.session.holdApply(.playback, then: deadMediaServer)
      try screen.player.play()
      await eventually("the activation started") { screen.app.session.log.contains("apply held \(playbackCategory)") }
      let built = slots.created

      screen.app.session.send(.mediaServicesReset)
      await eventually("the old native player is disposed") { slots.disposals == built }
      release.signal()

      await eventually("plays again") { screen.player.state == shownState(true, true) && successfulApplies(screen.app.session).count == 1 }
      await settleSoundingSession()
      #expect(screen.player.state == shownState(true, true))
      #expect(slots.playsByPlayer.prefix(built).reduce(0, +) == 1 && slots.playsByPlayer.dropFirst(built).reduce(0, +) == 1, "\(slots.playsByPlayer)")
      #expect(screen.app.session.log.filter { $0 == "apply failed \(playbackCategory)" }.count == 1, "\(screen.app.session.log)")
      #expect(successfulApplies(screen.app.session).count == 1, "\(screen.app.session.log)")
      #expect(failures.values.isEmpty, "\(failures.values)")
      await screen.close()
    }

    /// Native players: the disposed one reports its silence late or never, the new one keeps the session.
    @Test
    func inv_audio_121_the_new_native_player_keeps_the_session_after_a_reset() async throws {
      let screen = try await Screen.open(mounts: false)
      try screen.player.play()
      await eventually("sounds") { screen.player.state.playing && successfulApplies(screen.app.session).count == 1 }

      screen.app.session.send(.mediaServicesReset)

      await eventually("sounds again") { screen.player.state == shownState(true, true) && successfulApplies(screen.app.session).count == 2 }
      await settleSoundingSession()
      let afterReset = screen.app.session.log
      #expect(successfulApplies(screen.app.session).count == 2 && afterReset.last?.hasPrefix("apply ") == true, "\(afterReset)")
      try screen.player.pause()
      await eventually("the new player counted as audible: its pause releases the session") { screen.app.session.log.last == "deactivate" }
      await screen.close()
    }

    /// The interruption overtakes the first sound: the late edge of that Play is not a new demand.
    @Test
    func inv_audio_122_an_interruption_before_the_first_sound_keeps_the_wish() async throws {
      let slots = ProbeSlots()
      let screen = try await Screen.open(slots: slots, mounts: false)
      try screen.player.play()
      await eventually("the native player plays") { screen.player.state.playing && slots.playCommands == 1 }
      let slot = try #require(slots.playedSlot)
      screen.app.session.send(.interruptionBegan)
      await eventually("interrupted") { screen.player.state == shownState(false, true, .interrupted) }

      Media.audio?.setAudible(slot: slot, true)
      Media.audio?.setAudible(slot: slot, false)
      await settleSoundingSession()
      let mark = screen.app.session.log.count
      screen.app.session.send(.interruptionEnded(shouldResume: true))

      await eventually("plays again without a new Play") { screen.player.state == shownState(true, true) && slots.playCommands == 2 }
      #expect(screen.player.state == shownState(true, true))
      #expect(successfulApplies(screen.app.session, after: mark).count == 1, "\(screen.app.session.log)")
      await screen.close()
    }

    @Test
    func inv_audio_122_a_play_during_an_interruption_still_reclaims() async throws {
      let slots = ProbeSlots(sounds: true)
      let screen = try await Screen.open(slots: slots, mounts: false)
      try screen.player.play()
      await eventually("sounds") { screen.player.state.playing && successfulApplies(screen.app.session).count == 1 }
      screen.app.session.send(.interruptionBegan)
      await eventually("interrupted") { screen.player.state == shownState(false, true, .interrupted) }
      let mark = screen.app.session.log.count

      try screen.player.play()

      await eventually("plays and asks for its session") { screen.player.state == shownState(true, true) && successfulApplies(screen.app.session, after: mark).count == 1 }
      #expect(screen.player.state == shownState(true, true))
      #expect(successfulApplies(screen.app.session, after: mark).count == 1, "\(screen.app.session.log)")
      await screen.close()
    }

    // A05
    @Test
    func inv_api_57_every_states_stream_of_a_player_ends_after_its_release_and_after_the_close_and_so_does_a_later_one() async throws {
      let app = try await AppLayer.open()
      let released = try await app.media.playUrl(source: item(playerClip))
      let early = Collected(released.states)
      await eventually("the released player showed its state") { early.last != nil }

      released.release()

      await eventually("the release ended the stream") { early.finished }
      let late = Collected(released.states)
      await eventually("a stream asked after the release ended") { late.finished }
      #expect(late.values.isEmpty, "a stream asked after the release showed \(late.values)")

      let closed = try await app.media.playUrl(source: item(barrierClip))
      let beforeClose = Collected(closed.states)
      await eventually("the second player showed its state") { beforeClose.last != nil }
      await app.close()
      await eventually("the close ended the stream") { beforeClose.finished }
      let afterClose = Collected(closed.states)
      await eventually("a stream asked after the close ended") { afterClose.finished }
      #expect(afterClose.values.isEmpty, "a stream asked after the close showed \(afterClose.values)")
    }

    // A28
    @Test
    func inv_api_58_the_audio_and_video_places_show_the_whole_playback_state_with_the_pause_reason_and_the_refusal() async throws {
      let screen = try await Screen.open()
      await eventually("the audio place is mounted") { screen.audio != nil }

      screen.places.videoPlaying = true
      await eventually("the video plays") { screen.places.videoStates.last?.playing == true }
      screen.app.session.send(.interruptionBegan)
      await eventually("the interruption paused the video") { screen.places.videoStates.last?.playing == false }
      #expect(screen.places.videoStates.last == PlaybackState(playing: false, wish: true, reason: .interrupted, refused: nil, attempt: 0))
      screen.app.session.send(.interruptionEnded(shouldResume: true))
      await eventually("the video plays again") { screen.places.videoStates.last?.playing == true }
      screen.places.videoPlaying = false
      await eventually("the video shows paused") { screen.places.videoStates.last == PlaybackState(playing: false, wish: false, reason: nil, refused: nil, attempt: 0) }

      screen.audio?.play()
      await eventually("the audio plays") { screen.audio?.playback.playing == true }
      let call = try await screen.app.media.callAudio(.unmanaged)
      await eventually("the call paused the audio") { screen.audio?.playback.playing == false }
      #expect(screen.audio?.playback == PlaybackState(playing: false, wish: false, reason: .inCall, refused: nil, attempt: 0))

      screen.audio?.play()
      screen.places.videoPlaying = true

      await eventually("the audio play in the call is refused") { screen.audio?.playback.refused == .inCall }
      #expect(screen.audio?.playback == PlaybackState(playing: false, wish: false, reason: nil, refused: .inCall, attempt: 0))
      await eventually("the video play in the call is refused") { screen.places.videoStates.last?.refused == .inCall }
      #expect(screen.places.videoStates.last == PlaybackState(playing: false, wish: false, reason: nil, refused: .inCall, attempt: 0))
      call.end()
      await screen.close()
    }
  }
}
#endif
