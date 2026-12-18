#if canImport(UIKit)
import MediaLayer
import MediaLayerTesting
import Nuke
import SwiftUI
import Testing
import UIKit
@testable import MediaLayerUI

private func png(left: UIColor, right: UIColor) -> Data {
  let format = UIGraphicsImageRendererFormat()
  format.scale = 1
  return UIGraphicsImageRenderer(size: CGSize(width: 32, height: 32), format: format).pngData { context in
    left.setFill()
    context.fill(CGRect(x: 0, y: 0, width: 16, height: 32))
    right.setFill()
    context.fill(CGRect(x: 16, y: 0, width: 16, height: 32))
  }
}

@MainActor
private func pixel(of host: UIView, x: CGFloat) -> [UInt8] {
  var pixel = [UInt8](repeating: 0, count: 4)
  let context = CGContext(
    data: &pixel, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 4,
    space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
  )!
  context.translateBy(x: -x, y: -host.bounds.midY)
  host.layer.render(in: context)
  return pixel
}

@MainActor
private func until(_ condition: String, _ holds: () -> Bool) async {
  let end = Date().addingTimeInterval(5)
  while !holds() {
    guard Date() < end else {
      Issue.record("never became true within 5s: \(condition)")
      return
    }
    RunLoop.main.run(until: Date().addingTimeInterval(0.02))
    await Task.yield()
  }
}

@MainActor
private struct Rig {
  let places = RecordingPlaces()
  let context: MediaContext
  let remote = FakeOutgoingRemote()
  let clock = ManualOutgoingClock()
  let store: OutgoingStore
  let directory: URL
  let local: URL

  init() {
    ImageMemory.install(ImageCache(), on: places)
    context = MediaContext(places: places)
    directory = FileManager.default.temporaryDirectory.appendingPathComponent("outgoing-\(UUID().uuidString)", isDirectory: true)
    try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    store = OutgoingStore(directory: directory.appendingPathComponent("store"))
    local = directory.appendingPathComponent("photo.png")
    try? png(left: .red, right: .red).write(to: local)
    places.answer(local.absoluteString, with: png(left: .red, right: .red))
    OutgoingRuntime.shared.forgetAll()
    OutgoingRuntime.shared.use(remote: remote, clock: clock, store: store)
  }

  func remoteURL(_ name: String = UUID().uuidString) -> String {
    let url = "https://o.test/\(name).png"
    places.answer(url, with: png(left: .blue, right: .blue))
    return url
  }

  func show(_ item: OutgoingMedia, cover: OutgoingCover = .local) -> (UIHostingController<AnyView>, UIWindow) {
    let view = OutgoingMediaView(item).outgoingCover(cover).environment(\.mediaContext, context).frame(width: 32, height: 32)
    let host = UIHostingController(rootView: AnyView(view))
    let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 32, height: 32))
    window.rootViewController = host
    window.isHidden = false
    host.view.backgroundColor = .clear
    host.safeAreaRegions = []
    host.view.frame = window.bounds
    return (host, window)
  }

  func finish() {
    OutgoingRuntime.shared.forgetAll()
    try? FileManager.default.removeItem(at: directory)
  }
}

@MainActor
private func identifiers(in object: Any?) -> [String] {
  guard let object else { return [] }
  var found: [String] = []
  if let node = object as? NSObject, node.responds(to: Selector(("accessibilityIdentifier"))), let id = node.value(forKey: "accessibilityIdentifier") as? String, !id.isEmpty { found.append(id) }
  if let view = object as? UIView {
    for element in view.accessibilityElements ?? [] { found += identifiers(in: element) }
    for sub in view.subviews { found += identifiers(in: sub) }
  }
  if let element = object as? NSObject, !(object is UIView) {
    let count = element.accessibilityElementCount()
    if count != NSNotFound { for index in 0..<count { found += identifiers(in: element.accessibilityElement(at: index)) } }
    for child in (element.value(forKey: "accessibilityElements") as? [Any]) ?? [] { found += identifiers(in: child) }
  }
  return found
}

private final class FakeHours: @unchecked Sendable {
  var hour: UInt64 = 0
  var milliseconds: UInt64 { 1 + hour * 3_600_000 }
}

