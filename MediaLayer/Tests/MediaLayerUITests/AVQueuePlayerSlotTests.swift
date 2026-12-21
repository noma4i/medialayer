import AVFoundation
import Foundation
import MediaLayer
import QuartzCore
import Testing
#if canImport(UIKit)
import UIKit
#endif
@testable import MediaLayerUI

@Suite(.serialized, .timeLimit(.minutes(1)))
struct AVQueuePlayerSlotTests {
  private static var silentClip: String {
    Bundle.module.url(forResource: "silent", withExtension: "mp4", subdirectory: "Fixtures")!.absoluteString
  }

  private func makeSlot(_ log: PlayerEventLog, slots: LoadedSlots = LoadedSlots()) async -> AVQueuePlayerSlot {
    let factory = AVQueuePlayerSlotFactory(startMuted: true, slots: slots)
    factory.events.bind(log)
    return await factory.makeSlot(3)
  }

  private func route(_ url: String, headers: [String: String] = [:], hls: Bool = false, looping: Bool = false) -> PlaybackRoute {
    PlaybackRoute(url: url, headers: headers, generation: nil, hls: hls, looping: looping)
  }

  private func drainMain() async {
    await MainActor.run {}
    await MainActor.run {}
  }

  @Test
  func aSlotLoadedForANewKeyLeavesTheHostOfTheOldKey() async {
    let log = PlayerEventLog()
    let slot = await makeSlot(log)
    let host = CALayer()
    await slot.load(key: "a", route: route(Self.silentClip))
    await log.wait(for: "ready")
    await MainActor.run { slot.attach(to: host) }
    await drainMain()
    #expect(slot.layer.superlayer === host)

    await slot.load(key: "b", route: route(Self.silentClip))
    await drainMain()

    #expect(slot.layer.superlayer == nil)
  }

  @Test
  func inv_pool_21_disposeCleansTheNativePlayerAndAnotherDisposeOrLateCommandIsHarmless() async {
    let log = PlayerEventLog()
    let slots = LoadedSlots()
    let slot = await makeSlot(log, slots: slots)
    let host = CALayer()
    await slot.load(key: "a", route: route(Self.silentClip, looping: true))
    await log.wait(for: "ready")
    await MainActor.run { slot.attach(to: host) }
    await drainMain()
    #expect(slots.slot(for: "a") === slot)

    await slot.dispose()
    await slot.dispose()

    #expect(slots.slot(for: "a") == nil)
    let state = await MainActor.run { (slot.player.items().count, slot.layer.superlayer == nil, slot.player.currentItem == nil) }
    #expect(state == (0, true, true))
    let events = log.all.count
    await slot.load(key: "b", route: route(Self.silentClip), generation: 2)
    await slot.play()
    await drainMain()
    let rate = await MainActor.run { slot.player.rate }
    #expect(rate == 0)
    #expect(slots.slot(for: "b") == nil)
    #expect(log.all.count == events)
  }

  @Test
  func inv_pool_21_theFactoryOwnsNoSlotSoItsReleaseNeitherKeepsNorDisposesOne() async {
    let log = PlayerEventLog()
    let factory = AVQueuePlayerSlotFactory(startMuted: true, slots: LoadedSlots())
    factory.events.bind(log)
    weak var weakSlot: AVQueuePlayerSlot?
    do {
      let slot = await factory.makeSlot(3)
      weakSlot = slot
      await slot.load(key: "a", route: route(Self.silentClip))
      await log.wait(for: "ready")
      factory.release()
      let items = await MainActor.run { slot.player.items().count }
      #expect(items == 1, "the factory release disposed a slot that the core still owns")
      await slot.dispose()
    }
    await drainMain()
    #expect(weakSlot == nil, "something still holds the disposed slot")
  }

  @Test
  func theReadaheadOfTheCoreReachesEveryItemOfTheSlotAndTheLoopCopy() async {
    let log = PlayerEventLog()
    let slot = await makeSlot(log)
    await slot.load(key: "a", route: route(Self.silentClip, looping: true))
    await log.wait(for: "ready")

    await slot.setReadahead(ms: 12_000)
    await drainMain()

    let durations = await MainActor.run { slot.player.items().map(\.preferredForwardBufferDuration) }
    #expect(durations.count == 2 && durations.allSatisfy { $0 == 12 })
  }

