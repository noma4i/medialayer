#if os(iOS)
import CoreGraphics
import Foundation
import ImageIO
import MediaLayer
import UIKit

extension MediaCrop {
  /// Decodes the photo for the screen and tells the crop its size. The decode takes its raster from the memory budget before it allocates (`MediaImageDecode`).
  /// A source that is no local file, no image, or a refused budget is a `MediaError` in `failure`.
  func load(_ source: some MediaSource, maxSide: Int, admit: DecodeAdmit? = nil, announce: Bool = true) async -> UIImage? {
    do {
      let file = try Self.localFile(source)
      let decode = try admit ?? Self.openedAdmit()
      let cgImage = try await MediaImageDecode.cgImage(maxSide: maxSide, admit: decode, byteCount: MediaImageDecode.fileBytes(file)) { CGImageSourceCreateWithURL(file as CFURL, nil) }
      if announce { ready(photo: PixelSize(width: UInt32(clamping: cgImage.width), height: UInt32(clamping: cgImage.height))) }
      return UIImage(cgImage: cgImage)
    } catch is CancellationError {
      return nil
    } catch {
      if announce { fail(error as? MediaError ?? MediaError.Unexpected(detail: "the photo cannot be shown")) }
      return nil
    }
  }

  private static func localFile(_ source: some MediaSource) throws -> URL {
    let url = normalizeItem(item: source.item).url
    guard url.hasPrefix("file://"), let file = URL(string: url), file.isFileURL else { throw MediaError.Fetch(detail: "the source is not a local file") }
    return file
  }

  private static func openedAdmit() throws -> DecodeAdmit {
    guard let layer = Media.current as? MediaLayer else { throw MediaError.Closed }
    return layer.decodeAdmit
  }
}
#endif
