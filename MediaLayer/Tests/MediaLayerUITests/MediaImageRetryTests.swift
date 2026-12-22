#if canImport(UIKit)
import MediaLayer
import Nuke
import SwiftUI
import Testing
import UIKit
@testable import MediaLayerUI

private struct RetriedPhoto: MediaSource {
  let url: String
  var kind: Kind { .image }
  var headers: [String: String] { [:] }
}

private struct RetriedOnce: View {
  let places: RecordingPlaces

  var body: some View {
    MediaImage(RetriedPhoto(url: "file:///cache/retried.png"))
    .frame(width: 50, height: 50)
    .mediaLayer(places)
  }
}

private struct SettledCell: View {
  let url: String
  let places: RecordingPlaces

  var body: some View {
    MediaImage(RetriedPhoto(url: url))
    .frame(width: 50, height: 50)
    .mediaLayer(places)
  }
}

private struct RetryCell: View {
  let attempt: Int
  let context: MediaContext

  var body: some View {
    MediaImage(RetriedPhoto(url: "file:///cache/picked.png"))
    .id(attempt)
    .environment(\.mediaContext, context)
    .frame(width: 50, height: 50)
  }
}

private final class DrawnStates: @unchecked Sendable {
  private let lock = NSLock()
  private var items: [MediaState] = []
  var all: [MediaState] { lock.withLock { items } }
  func add(_ state: MediaState) { lock.withLock { items.append(state) } }
}

private struct HashedCell: View {
  let hash: String?
  let context: MediaContext
  let drawn: DrawnStates

  var body: some View {
    MediaImage(MediaSourceValue(url: "file:///cache/hashed.png", kind: .image, blurHash: hash)) { state in
      let _ = drawn.add(state)
      Color.clear
    }
    .environment(\.mediaContext, context)
    .frame(width: 50, height: 50)
  }
}

@MainActor
private func until(_ condition: String, timeout: Double = 5, _ holds: () -> Bool) async {
  let end = Date().addingTimeInterval(timeout)
  while !holds() {
    guard Date() < end else {
      Issue.record("never became true within \(timeout)s: \(condition)")
      return
    }
    RunLoop.main.run(until: Date().addingTimeInterval(0.02))
    await Task.yield()
  }
}

extension GlobalMedia {
  @MainActor
  @Suite(.timeLimit(.minutes(1)))
  struct MediaImageRetryTests {
    @Test
    func inv_image_83_a_failed_image_mounted_again_under_a_new_id_loads_the_same_source_again() async {
      let places = RecordingPlaces()
      ImageMemory.install(ImageCache(), on: places)
      places.imageResult = .failure(MediaError.Fetch(detail: "the file is not there yet"))
      let context = MediaContext(places: places)
      let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 100, height: 100))
      let host = UIHostingController(rootView: RetryCell(attempt: 0, context: context))
      window.rootViewController = host
      window.isHidden = false
      defer { window.isHidden = true; window.rootViewController = nil }

      await until("the first load failed") { places.recorded.contains { $0.hasPrefix("state failed") } }
      places.imageResult = .success(pngData(side: 8))
      host.rootView = RetryCell(attempt: 1, context: context)
      await until("the second load is ready") { places.recorded.contains("state ready") }