  @Test
  func inv_ios_02_aReplacingLoadReleasesTheOldKeyAndStopsPlayback() async {
    let log = PlayerEventLog()
    let slots = LoadedSlots()
    let slot = await makeSlot(log, slots: slots)

    await slot.load(key: "old", route: route(Self.silentClip), generation: 1)
    await slot.seek(positionMs: 10)
    await slot.play()
    await slot.unload()
    await slot.load(key: "new", route: route(Self.silentClip), generation: 2)
    await slot.seek(positionMs: 20)
    await drainMain()

    #expect(slots.slot(for: "old") == nil)
    #expect(slots.slot(for: "new") === slot)
    let rate = await MainActor.run { slot.player.rate }
    #expect(rate == 0)
  }

  @Test
  func reloadingTheSameKeyKeepsTheHost() async {
    let log = PlayerEventLog()
    let slot = await makeSlot(log)
    let host = CALayer()
    await slot.load(key: "a", route: route(Self.silentClip))
    await MainActor.run { slot.attach(to: host) }
    await drainMain()

    await slot.unload()
    await slot.load(key: "a", route: route(Self.silentClip))
    await drainMain()

    #expect(slot.layer.superlayer === host)
  }

  @Test
  func localClipPlaysMutedFromReadyToEnded() async throws {
    let log = PlayerEventLog()
    let slot = await makeSlot(log)

    await slot.load(key: "clip", route: route(Self.silentClip))
    await log.wait(for: "ready")
    await slot.play()
    await log.wait(for: "ended")

    #expect(slot.player.isMuted)
    #expect(log.count("failed 0") == 0)
    #expect(slot.sample().durationMs != nil)
    #expect(slot.player.currentItem != nil)
  }

  @Test
  func theRateIsTheDefaultRateOfThePlayerAndGoesBackToNormalWithTheItem() async throws {
    let log = PlayerEventLog()
    let slot = await makeSlot(log)
    await slot.load(key: "clip", route: route(Self.silentClip))

    await slot.setRate(rate: 1.5)
    await drainMain()
    #expect(slot.player.defaultRate == 1.5)
    await slot.unload()
    await drainMain()

    #expect(slot.player.defaultRate == 1)
  }

  @Test
  func unloadFreesTheItemAndTheLoadedKey() async throws {
    let log = PlayerEventLog()
    let slots = LoadedSlots()
    let slot = await makeSlot(log, slots: slots)
    await slot.load(key: "clip", route: route(Self.silentClip))
    await log.wait(for: "ready")
    weak var item = slot.loadedItem
    if let item { signalOnRelease(item) }
    #expect(slots.slot(for: "clip") === slot)

    await slot.unload()
    await drainMain()

    await eventually("the unloaded item is released") { item == nil }
    #expect(item == nil)
    #expect(slot.player.items().isEmpty)
    #expect(slots.slot(for: "clip") == nil)
    #expect(slot.sample().frameRendered == false)
  }

  @Test
  func droppingALoadedSlotLeavesNoRetainCycle() async throws {
    let log = PlayerEventLog()
    weak var dropped: AVQueuePlayerSlot?
    weak var item: AVPlayerItem?
    do {
      let slot = await makeSlot(log)
      dropped = slot
      signalOnRelease(slot)
      await slot.load(key: "clip", route: route(Self.silentClip))
      await log.wait(for: "ready")
      item = slot.loadedItem
      if let item { signalOnRelease(item) }
    }
    await eventually("the slot and its item are released") { dropped == nil && item == nil }

    #expect(dropped == nil)
    #expect(item == nil)
  }

  @Test
  func pausedPositionSurvivesAudibilityAndAttachmentChangesAndResetsOnReplacement() async {
    let log = PlayerEventLog()
    let slot = await makeSlot(log)
    await slot.load(key: "first", route: route(Self.silentClip))
    await log.wait(for: "ready")
    await slot.seek(positionMs: 300)
    await slot.unmute()
    let host = CALayer()
    await MainActor.run { slot.attach(to: host) }
    await drainMain()
    #expect((290...310).contains(slot.sample().positionMs))
    await slot.mute()
    await slot.detach()
    await drainMain()
    #expect((290...310).contains(slot.sample().positionMs))
    await slot.load(key: "second", route: route(Self.silentClip))
    await drainMain()
    #expect(slot.sample().positionMs == 0)
    await slot.unload()
  }