private final class HeldWork: @unchecked Sendable {
  private(set) var work: [@Sendable () -> Void] = []
  func add(_ next: @escaping @Sendable () -> Void) { work.append(next) }
  func run() {
    let due = work
    work = []
    for next in due { next() }
  }
}

private func times(in store: OutgoingStore, _ key: String) -> [String: UInt64]? {
  let meta = store.folder(for: key).appendingPathComponent("meta.json")
  return (try? Data(contentsOf: meta)).flatMap { try? JSONDecoder().decode([String: UInt64].self, from: $0) }
}

private func isBlank(_ pixel: [UInt8]) -> Bool { pixel[3] == 0 }
private func isRed(_ pixel: [UInt8]) -> Bool { pixel[0] > 200 && pixel[2] < 60 }
private func isBlue(_ pixel: [UInt8]) -> Bool { pixel[2] > 200 && pixel[0] < 60 }

extension GlobalMedia {
  @MainActor
  @Suite(.timeLimit(.minutes(3)))
  struct OutgoingMediaTests {
    @Test
    func inv_outgoing_02_a_forwarded_stream_folds_every_value_in_order_and_an_old_one_changes_nothing() async {
      let rig = Rig()
      defer { rig.finish() }
      let item = OutgoingMedia(key: "k02-stream", kind: .image, local: rig.local)
      let (progress, sending) = AsyncStream.makeStream(of: OutgoingUpload.self)
      sending.yield(.sending(progress: 0.6))
      sending.yield(.sending(progress: 0.3))
      sending.finish()
      await item.forward(uploads: progress)
      #expect(item.phase == .sending(progress: 0.6))

      let (finished, sent) = AsyncStream.makeStream(of: OutgoingUpload.self)
      sent.yield(.sending(progress: 0.9))
      sent.yield(.sent)
      sent.yield(.sending(progress: 0.4))
      sent.finish()
      await item.forward(uploads: finished)
      #expect(item.phase == .awaitingRemote)
    }

    @Test
    func inv_outgoing_12_no_frame_without_a_picture_from_sending_to_ready_with_a_remote_that_answers_late() async {
      let rig = Rig()
      defer { rig.finish() }
      let url = rig.remoteURL()
      rig.remote.hold(url)
      let item = OutgoingMedia(key: "k12", kind: .image, local: rig.local)
      let (host, window) = rig.show(item)
      defer { window.isHidden = true }
      await until("the local is drawn") { isRed(pixel(of: host.view, x: 16)) }

      item.forward(upload: .sending(progress: 0.5))
      item.remote = url
      var blank = 0
      for turn in 0..<60 {
        if turn == 30 { rig.remote.complete(url) }
        RunLoop.main.run(until: Date().addingTimeInterval(0.005))
        await Task.yield()
        let sample = pixel(of: host.view, x: 16)
        if !(isRed(sample) || isBlue(sample)) { blank += 1 }
      }
      await until("the item is ready") { item.phase == .ready }
      await until("the remote is drawn") { isBlue(pixel(of: host.view, x: 16)) }
      #expect(blank == 0)
    }

    @Test
    func inv_outgoing_19_a_late_local_is_taken_and_its_cover_is_ready_on_the_first_frame() async {
      let rig = Rig()
      defer { rig.finish() }
      let item = OutgoingMedia(key: "k19", kind: .image, local: nil, blurHash: "LEHV6nWB2yk8pyo0adR*.7kCMdnj")
      #expect(!item.hasLocal)
      let late = OutgoingMedia(key: "k19", kind: .image, local: rig.local)
      #expect(late.hasLocal && item.hasLocal)
      await until("the cover is decoded") { OutgoingRuntime.shared.entry(for: "k19")?.coverImage != nil }
      let (host, window) = rig.show(item, cover: .blurredLocal(radius: 4))
      defer { window.isHidden = true }
      #expect(identifiers(in: host.view).contains("outgoing.cover.blurred"))
      #expect(!isBlank(pixel(of: host.view, x: 16)))
    }

