import AVFoundation
import Foundation
import MediaLayer

@MainActor
final class PlaybackProgress {
  private final class Demand {
    weak var slot: AVQueuePlayerSlot?
    var player: AVPlayer?
    var observer: Any?
    var consumers: [UUID: AsyncStream<Double>.Continuation] = [:]
    /// Consumers that fall back to zero when no position of the current slot stands behind their last value.
    var resetting: Set<UUID> = []
    var reporters: [UUID: AsyncStream<PlayheadReport>.Continuation] = [:]
    var last: Double?
    var previousMs: UInt64?

    func stopObservingTime() {
      if let observer { player?.removeTimeObserver(observer) }
      observer = nil
    }

    func stop() {
      stopObservingTime()
      player = nil
      slot = nil
    }

    deinit {
      if let player, let observer {
        DispatchQueue.main.async { player.removeTimeObserver(observer) }
      }
    }
  }

  private unowned let slots: LoadedSlots
  private var demands: [String: Demand] = [:]
  private(set) var samples = 0
  var producerCount: Int { demands.values.filter { $0.slot != nil }.count }
  var periodicObserverCount: Int { demands.values.filter { $0.observer != nil }.count }

  init(slots: LoadedSlots) { self.slots = slots }

  func stream(for key: String, resetsOnSlotLoss: Bool = false) -> AsyncStream<Double> {
    let id = UUID()
    let pair = AsyncStream<Double>.makeStream(bufferingPolicy: .bufferingNewest(1))
    let demand = demands[key] ?? Demand()
    demands[key] = demand
    demand.consumers[id] = pair.continuation
    if resetsOnSlotLoss { demand.resetting.insert(id) }
    if let last = demand.last { pair.continuation.yield(last) }
    pair.continuation.onTermination = { [weak self] _ in
      Task { @MainActor in self?.remove(id, key: key) }
    }
    changed(key)
    return pair.stream
  }

  func reports(for key: String) -> AsyncStream<PlayheadReport> {
    let id = UUID()
    let pair = AsyncStream<PlayheadReport>.makeStream(bufferingPolicy: .bufferingNewest(1))
    let demand = demands[key] ?? Demand()
    demands[key] = demand
    demand.reporters[id] = pair.continuation
    pair.continuation.onTermination = { [weak self] _ in
      Task { @MainActor in self?.remove(id, key: key) }
    }
    changed(key)
    return pair.stream
  }

  func changed(_ key: String) {
    guard let demand = demands[key] else { return }
    let slot = slots.slot(for: key)
    let replaced = demand.slot !== slot
    if replaced {
      demand.stop()
      demand.last = nil
      demand.previousMs = nil
      demand.slot = slot
      demand.player = slot?.player
    }
    if slot?.player.timeControlStatus != .playing {
      demand.stopObservingTime()
    } else if demand.observer == nil {
      demand.observer = slot?.player.addPeriodicTimeObserver(forInterval: CMTime(value: 1, timescale: 10), queue: .main) { [weak self] _ in
        MainActor.assumeIsolated { self?.emit(key) }
      }
    }
    emit(key)
    // A slot that died before this call leaves nothing to compare with, so no slot counts on its own.
    if slot == nil || (replaced && demand.last == nil) {
      for id in demand.resetting { demand.consumers[id]?.yield(0) }
    }
  }

  /// A position behind the previous one while the player plays and no seek is in flight is the loop wrap: the ring jumps, it does not wait.
  static func wrapped(previousMs: UInt64?, positionMs: UInt64, playing: Bool, seeking: Bool) -> Bool {
    guard let previousMs, playing, !seeking else { return false }
    return positionMs < previousMs
  }

  private func emit(_ key: String) {
    guard let demand = demands[key], let slot = demand.slot else { return }
    samples += 1
    let sample = slot.sample()
    let playing = slot.player.timeControlStatus == .playing
    let wrapped = Self.wrapped(previousMs: demand.previousMs, positionMs: sample.positionMs, playing: playing, seeking: slot.isSeeking)
    demand.previousMs = sample.positionMs
    if !demand.reporters.isEmpty {
      let report = PlayheadReport(
        positionMs: sample.positionMs,
        durationMs: sample.durationMs ?? 0,
        atMs: UInt64(Date().timeIntervalSince1970 * 1000),
        rate: Double(slot.player.rate),
        playing: playing,
        jump: wrapped,
        settling: slot.isSeeking
      )
      for reporter in demand.reporters.values { reporter.yield(report) }
    }
    guard let value = VideoProgress.fraction(positionMs: sample.positionMs, durationMs: sample.durationMs), demand.last != value else { return }
    demand.last = value
    for consumer in demand.consumers.values { consumer.yield(value) }
  }

  private func remove(_ id: UUID, key: String) {
    guard let demand = demands[key] else { return }
    demand.consumers[id] = nil
    demand.resetting.remove(id)
    demand.reporters[id] = nil
    if demand.consumers.isEmpty && demand.reporters.isEmpty {
      demand.stop()
      demands[key] = nil
    }
  }
}
