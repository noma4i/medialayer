import Foundation
import MediaLayerBridge

extension MediaLayer {
  /// The bytes of a remote file, such as a Lottie animation JSON, read through the core with its disk cache. A second read of the same url comes from the disk.
  /// A local source is read from its file. A file over the response limit or a failed request throws `MediaError.Fetch`.
  public func remoteFile(_ source: some MediaSource) async throws -> Data {
    let item = normalizeItem(item: source.item)
    return Data(try await fetchFile(url: item.url, headers: item.headers))
  }
}
