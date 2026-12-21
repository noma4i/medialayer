import AVFoundation
import MediaLayer
import MediaLayerUI
import SwiftUI
import UIKit

/// Diagnostics of MediaResetTests: what the player that holds the key gives at each system and library signal.
/// System lines are written on the posting thread. The observers exist before the layer opens, so before those of the library.
final class ResetLog: ObservableObject, @unchecked Sendable {
  static let shared = ResetLog()
  @Published private(set) var text = "empty"

  private let lock = NSLock()
  private let started = ProcessInfo.processInfo.systemUptime
  private var lines: [String] = []
  private var key = ""
  private weak var slots: LoadedSlots?
  private weak var followed: AVQueuePlayer?
  private var observations: [NSKeyValueObservation] = []

  private init() {
    let events: [(String, Notification.Name)] = [
      ("servicesLost", AVAudioSession.mediaServicesWereLostNotification),
      ("servicesReset", AVAudioSession.mediaServicesWereResetNotification),
      ("didEnterBackground", UIApplication.didEnterBackgroundNotification),
      ("willEnterForeground", UIApplication.willEnterForegroundNotification),
      ("didBecomeActive", UIApplication.didBecomeActiveNotification),
    ]
    for (name, notification) in events {
      _ = NotificationCenter.default.addObserver(forName: notification, object: nil, queue: nil) { [unowned self] _ in self.record(name) }
    }
  }

  func watch(_ slots: LoadedSlots, key: String) {
    lock.withLock {
      self.slots = slots
      self.key = key
    }
  }

  func record(_ event: String) {
    let ms = Int((ProcessInfo.processInfo.systemUptime - started) * 1000)
    let line = "\(event) t=\(ms) \(facts())"
    let joined = lock.withLock {
      lines = Array((lines + [line]).suffix(40))
      return lines.joined(separator: " | ")
    }
    DispatchQueue.main.async { [self] in
      text = joined
      follow()
    }
  }

  private func heldSlot() -> AVQueuePlayerSlot? {
    let (slots, key) = lock.withLock { (self.slots, self.key) }
    return slots?.slot(for: key)
  }

  private func facts() -> String {
    guard let slot = heldSlot() else { return "slot=none" }
    let player = slot.player
    let seconds = player.currentTime().seconds
    let object = String(UInt(bitPattern: ObjectIdentifier(slot).hashValue), radix: 16).suffix(5)
    return "slot=\(slot.id)/\(object) player=\(player.status.rawValue) item=\(player.currentItem.map { "\($0.status.rawValue)" } ?? "none")"
      + " control=\(player.timeControlStatus.rawValue) time=\(seconds.isFinite ? Int(seconds * 1000) : -1) sample=\(slot.sample().positionMs)"
  }

  /// KVO of the player of the held slot, moved when another player holds the key. Main only.
  private func follow() {
    guard let player = heldSlot()?.player, player !== followed else { return }
    followed = player
    observations = [
      player.observe(\.currentItem) { [weak self] _, _ in DispatchQueue.main.async { self?.record("currentItem") } },
      player.observe(\.timeControlStatus) { [weak self] _, _ in DispatchQueue.main.async { self?.record("timeControlStatus") } },
    ]
  }
}

/// The scenario of INV-AUDIO-121 for MediaResetTests: one looping sound in a `playUrl` player, `play()` only from the button.
/// Every text follows a push signal of the library or of the system; nothing is polled.
struct MediaResetView: View {
  // Read at the init of the view, so the log observes before the layer opens.
  @ObservedObject private var log = ResetLog.shared
  @State private var player: MediaPlayer?
  @State private var slots: LoadedSlots?
  @State private var key = ""
  @State private var state = PlaybackState(playing: false, wish: false, reason: nil, refused: nil, attempt: 0)
  @State private var plays = 0
  @State private var failures = 0
  @State private var lastFailure = ""
  @State private var resets = 0
  @State private var position = "none"
  @State private var error = ""

