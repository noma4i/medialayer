import Foundation
import MediaLayer
import MediaLayerTesting
import Testing
@testable import MediaLayerUI

private func open(fetcher: Fetcher) async throws -> MediaLayer {
  try await MediaLayer.open(
    fetcher: fetcher,
    settings: UserDefaultsSettings(defaults: UserDefaults(suiteName: UUID().uuidString)!),
    directory: FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
  )
}

extension GlobalMedia {
  struct RemoteFileTests {
    @Test
    func inv_file_03_remote_file_returns_the_core_bytes() async throws {
      let url = "https://o.test/anim.json"
      let payload = Data(#"{"v":"5.7.0","layers":[]}"#.utf8)
      let fetcher = TestFetcher()
      fetcher.serve(payload, at: url)
      let media = try await open(fetcher: fetcher)

      let bytes = try await media.remoteFile(MediaSourceValue.remote(url, kind: .image))

      #expect(bytes == payload)
    }
  }
}