    @Test
    func inv_outgoing_19_missing_then_valid() async {
      let rig = Rig()
      defer { rig.finish() }
      let missing = rig.directory.appendingPathComponent("never-\(UUID().uuidString).png")
      let source = try? Data(contentsOf: rig.local)

      let first = OutgoingMedia(key: "k19-mv", kind: .image, local: missing)
      #expect(first.local == nil && !first.hasLocal, "a missing file at the first declaration is no local")
      let late = OutgoingMedia(key: "k19-mv-late", kind: .image)
      _ = OutgoingMedia(key: "k19-mv-late", kind: .image, local: missing)
      #expect(late.local == nil && !late.hasLocal, "a missing file at a late declaration is no local")
      #expect(rig.store.stored(for: "k19-mv") == nil && rig.store.stored(for: "k19-mv-late") == nil)
      let manager = FileManager.default
      let missingFolder = rig.store.folder(for: "k19-mv")
      #expect(!manager.fileExists(atPath: missingFolder.path), "a missing file leaves no key folder")
      #expect(!manager.fileExists(atPath: missingFolder.appendingPathComponent("meta.json").path), "a missing file leaves no meta.json")

      #expect(!OutgoingStore.isFile(URL(fileURLWithPath: "/dev/null")), "a device is not a regular file")
      #expect(!OutgoingStore.isFile(missing) && OutgoingStore.isFile(rig.local))
      let sourceDirectory = rig.directory.appendingPathComponent("dummy-source", isDirectory: true)
      try? manager.createDirectory(at: sourceDirectory, withIntermediateDirectories: true)
      let child = sourceDirectory.appendingPathComponent("child.txt")
      try? Data("dummy".utf8).write(to: child)
      let dirItem = OutgoingMedia(key: "k19-dir", kind: .image, local: sourceDirectory)
      let dirFolder = rig.store.folder(for: "k19-dir")
      #expect(!dirItem.hasLocal && dirItem.local == nil, "a directory is no local")
      #expect(!manager.fileExists(atPath: dirFolder.path), "a directory leaves no key folder")
      #expect(manager.fileExists(atPath: child.path), "the dummy child stays in the source")

      let valid = OutgoingMedia(key: "k19-mv", kind: .image, local: rig.local)
      await valid.prepareCover()
      #expect(first.hasLocal && valid.hasLocal, "the original handle sees the valid file")
      #expect(OutgoingRuntime.shared.entry(for: "k19-mv")?.coverImage != nil, "the cover of the valid file is decoded")
      try? FileManager.default.removeItem(at: rig.local)
      let held = rig.store.stored(for: "k19-mv")
      #expect(held != nil && first.local == held, "the original handle points at the kept file")
      #expect(held.flatMap { try? Data(contentsOf: $0) } == source, "the kept file is usable after the source is deleted")

      _ = OutgoingMedia(key: "k19-mv", kind: .image, local: missing)
      #expect(first.local == held && rig.store.stored(for: "k19-mv") == held, "a missing redeclaration cannot replace the valid file")

      OutgoingRuntime.shared.forgetAll()
      let rebuilt = OutgoingMedia(key: "k19-mv", kind: .image, local: missing)
      #expect(rebuilt.hasLocal && rebuilt.local == held, "a kept valid file survives an invalid path on a registry rebuild")
      let rebuiltDirectory = OutgoingMedia(key: "k19-mv", kind: .image, local: sourceDirectory)
      #expect(rebuiltDirectory.local == held, "a kept valid file survives a directory path")
    }

    @Test
    func inv_outgoing_13_the_blurred_local_is_blurred_only_before_ready_and_the_remote_is_sharp() async {
      let rig = Rig()
      defer { rig.finish() }
      let url = "https://o.test/sharp-\(UUID().uuidString).png"
      rig.places.answer(url, with: png(left: .blue, right: .blue))
      let split = rig.directory.appendingPathComponent("split.png")
      try? png(left: .red, right: .blue).write(to: split)
      rig.places.answer(split.absoluteString, with: png(left: .red, right: .blue))
      rig.remote.hold(url)
      let item = OutgoingMedia(key: "k13", kind: .image, local: split)
      let (host, window) = rig.show(item, cover: .blurredLocal(radius: 8))
      defer { window.isHidden = true }
      await until("the blurred cover is drawn from the local") {
        return isRed(pixel(of: host.view, x: 4)) && isBlue(pixel(of: host.view, x: 28)) && identifiers(in: host.view).contains("outgoing.cover.blurred")
      }
      #expect(!identifiers(in: host.view).contains("outgoing.cover.local"))

      item.remote = url
      rig.remote.complete(url)
      await until("the item is ready") { item.phase == .ready }
      await until("the sharp remote replaces it") { isBlue(pixel(of: host.view, x: 4)) && isBlue(pixel(of: host.view, x: 15)) }
      await until("the cover is gone") { !identifiers(in: host.view).contains { $0.hasPrefix("outgoing.cover.") } }
    }