  var body: some View {
    VStack(spacing: 12) {
      value("reset-playing", "\(state.playing)")
      value("reset-wish", "\(state.wish)")
      value("reset-reason", state.reason.map { "\($0)" } ?? "none")
      value("reset-plays", "\(plays)")
      value("reset-failures", failures == 0 ? "0" : "\(failures) \(lastFailure)")
      value("reset-resets", "\(resets)")
      value("reset-position", position)
      if !error.isEmpty { value("reset-error", error) }
      button("reset-play") {
        plays += 1
        try player?.play()
      }
      button("reset-pause") { try player?.pause() }
      button("reset-sample") { position = sample() }
      // Cut on screen, whole in the accessibility label.
      Text(log.text)
        .font(.system(size: 7, design: .monospaced))
        .lineLimit(6)
        .accessibilityIdentifier("reset-log")
    }
    .padding()
    .task { await open() }
    .task {
      for await failure in Media.failures {
        failures += 1
        lastFailure = "\(failure.source) \(failure.domain)#\(failure.code)"
      }
    }
    .onReceive(NotificationCenter.default.publisher(for: AVAudioSession.mediaServicesWereResetNotification).receive(on: RunLoop.main)) { _ in
      resets += 1
    }
  }

  private func value(_ id: String, _ text: String) -> some View {
    HStack {
      Text(id.dropFirst("reset-".count))  // without the prefix, so the id matches the value alone
      Spacer()
      Text(text).accessibilityIdentifier(id)
    }
    .font(.system(size: 13, design: .monospaced))
  }

  private func button(_ id: String, _ action: @escaping () throws -> Void) -> some View {
    Button(id) {
      do { try action() } catch { self.error = "\(id): \(error)" }
    }
    .accessibilityIdentifier(id)
    .disabled(player == nil)
  }

  /// The clock of the AVPlayer that holds the sound, in ms: the real player time, not an estimate. -1 = no player holds it.
  private func sample() -> String {
    guard let seconds = slots?.slot(for: key)?.player.currentTime().seconds, seconds.isFinite else { return "-1" }
    return "\(Int(seconds * 1000))"
  }

  private func open() async {
    guard player == nil else { return }
    do {
      let layer = try await ProbeApp.opening.value
      // `.video` is the only kind that loops; the file has sound only.
      let source = MediaItem(kind: .video, url: try Self.tone().absoluteString, headers: [:], cover: nil, blurHash: nil, strategy: .window)
      let opened = try await layer.playUrl(source: source)
      slots = LoadedSlots.of(layer)
      key = layer.cacheKey(url: source.url, headers: source.headers)
      ResetLog.shared.watch(LoadedSlots.of(layer), key: key)
      player = opened
      for await next in opened.states {
        state = next
        ResetLog.shared.record("state playing=\(next.playing) wish=\(next.wish) reason=\(next.reason.map { "\($0)" } ?? "none")")
      }
    } catch {
      self.error = "open: \(error)"
    }
  }

  /// 60 s of a quiet 440 Hz tone, mono 16 bit WAV, written once to the temporary folder, 1 s per chunk.
  /// Longer than a test, so the player clock never wraps in it.
  private static func tone() throws -> URL {
    let url = FileManager.default.temporaryDirectory.appendingPathComponent("probe-reset-tone-60s.wav")
    guard !FileManager.default.fileExists(atPath: url.path) else { return url }
    let rate = 44_100
    let seconds = 60
    let samples = rate * seconds
    var data = Data()
    func add<T: FixedWidthInteger>(_ value: T) { withUnsafeBytes(of: value.littleEndian) { data.append(contentsOf: $0) } }
    data.append(contentsOf: "RIFF".utf8)
    add(UInt32(36 + samples * 2))
    data.append(contentsOf: "WAVEfmt ".utf8)
    add(UInt32(16))
    add(UInt16(1))  // PCM
    add(UInt16(1))  // mono
    add(UInt32(rate))
    add(UInt32(rate * 2))
    add(UInt16(2))
    add(UInt16(16))
    data.append(contentsOf: "data".utf8)
    add(UInt32(samples * 2))
    // The whole file appears under its name only when complete.
    let part = url.appendingPathExtension("part")
    try data.write(to: part)
    let file = try FileHandle(forWritingTo: part)
    try file.seekToEnd()
    for second in 0..<seconds {
      data.removeAll(keepingCapacity: true)
      for index in second * rate..<(second + 1) * rate {
        add(Int16(sin(Double(index) * 2 * .pi * 440 / Double(rate)) * 0.05 * Double(Int16.max)))
      }
      try file.write(contentsOf: data)
    }
    try file.close()
    try FileManager.default.moveItem(at: part, to: url)
    return url
  }
}
