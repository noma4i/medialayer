#if os(iOS)
import Foundation
import MediaLayer

/// The capture directory in the cache: the files of captures that the app has not taken yet.
package enum CaptureFiles {
  package static var directory: URL {
    let base = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first ?? FileManager.default.temporaryDirectory
    return base.appendingPathComponent("capture", isDirectory: true)
  }

  package static func name(_ kind: CaptureFileKind, in directory: URL) -> URL {
    try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    return directory.appendingPathComponent(captureFileName(kind: kind, id: UUID().uuidString))
  }

  /// Removes the files a capture of an earlier run left behind. Runs when the layer opens, when no camera of this run holds a file yet.
  package static func sweepOrphans(in directory: URL = CaptureFiles.directory) {
    let names = (try? FileManager.default.contentsOfDirectory(atPath: directory.path)) ?? []
    for name in names where isCaptureOrphan(name: name) {
      NativeFailures.removeFile(directory.appendingPathComponent(name))
    }
  }
}
#endif