    @Test
    func inv_outgoing_14_a_remote_failure_keeps_the_local_and_retry_reaches_ready() async {
      let rig = Rig()
      defer { rig.finish() }
      let url = rig.remoteURL()
      rig.remote.answer(url, .failed(status: 500, detail: "server"))
      let item = OutgoingMedia(key: "k14", kind: .image, local: rig.local)
      let (host, window) = rig.show(item)
      defer { window.isHidden = true }

      item.remote = url
      await until("the remote failed") { if case .failed(.remote) = item.phase { true } else { false } }
      #expect(isRed(pixel(of: host.view, x: 16)))
      #expect(rig.remote.requestCount(for: url) == 1)

      rig.remote.answer(url, .complete)
      item.retry()
      await until("the item is ready") { item.phase == .ready }
      await until("the remote is drawn") { isBlue(pixel(of: host.view, x: 16)) }
      #expect(rig.remote.requestCount(for: url) == 2)
    }

    @Test
    func inv_outgoing_15_can_open_is_false_before_ready_true_at_ready_and_the_app_rule_overrides() async {
      let rig = Rig()
      defer { rig.finish() }
      let url = rig.remoteURL()
      rig.remote.hold(url)
      let item = OutgoingMedia(key: "k15", kind: .image, local: rig.local)
      #expect(!item.canOpen)
      item.forward(upload: .sending(progress: 0.3))
      #expect(!item.canOpen)
      item.remote = url
      #expect(!item.canOpen)
      item.openable = { _ in true }
      #expect(item.canOpen)
      item.openable = nil
      rig.remote.complete(url)
      await until("the item is ready") { item.phase == .ready }
      #expect(item.canOpen)
      item.openable = { _ in false }
      #expect(!item.canOpen)
    }

    @Test
    func inv_outgoing_16_at_most_two_remote_fetches_run_at_once_for_ten_items() async {
      let rig = Rig()
      defer { rig.finish() }
      var items: [OutgoingMedia] = []
      var urls: [String] = []
      for index in 0..<10 {
        let url = rig.remoteURL("album-\(index)-\(UUID().uuidString)")
        rig.remote.hold(url)
        let item = OutgoingMedia(key: "k16-\(index)", kind: .image, local: rig.local)
        item.remote = url
        items.append(item)
        urls.append(url)
      }
      await until("two fetches run") { rig.remote.inFlight == 2 }
      #expect(rig.remote.peakInFlight == 2)
      for url in urls {
        rig.remote.complete(url)
        RunLoop.main.run(until: Date().addingTimeInterval(0.02))
        await Task.yield()
      }
      await until("all ten are ready") { items.allSatisfy { $0.phase == .ready } }
      #expect(rig.remote.peakInFlight == 2)
    }

    @Test
    func inv_outgoing_17_custody_survives_a_new_item_of_the_same_key_and_is_released_at_ready() async {
      let rig = Rig()
      defer { rig.finish() }
      let url = rig.remoteURL()
      rig.remote.hold(url)
      let first = OutgoingMedia(key: "k17", kind: .image, local: rig.local)
      let kept = first.local
      #expect(kept != nil)
      #expect(rig.store.stored(for: "k17") != nil)

      OutgoingRuntime.shared.forgetAll()
      try? FileManager.default.removeItem(at: rig.local)
      let second = OutgoingMedia(key: "k17", kind: .image)
      #expect(second.hasLocal)
      #expect(second.local.map { FileManager.default.fileExists(atPath: $0.path) } == true)

      second.remote = url
      rig.remote.complete(url)
      await until("the item is ready") { second.phase == .ready }
      #expect(rig.store.stored(for: "k17") == nil)
      #expect(Media.outgoing(key: "k17")?.phase == .ready)
    }