  @Test
  func inv_api_74_aFailedPlayerKeepsTheLastPositionOfItsLoadAndAnUnloadClearsIt() async {
    let dead = AVQueuePlayerSlot.sampledClock(failed: true, positionMs: 0, rate: 1, keptMs: 5883)
    #expect(dead.positionMs == 5883)
    #expect(dead.rate == 0)
    let live = AVQueuePlayerSlot.sampledClock(failed: false, positionMs: 120, rate: 1, keptMs: 5883)
    #expect(live.positionMs == 120)
    #expect(live.rate == 1)

    let log = PlayerEventLog()
    let slot = await makeSlot(log)
    await slot.load(key: "a", route: route(Self.silentClip))
    await log.wait(for: "ready")
    await slot.seek(positionMs: 300)
    await drainMain()
    #expect(slot.sample().positionMs > 0)

    await slot.unload()
    await drainMain()

    #expect(slot.sample().positionMs == 0)
  }

  @Test
  func muteAndUnmuteTouchOnlyThePlayerFlag() async throws {
    let slot = await makeSlot(PlayerEventLog())

    await slot.unmute()
    await drainMain()
    #expect(!slot.player.isMuted)
    await slot.mute()
    await drainMain()

    #expect(slot.player.isMuted)
    #expect(slot.player.volume == 1)
  }

#if canImport(UIKit)
  @Test
  func inv_api_73_a_slot_reloaded_for_a_new_key_reports_no_frame_before_the_new_items_frame() async throws {
    let server = try LocalHTTPServer()
    try await server.start()
    defer { server.stop() }
    let log = PlayerEventLog()
    let slot = await makeSlot(log)
    let window = await MainActor.run { () -> UIWindow in
      let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 200, height: 200))
      window.rootViewController = UIViewController()
      window.makeKeyAndVisible()
      return window
    }
    let host = await MainActor.run { window.rootViewController!.view.layer }
    await slot.load(key: "a", route: route(Self.silentClip), generation: 1)
    await MainActor.run { slot.attach(to: host) }
    await slot.play()
    await log.wait(for: "visualReady")
    #expect(log.generations("visualReady") == [1])

    await slot.load(key: "b", route: route(server.url("/hang")), generation: 2)
    await drainMain()

    #expect(!log.generations("visualReady").contains(2))
    #expect(slot.sample().frameRendered == false)

    await slot.load(key: "c", route: route(Self.silentClip), generation: 3)
    await eventually("visualReady for generation 3") { log.generations("visualReady").contains(3) }
    #expect(slot.sample().frameRendered)
    withExtendedLifetime(window) {}
  }
