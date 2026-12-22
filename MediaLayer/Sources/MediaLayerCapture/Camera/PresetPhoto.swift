#if os(iOS)
import Foundation
import MediaLayer
import MediaLayerUI

/// The photo of a profile with a `photoSize`: the raw file becomes a JPEG of exactly that size in one pass, a centered crop and a scale in pixels.
enum PresetPhoto {
  /// The finished JPEG, or nil when the upright raw photo already has the preset size: the caller then keeps the upright pass as it is.
  /// `admit` reserves the decode cost of the plan before the writer reads the raw file.
  static func run(raw: URL, target: PixelSize, quality: Double, admit: @Sendable (UInt64) async throws -> CameraServices.Release) async throws -> URL? {
    guard case let .image(width, height, exif, _) = await PrepareFacts.read(raw, mime: nil, kind: .image) else {
      throw PrepareFailure(message: "\(raw.path) is not an image")
    }
    let upright = exif >= 5 ? PixelSize(width: height, height: width) : PixelSize(width: width, height: height)
    let edit = try capturePhotoEdit(upright: upright, target: target, mirror: false)
    if edit.crop == nil && edit.outputSize == upright { return nil }
    guard let plan = photoPlan(width: width, height: height, exifOrientation: exif, edit: edit) else {
      throw PrepareFailure(message: "the photo has no plan for \(target.width)x\(target.height)")
    }
    let release = try await admit(plan.cost)
    defer { release() }
    let output = FileManager.default.temporaryDirectory.appendingPathComponent("\(UUID().uuidString).jpg")
    do {
      try PrepareImageWrite.run(source: raw, output: output, plan: plan, quality: quality, format: .jpeg)
    } catch {
      NativeFailures.removeFile(output)
      throw error
    }
    return output
  }
}
#endif