    @Test
    func inv_outgoing_17_a_declaration_without_a_local_renews_the_kept_original_but_not_its_age() {
      let rig = Rig()
      defer { rig.finish() }
      let hours = FakeHours()
      let store = OutgoingStore(directory: rig.directory.appendingPathComponent("aged"), now: { hours.milliseconds })
      OutgoingRuntime.shared.use(store: store)
      _ = OutgoingMedia(key: "k17-restored", local: rig.local)
      OutgoingRuntime.shared.forgetAll()
      _ = OutgoingMedia(key: "k17-same", local: rig.local)
      _ = OutgoingMedia(key: "k17-control", local: rig.local)
      let kept = [store.stored(for: "k17-same"), store.stored(for: "k17-restored")]

      hours.hour = 23
      _ = OutgoingMedia(key: "k17-same")
      _ = OutgoingMedia(key: "k17-restored")
      hours.hour = 25
      store.collectStale()
      #expect([store.stored(for: "k17-same"), store.stored(for: "k17-restored")] == kept)
      #expect(store.stored(for: "k17-control") == nil)

      for hour: UInt64 in [46, 69, 92, 115, 138, 161, 168] {
        hours.hour = hour
        _ = OutgoingMedia(key: "k17-same")
        _ = OutgoingMedia(key: "k17-restored")
      }
      store.collectStale()
      #expect([store.stored(for: "k17-same"), store.stored(for: "k17-restored")] == kept)

      hours.hour = 169
      _ = OutgoingMedia(key: "k17-same")
      _ = OutgoingMedia(key: "k17-restored")
      store.collectStale()
      #expect(store.stored(for: "k17-same") == nil)
      #expect(store.stored(for: "k17-restored") == nil)
    }

    @Test
    func inv_outgoing_17_repeated_declarations_write_once_later_and_never_restore_or_roll_back() {
      let rig = Rig()
      defer { rig.finish() }
      let hours = FakeHours()
      let held = HeldWork()
      let store = OutgoingStore(
        directory: rig.directory.appendingPathComponent("held"), now: { hours.milliseconds }, schedule: { held.add($0) })
      OutgoingRuntime.shared.use(store: store)
      func at(_ hour: UInt64) -> UInt64 { 1 + hour * 3_600_000 }
      _ = OutgoingMedia(key: "k17-pending", local: rig.local)

      for hour: UInt64 in [23, 24] {
        hours.hour = hour
        _ = OutgoingMedia(key: "k17-pending")
      }
      #expect(times(in: store, "k17-pending") == ["created": at(0), "lastDeclared": at(0)])
      #expect(held.work.count == 1)
      held.run()
      #expect(times(in: store, "k17-pending") == ["created": at(0), "lastDeclared": at(24)])

      hours.hour = 26
      _ = OutgoingMedia(key: "k17-pending")
      hours.hour = 30
      store.keep(rig.local, for: "k17-pending")
      held.run()
      #expect(times(in: store, "k17-pending") == ["created": at(0), "lastDeclared": at(30)])

      _ = OutgoingMedia(key: "k17-pending")
      store.release("k17-pending")
      held.run()
      #expect(!FileManager.default.fileExists(atPath: store.folder(for: "k17-pending").path))

      store.keep(rig.local, for: "k17-pending")
      hours.hour = 31
      _ = OutgoingMedia(key: "k17-pending")
      store.release("k17-pending")
      hours.hour = 40
      store.keep(rig.local, for: "k17-pending")
      held.run()
      #expect(times(in: store, "k17-pending") == ["created": at(40), "lastDeclared": at(40)])
    }

    @Test
    func inv_outgoing_17_a_released_finished_item_leaves_no_key_and_keeps_its_replacement() async {
      let rig = Rig()
      defer { rig.finish() }
      let url = rig.remoteURL()
      rig.remote.answer(url, .complete)

      var item: OutgoingMedia? = OutgoingMedia(key: "k17-gone")
      item?.remote = url
      await until("the item is ready") { item?.phase == .ready }
      #expect(Media.outgoing(key: "k17-gone")?.phase == .ready)
      #expect(OutgoingRuntime.shared.releasedCount == 1)
      item = nil
      await until("the dead key is removed") { OutgoingRuntime.shared.releasedCount == 0 }

      var old: OutgoingMedia? = OutgoingMedia(key: "k17-replaced")
      old?.remote = url
      await until("the old item is ready") { old?.phase == .ready }
      old = nil
      let replacement = OutgoingMedia(key: "k17-replaced")
      replacement.remote = url
      replacement.entry.apply(.remoteResult(result: .complete))
      #expect(replacement.phase == .ready)
      OutgoingRuntime.shared.forgetReleased("k17-replaced")
      #expect(Media.outgoing(key: "k17-replaced")?.entry === replacement.entry)
      #expect(OutgoingRuntime.shared.releasedCount == 1)
    }