      #expect(places.fetchedURLs.count == 2)
    }

    @Test
    func inv_image_123_a_ready_core_state_reaches_content_only_with_the_image() async {
      let places = RecordingPlaces()
      ImageMemory.install(ImageCache(), on: places)
      places.imageResult = .success(pngData(side: 8))
      let latch = Latch()
      places.fetchLatch = latch
      defer { latch.open() }
      let context = MediaContext(places: places)
      let drawn = DrawnStates()
      let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 100, height: 100))
      window.rootViewController = UIHostingController(rootView: HashedCell(hash: nil, context: context, drawn: drawn))
      window.isHidden = false
      defer { window.isHidden = true; window.rootViewController = nil }

      await until("the load is held and the view follows the state") { places.fetchedURLs.count == 1 && places.stateStreamCounts == [1, 0] }
      places.emit(.ready)
      await until("the core state reaches content") { drawn.all.last != .idle }
      #expect(drawn.all.allSatisfy { $0 == .idle || $0 == .loading }, "no image is drawn yet: \(drawn.all)")

      latch.open()
      await until("the image is drawn") { drawn.all.last == .ready }
    }

    @Test
    func inv_placeholder_12_anImageShownKeepsItWhenItsBlurHashArrivesForTheSameUrl() async {
      let places = RecordingPlaces()
      ImageMemory.install(ImageCache(), on: places)
      places.imageResult = .success(pngData(side: 8))
      let context = MediaContext(places: places)
      let drawn = DrawnStates()
      let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 100, height: 100))
      let host = UIHostingController(rootView: HashedCell(hash: nil, context: context, drawn: drawn))
      window.rootViewController = host
      window.isHidden = false
      defer { window.isHidden = true; window.rootViewController = nil }

      await until("the image is shown") { drawn.all.last == .ready }
      let before = drawn.all.count
      host.rootView = HashedCell(hash: "00TI:j", context: context, drawn: drawn)
      await until("the new source is drawn") { drawn.all.count > before }
      for _ in 0..<10 { RunLoop.main.run(until: Date().addingTimeInterval(0.02)); await Task.yield() }

      #expect(drawn.all[before...].allSatisfy { $0 == .ready })
      #expect(places.fetchedURLs.count == 1)
    }

    @Test
    func inv_api_59_retry_reloads_a_failed_place_without_remount() async throws {
      let places = RecordingPlaces()
      ImageMemory.install(ImageCache(), on: places)
      places.imageResult = .failure(MediaError.Fetch(detail: "the network dropped"))
      let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 100, height: 100))
      window.rootViewController = UIHostingController(rootView: RetriedOnce(places: places))
      window.isHidden = false
      defer { window.isHidden = true; window.rootViewController = nil }

      await until("the first load failed") { places.recorded.contains { $0.hasPrefix("state failed") } }
      places.imageResult = .success(pngData(side: 8))
      try await Media.retry(RetriedPhoto(url: "file:///cache/retried.png"))
      await until("the same place loads again and is ready") { places.recorded.contains("state ready") }

      #expect(places.recorded.filter { $0 == "mount" }.count == 1)
      #expect(places.recorded.contains("retry file:///cache/retried.png"))
      #expect(places.fetchedURLs.count == 2)
    }

    @Test
    func inv_image_122_a_failed_load_stays_ended_until_a_new_turn_or_another_source() async throws {
      let places = RecordingPlaces()
      ImageMemory.install(ImageCache(), on: places)
      places.imageResult = .failure(MediaError.Fetch(detail: "not found"))
      let failed = "file:///cache/settled.png", other = "file:///cache/another.png"
      let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 100, height: 100))
      let host = UIHostingController(rootView: SettledCell(url: failed, places: places))
      window.rootViewController = host
      window.isHidden = false
      defer { window.isHidden = true; window.rootViewController = nil }

      // The state stream of the view ends when it stops playing and opens again when it plays: each is 1 applied update.
      await eventually("the first load failed") { places.recorded.contains { $0.hasPrefix("state failed") } && places.stateStreamCounts == [1, 0] }

      // Leaving comes first: the visibility pass takes a display frame, so the failed load has returned before it cancels anything.
      window.isHidden = true
      await eventually("the view left") { places.visibleCalls(of: failed) == [true, false] && places.stateStreamCounts == [1, 1] }
      window.isHidden = false
      await eventually("the view returned") { places.visibleCalls(of: failed) == [true, false, true] && places.stateStreamCounts == [2, 1] }
      #expect(places.fetchedURLs == [failed])

      NotificationCenter.default.post(name: UIApplication.didEnterBackgroundNotification, object: nil)
      await eventually("the app left") { places.stateStreamCounts == [2, 2] }
      NotificationCenter.default.post(name: UIApplication.willEnterForegroundNotification, object: nil)
      await eventually("the app returned") { places.stateStreamCounts == [3, 2] }
      #expect(places.fetchedURLs == [failed])

      NotificationCenter.default.post(name: UIApplication.didEnterBackgroundNotification, object: nil)
      await eventually("the app left again") { places.stateStreamCounts == [3, 3] }
      places.imageResult = .success(pngData(side: 8))
      NotificationCenter.default.post(name: UIApplication.willEnterForegroundNotification, object: nil)
      try await Media.retry(RetriedPhoto(url: failed))
      await eventually("the new turn is ready") { places.recorded.contains("state ready") && places.stateStreamCounts == [4, 3] }
      #expect(places.fetchedURLs == [failed, failed])
      #expect(places.recorded.filter { $0 == "mount" }.count == 1)

      // The exact list at the end also refuses a late extra fetch of any phase above.
      host.rootView = SettledCell(url: other, places: places)
      await eventually("the other source is ready") { places.recorded.filter { $0 == "state ready" }.count == 2 }
      #expect(places.fetchedURLs == [failed, failed, other])
      #expect(places.recorded.filter { $0 == "mount" }.count == 2)
    }
  }
}
#endif
