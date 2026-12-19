import AVFoundation
import Foundation
import MediaLayer
import ObjectiveC
import Testing
@testable import MediaLayerUI

private final class ThreadCalls: @unchecked Sendable {
  private struct Call {
    weak var object: AnyObject?
    let onMain: Bool
  }

  private let lock = NSLock()
  private var values: [Call] = []

  func all(for object: AnyObject) -> [Bool] { lock.withLock { values.filter { $0.object === object }.map(\.onMain) } }
  func record(_ object: AnyObject) { lock.withLock { values.append(Call(object: object, onMain: Thread.isMainThread)) } }
}

private final class StageClock: @unchecked Sendable {
  private let lock = NSLock()
  private var entered: ContinuousClock.Instant?
  private var returned: ContinuousClock.Instant?
  private var registered: ContinuousClock.Instant?
  private var maxMainDelay: Duration = .zero

  func enter() { lock.withLock { if entered == nil { entered = .now } } }
  func finish() { lock.withLock { if returned == nil { returned = .now } } }
  func register() { lock.withLock { if registered == nil { registered = .now } } }
  func delayed(_ delay: Duration) { lock.withLock { maxMainDelay = max(maxMainDelay, delay) } }

  func report(from start: ContinuousClock.Instant) -> String {
    lock.withLock {
      func ms(_ instant: ContinuousClock.Instant?) -> String {
        guard let instant else { return "never" }
        let parts = (instant - start).components
        return String(parts.seconds * 1000 + parts.attoseconds / 1_000_000_000_000_000)
      }
      let delay = maxMainDelay.components
      let delayMs = delay.seconds * 1000 + delay.attoseconds / 1_000_000_000_000_000
      return "stages: visible at 0, create entered \(ms(entered)), create returned \(ms(returned)), slot registered \(ms(registered)), max main delay \(delayMs)"
    }
  }
}

private final class TracedSlotFactory: PlayerSlotFactory, @unchecked Sendable {
  private let real: AVQueuePlayerSlotFactory
  private let clock: StageClock

  init(real: AVQueuePlayerSlotFactory, clock: StageClock) {
    self.real = real
    self.clock = clock
  }

  func create(slot: UInt32) async -> CreatedPlayer {
    clock.enter()
    let created = await real.create(slot: slot)
    clock.finish()
    return created
  }
}

@Suite(.serialized, .timeLimit(.minutes(1)))
struct SlotThreadTests {
  @Test
  func inv_api_33_sample_does_not_wait_for_create() async throws {
    let calls = ThreadCalls()
    let selector = NSSelectorFromString("setVideoGravity:")
    let method = try #require(class_getInstanceMethod(AVPlayerLayer.self, selector))
    let original = method_getImplementation(method)
    typealias Setter = @convention(c) (AnyObject, Selector, NSString) -> Void
    let intercept: @convention(block) (AnyObject, NSString) -> Void = { object, gravity in
      calls.record(object)
      unsafeBitCast(original, to: Setter.self)(object, selector, gravity)
    }
    let replacement = imp_implementationWithBlock(intercept)
    method_setImplementation(method, replacement)
    defer {
      method_setImplementation(method, original)
      imp_removeBlock(replacement)
    }
    let slots = LoadedSlots()
    let factory = AVQueuePlayerSlotFactory(startMuted: true, slots: slots)
    let stages = StageClock()
    let traced = TracedSlotFactory(real: factory, clock: stages)
    let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    let media = try MediaLayer.open(config: OpenConfig(
      dir: directory.path,
      fetcher: URLSessionFetcher(),
      settings: UserDefaultsSettings(defaults: UserDefaults(suiteName: UUID().uuidString)!),
      slots: traced,
      device: DeviceMemory(totalMb: 4096, heapClassMb: nil, lowRam: false),
      defaults: defaultLimits(),
      pool: defaultPoolSettings(), audioFocus: .exclusive
    ))
    factory.events.bind(media.playerEvents())
    let url = Bundle.module.url(forResource: "silent", withExtension: "mp4", subdirectory: "Fixtures")!.absoluteString
    let start = ContinuousClock.now
    let probe = Task.detached {
      let clock = ContinuousClock()
      while !Task.isCancelled {
        try? await Task.sleep(for: .milliseconds(50))
        let asked = clock.now
        await MainActor.run {}
        stages.delayed(clock.now - asked)
      }
    }
    media.visible(source: MediaItem(kind: .video, url: url, headers: [:], cover: nil, blurHash: nil, strategy: .window), visible: true)
    let created = await waits(timeout: .seconds(5)) {
      let found = slots.slot(for: url) != nil
      if found { stages.register() }
      return found
    }
    probe.cancel()
    if !created { Issue.record("never became true within 5 seconds: the core creates and loads the native slot; \(stages.report(from: start))") }
    let slot = try #require(slots.slot(for: url))
    let layer = await MainActor.run { slot.layer }
    #expect(!calls.all(for: layer).isEmpty)
    #expect(calls.all(for: layer).allSatisfy { $0 }, "native initialization ran outside main")
    let sampleCalls = ThreadCalls()
    let itemSelector = NSSelectorFromString("currentItem")
    let itemMethod = try #require(class_getInstanceMethod(AVPlayer.self, itemSelector))
    let originalItem = method_getImplementation(itemMethod)
    typealias Getter = @convention(c) (AnyObject, Selector) -> AnyObject?
    let player = slot.player
    let read: @convention(block) (AnyObject) -> AnyObject? = { object in
      sampleCalls.record(object)
      return unsafeBitCast(originalItem, to: Getter.self)(object, itemSelector)
    }
    let replacementItem = imp_implementationWithBlock(read)
    method_setImplementation(itemMethod, replacementItem)
    let sample = await Task.detached { slot.sample() }.value
    method_setImplementation(itemMethod, originalItem)
    imp_removeBlock(replacementItem)
    #expect(sample.positionMs == 0)
    #expect(sampleCalls.all(for: player).allSatisfy { $0 }, "sample read the native player outside main")
    media.releaseOwned()
    factory.events.bind(nil)
  }
}