    @Test
    func inv_outgoing_18_a_not_ready_remote_is_asked_again_only_while_on_screen() async {
      let rig = Rig()
      defer { rig.finish() }
      let url = rig.remoteURL()
      rig.remote.answer(url, .notReady)
      let item = OutgoingMedia(key: "k18", kind: .image, local: rig.local)
      item.remote = url
      await until("the remote answered not ready") { rig.remote.requestCount(for: url) == 1 }
      RunLoop.main.run(until: Date().addingTimeInterval(0.1))
      #expect(rig.clock.sleeping == 0)

      let (_, window) = rig.show(item)
      defer { window.isHidden = true }
      await until("the re-ask waits") { rig.clock.sleeping == 1 }
      #expect(rig.clock.requestedMilliseconds == [5000])

      rig.remote.answer(url, .complete)
      rig.clock.advance()
      await until("the item is ready") { item.phase == .ready }
      #expect(rig.remote.requestCount(for: url) == 2)
    }

    @Test
    func inv_memory_14_outgoing_decode_budget() async throws {
      let rig = Rig()
      let suite = UUID().uuidString
      let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
      let media = try await MediaLayer.open(fetcher: URLSessionFetcher(), settings: UserDefaultsSettings(defaults: UserDefaults(suiteName: suite)!), directory: directory)
      Media.current = media
      ProcessMediaContext.shared.install(MediaContext(places: media))
      defer {
        ProcessMediaContext.shared.reset()
        Media.current = nil
        Media.clearFailure()
        media.close()
        rig.finish()
        UserDefaults(suiteName: suite)?.removePersistentDomain(forName: suite)
        try? FileManager.default.removeItem(at: directory)
      }
      func overloaded() -> Bool { if case .Overloaded = Media.failure { true } else { false } }
      func refused(_ result: RemoteResult) -> Bool { if case .failed = result { true } else { false } }
      let source = try Data(contentsOf: rig.local)
      let remote = LayerOutgoingRemote(places: { media })
      let original = try await media.limits()
      var tight = original
      tight.memoryBudget = 1
      try await media.setLimits(limits: tight)

      await #expect(throws: MediaError.self) { try await media.reserveDecode(bytes: 4096) }
      #expect(try await media.fetchImage(url: rig.local.absoluteString, headers: [:]).bytes == source)

      Media.clearFailure()
      _ = OutgoingMedia(key: "m14-cover-refused", kind: .image, local: rig.local)
      await OutgoingRuntime.shared.entry(for: "m14-cover-refused")?.awaitCover()
      #expect(OutgoingRuntime.shared.entry(for: "m14-cover-refused")?.coverImage == nil)
      #expect(overloaded())

      Media.clearFailure()
      #expect(refused(await remote.fetch(url: rig.local.absoluteString, headers: [:])))
      #expect(overloaded())

      try await media.setLimits(limits: original)
      Media.clearFailure()
      _ = OutgoingMedia(key: "m14-cover-restored", kind: .image, local: rig.local)
      await OutgoingRuntime.shared.entry(for: "m14-cover-restored")?.awaitCover()
      #expect(OutgoingRuntime.shared.entry(for: "m14-cover-restored")?.coverImage != nil)
      guard case .complete = await remote.fetch(url: rig.local.absoluteString, headers: [:]) else {
        Issue.record("the remote did not complete after the budget was restored")
        return
      }
      #expect(Media.failure == nil)
    }

    @Test
    func the_public_testing_seam_drives_an_item_to_ready() async {
      let rig = Rig()
      defer { rig.finish() }
      let remote = FakeOutgoingRemote()
      let clock = ManualOutgoingClock()
      OutgoingTesting.install(remote: remote, clock: clock)
      defer { OutgoingTesting.reset() }
      let url = "https://o.test/seam.png"
      remote.hold(url)
      let item = OutgoingMedia(key: "seam", kind: .image, local: rig.local)
      item.remote = url
      await until("the fetch is asked") { remote.requestCount(for: url) == 1 }
      #expect(item.phase != .ready)
      remote.complete(url)
      await until("the item is ready") { item.phase == .ready }
      #expect(item.canOpen)
    }
  }
}
#endif