#endif

  @Test
  func routeHeadersReachTheOrigin() async throws {
    let server = try LocalHTTPServer()
    try await server.start()
    defer { server.stop() }
    let log = PlayerEventLog()
    let slot = await makeSlot(log)
    var requests = server.requests.makeAsyncIterator()

    await slot.load(key: "remote", route: route(server.url("/headers"), headers: ["X-Test": "1"]))
    _ = await requests.next()

    #expect(server.headers(of: "/headers")["x-test"] == "1")
  }

  @Test
  func unplayableSourceReportsFailed() async throws {
    let log = PlayerEventLog()
    let slot = await makeSlot(log)

    await slot.load(key: "missing", route: route("file:///nonexistent/clip.mp4"))
    await log.wait(for: "failed 0")

    #expect(log.count("ready") == 0)
    let detail = try #require(log.failureDetails.first)
    #expect(detail.range(of: #"\[\S+#-?\d+"#, options: .regularExpression) != nil, "detail \(detail)")
  }

  @Test
  func failureDetailCarriesTheErrorDomainAndCodeAndTheUnderlyingError() {
    let underlying = NSError(domain: "NSOSStatusErrorDomain", code: -12938)
    let error = NSError(domain: "AVFoundationErrorDomain", code: -11800, userInfo: [NSUnderlyingErrorKey: underlying])

    #expect(AVQueuePlayerSlot.failureDetail(error, nil).hasSuffix("[AVFoundationErrorDomain#-11800, NSOSStatusErrorDomain#-12938]"))
    #expect(AVQueuePlayerSlot.failureDetail(NSError(domain: "D", code: 3), nil).hasSuffix("[D#3]"))
    #expect(AVQueuePlayerSlot.failureDetail(nil, nil) == "failed")
  }

  @Test
  func coreAttachPutsTheLayerInTheRegisteredViewAndDetachTakesItOut() async throws {
    let hosts = HostLayers()
    let factory = AVQueuePlayerSlotFactory(startMuted: true, slots: LoadedSlots(), hosts: hosts)
    let slot = await factory.makeSlot(3)
    let host = CALayer()
    let token = hosts.register(host)

    await slot.attach(viewToken: token)
    await drainMain()
    #expect(host.sublayers == [slot.layer])
    #expect(slot.sample().viewAttached)
    await slot.detach()
    await drainMain()

    #expect(host.sublayers == nil)
    #expect(!slot.sample().viewAttached)
  }

  @Test(arguments: [(true, 0), (false, 1)])
  func endOfClipIsReportedOnlyWhenNotLooping(looping: Bool, endedEvents: Int) async throws {
    let log = PlayerEventLog()
    let slot = await makeSlot(log)
    await slot.load(key: "clip", route: route(Self.silentClip, looping: looping), generation: 7)
    await log.wait(for: "ready")

    NotificationCenter.default.post(name: .AVPlayerItemDidPlayToEndTime, object: slot.loadedItem)
    await drainMain()
    await drainMain()

    #expect(log.count("ended") == endedEvents)
    #expect(log.generations("ended") == (looping ? [] : [7]))
    #expect(slot.sample().isLooping == looping)
    #expect(slot.player.actionAtItemEnd == (looping ? .advance : .pause))
  }

  @Test
  func aLoopingClipSwitchedToOneShotEndsOnceAndStopsAtItsEnd() async throws {
    let log = PlayerEventLog()
    let slot = await makeSlot(log)
    await slot.load(key: "clip", route: route(Self.silentClip, looping: true), generation: 7)
    await log.wait(for: "ready")

    await slot.apply(command: .looping(looping: false))
    await drainMain()
    NotificationCenter.default.post(name: .AVPlayerItemDidPlayToEndTime, object: slot.loadedItem)
    await drainMain()
    await drainMain()

    #expect(log.generations("ended") == [7])
    #expect(slot.player.actionAtItemEnd == .pause)
    #expect(slot.player.items().count == 1)
    #expect(slot.sample().isLooping == false)
  }

  @Test
  func theProgressIsOneWhenTheEndIsReportedWhereverThePlayheadStopped() async throws {
    let log = PlayerEventLog()
    let slots = LoadedSlots()
    let slot = await makeSlot(log, slots: slots)
    await slot.load(key: "clip", route: route(Self.silentClip))
    await log.wait(for: "ready")
    let values = ProgressValues()
    let stream = await MainActor.run { slots.progress.stream(for: "clip") }
    let collecting = Task { for await value in stream { values.append(value) } }

    NotificationCenter.default.post(name: .AVPlayerItemDidPlayToEndTime, object: slot.loadedItem)
    await log.wait(for: "ended")
    await drainMain()
    await drainMain()
    collecting.cancel()

    #expect(values.all.last == 1)
  }

  @Test(arguments: [(true, 2), (false, 1)])
  func aLoopingClipKeepsTheNextRoundQueued(looping: Bool, queued: Int) async throws {
    let log = PlayerEventLog()
    let slot = await makeSlot(log)
    await slot.load(key: "clip", route: route(Self.silentClip, looping: looping))
    await log.wait(for: "ready")
    await drainMain()
    let first = slot.loadedItem

    #expect(slot.player.items().count == queued)
    guard looping else { return }

    await MainActor.run { slot.player.advanceToNextItem() }
    await drainMain()
    await drainMain()

    #expect(slot.loadedItem !== first)
    #expect(slot.player.items().count == queued)
  }

  @Test
  func seekMovesThePlayhead() async throws {
    let log = PlayerEventLog()
    let slot = await makeSlot(log)
    let observer = await MainActor.run { slot.player.addPeriodicTimeObserver(forInterval: CMTime(seconds: 0.025, preferredTimescale: 600), queue: .main) { _ in TestSignal.shared.fire() } }
    await slot.load(key: "clip", route: route(Self.silentClip))
    await log.wait(for: "ready")

    await slot.seek(positionMs: 300)

    await eventually("the playhead reached 0.29 s") { await MainActor.run { slot.player.currentTime().seconds >= 0.29 } }
    await MainActor.run { slot.player.removeTimeObserver(observer) }
  }

  @Test
  func inv_idle_05_a_slot_sample_reads_the_live_playhead_without_a_periodic_observer() async {
    let log = PlayerEventLog()
    let slot = await makeSlot(log)
    let observer = await MainActor.run { slot.player.addPeriodicTimeObserver(forInterval: CMTime(seconds: 0.025, preferredTimescale: 600), queue: .main) { _ in TestSignal.shared.fire() } }
    await slot.load(key: "clip", route: route(Self.silentClip))
    await log.wait(for: "ready")

    await slot.seek(positionMs: 300)

    await eventually("sample() reports the sought position") { slot.sample().positionMs >= 290 }
    await slot.seek(positionMs: 0)
    await eventually("sample() reports the rewind") { slot.sample().positionMs < 50 }
    await slot.play()
    await eventually("sample() advances between player events") { slot.sample().positionMs >= 80 }
    await slot.pause()
    await eventually("the player is paused") { await MainActor.run { slot.player.timeControlStatus == .paused } }
    let paused = slot.sample().positionMs
    #expect(slot.sample().positionMs == paused)
    await slot.setRate(rate: 2)
    await slot.play()
    await eventually("sample() advances after a rate change") { slot.sample().positionMs > paused + 40 }
    await MainActor.run { slot.player.removeTimeObserver(observer) }
  }

  @Test
  func inv_idle_05_a_paused_looping_slot_keeps_its_position_and_restarts_at_zero_on_the_next_round() async {
    let log = PlayerEventLog()
    let slot = await makeSlot(log)
    await slot.load(key: "clip", route: route(Self.silentClip, looping: true))
    await log.wait(for: "ready")
    await slot.seek(positionMs: 300)
    #expect((290...310).contains(slot.sample().positionMs))
    let queued = await MainActor.run { () -> ObjectIdentifier? in
      let items = slot.player.items()
      return items.count > 1 ? ObjectIdentifier(items[1]) : nil
    }
    #expect(queued != nil)

    await MainActor.run { slot.player.advanceToNextItem() }
    await eventually("the queued round is the loaded item") { await MainActor.run { slot.loadedItem.map(ObjectIdentifier.init) == queued } }
    await eventually("the queued round is the current item") { await MainActor.run { slot.player.currentItem.map(ObjectIdentifier.init) == queued } }
    await eventually("the next round is loaded") { await MainActor.run { slot.player.currentItem?.status == .readyToPlay } }
    await eventually("the next round starts at zero") { slot.sample().positionMs == 0 }

    #expect(await MainActor.run { slot.loadedItem.map(ObjectIdentifier.init) == queued })
    #expect(await MainActor.run { slot.player.currentItem.map(ObjectIdentifier.init) == queued })
    #expect(slot.sample().isLooping)
    #expect(log.count("ended") == 0)
    await slot.seek(positionMs: 300)
    #expect((290...310).contains(slot.sample().positionMs))
    await slot.unload()
  }

  @Test
  func inv_idle_05_a_replacement_that_is_not_ready_reports_no_position_from_the_old_item() async {
    let log = PlayerEventLog()
    let slot = await makeSlot(log)
    await slot.load(key: "a", route: route(Self.silentClip))
    await log.wait(for: "ready")
    await slot.seek(positionMs: 300)
    #expect((290...310).contains(slot.sample().positionMs))

    await slot.load(key: "b", route: route("http://192.0.2.1/never.mp4"))
    await drainMain()
    #expect(await MainActor.run { slot.player.currentItem?.status } == .unknown)
    #expect(slot.sample().positionMs == 0)
    #expect(slot.sample().durationMs == nil)

    let pending = Task { await slot.seek(positionMs: 300) }
    await eventually("the seek waits for the item") { await MainActor.run { slot.isSeeking } }
    await slot.unmute()
    await drainMain()
    #expect(await MainActor.run { slot.player.currentItem?.status } == .unknown)
    #expect(slot.sample().positionMs == 0)
    #expect(slot.sample().durationMs == nil)

    await slot.unload()
    await pending.value
    #expect(slot.sample().positionMs == 0)
  }

  @Test
  func aSeekFinishesOnThePlayerBeforeTheNextCommandOfTheLaneRuns() async {
    let log = PlayerEventLog()
    let slot = await makeSlot(log)
    await slot.load(key: "clip", route: route(Self.silentClip))
    await log.wait(for: "ready")
    await slot.play()
    await log.wait(for: "ended")
    await slot.pause()
    #expect(slot.sample().positionMs > 0)

    await slot.seek(positionMs: 0)

    #expect(slot.sample().positionMs == 0)
    await slot.play()
    await eventually("the replay from the start ended again") { log.count("ended") == 2 }
  }

  @Test
  func aSeekAndAPlayIssuedBeforeTheItemIsReadyStartPlaybackFromTheSoughtPosition() async {
    let log = PlayerEventLog()
    let slot = await makeSlot(log)
    let observer = await MainActor.run { slot.player.addPeriodicTimeObserver(forInterval: CMTime(seconds: 0.025, preferredTimescale: 600), queue: .main) { _ in TestSignal.shared.fire() } }
    await slot.load(key: "clip", route: route(Self.silentClip))

    await slot.seek(positionMs: 300)
    await slot.play()
    await log.wait(for: "ready")

    await eventually("playback runs from the sought position") { slot.sample().positionMs >= 290 }
    await MainActor.run { slot.player.removeTimeObserver(observer) }
  }

  @Test
  func aCancelledOrUnloadedSeekOfAnItemThatNeverGetsReadyReturnsAndLeavesTheSlotFree() async {
    let log = PlayerEventLog()
    let slot = await makeSlot(log)
    let stuck = route("http://192.0.2.1/never.mp4")
    await slot.load(key: "a", route: stuck)
    let cancelled = Task { await slot.seek(positionMs: 300) }
    await eventually("the seek waits for the item") { await MainActor.run { slot.player.currentItem?.status == .unknown } }
    cancelled.cancel()
    await cancelled.value

    await slot.load(key: "b", route: stuck)
    let unloaded = Task { await slot.seek(positionMs: 300) }
    await drainMain()
    await slot.unload()
    await unloaded.value

    await slot.load(key: "c", route: route(Self.silentClip))
    await log.wait(for: "ready")
    await slot.seek(positionMs: 300)
    #expect(slot.sample().positionMs >= 290)
  }

  private final class CountingSeekWait: SeekWait, @unchecked Sendable {
    private(set) var nativeCancels = 0
    override func cancelNative() {
      nativeCancels += 1
      super.cancelNative()
    }
  }

  @Test
  func aLateCancelOfAnOldSeekNeverCancelsTheNativeSeekOfTheNewOne() async {
    let log = PlayerEventLog()
    let slot = await makeSlot(log)
    await slot.load(key: "clip", route: route(Self.silentClip))
    await log.wait(for: "ready")
    let old = CountingSeekWait(positionMs: 100)
    let current = CountingSeekWait(positionMs: 300)

    await MainActor.run {
      slot.beginSeek(old)
      slot.beginSeek(current)
      slot.cancelSeek(old)
    }
    #expect(old.nativeCancels == 0 && current.nativeCancels == 0)
    await MainActor.run { slot.cancelSeek(current) }
    #expect(current.nativeCancels == 1)

    await slot.seek(positionMs: 300)
    #expect(slot.sample().positionMs >= 290)
  }

  @MainActor
  @Test
  func inv_audio_03_anEndedAudioStopsAtTheStartAndALaterSeekSurvivesARepeatedEnd() {
    let places = RecordingPlaces()
    let audio = AudioPlayback(item: MediaItem(kind: .audio, url: "note", headers: [:], cover: nil, blurHash: nil, strategy: .window), playing: false, places: places)
    audio.refresh(progress: 1)

    audio.follow(.ended)
    #expect(audio.progress == 0)
    audio.seek(to: 0.5)
    audio.follow(.ended)
    #expect(audio.progress == 0.5)
  }

  @Test(arguments: [
    (["X-Test": "1"], true, ["AVURLAssetHTTPHeaderFieldsKey", "AVURLAssetOverrideMIMETypeKey"]),
    (["X-Test": "1"], false, ["AVURLAssetHTTPHeaderFieldsKey"]),
    ([:], true, ["AVURLAssetOverrideMIMETypeKey"]),
    ([:], false, [])
  ])
  func assetOptionsFollowTheRoute(headers: [String: String], hls: Bool, keys: [String]) {
    let options = AVQueuePlayerSlot.assetOptions(for: route("https://o.test/a", headers: headers, hls: hls))

    #expect(Set(options?.keys.map { $0 } ?? []) == Set(keys))
  }

  @MainActor
  @Test
  func inv_audio_03_seekOnAnUnloadedAudioShowsTheFractionAtOnceAndLeavesTheDurationToTheCore() {
    let places = RecordingPlaces()
    let audio = AudioPlayback(item: MediaItem(kind: .audio, url: "note", headers: [:], cover: nil, blurHash: nil, strategy: .window), playing: false, places: places)

    audio.seek(to: 0.5)

    #expect(audio.progress == 0.5)
  }
}

private final class ProgressValues: @unchecked Sendable {
  private let lock = NSLock()
  private var recorded: [Double] = []

  var all: [Double] { lock.withLock { recorded } }

  func append(_ value: Double) { lock.withLock { recorded.append(value) } }
}
