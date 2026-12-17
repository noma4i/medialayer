#if os(iOS)
import AVFoundation
import Foundation

/// Tells whether the audio of a recorded movie holds sound. INV-AUDIO-43: a take whose audio is all zero samples is not delivered.
enum TakeAudio {
  /// One block copy holds at most 64 KiB, so memory stays bounded for a take of any length.
  private static let pieceBytes = 64 * 1024

  /// True at the first nonzero sample. False when the movie has no audio track, no samples or only zero samples. A read error throws.
  /// The read runs off the calling thread and stops at once when the caller is cancelled.
  static func hasSound(at url: URL) async throws -> Bool {
    let reading = Task.detached(priority: .utility) { try await scan(url) }
    return try await withTaskCancellationHandler {
      try await reading.value
    } onCancel: {
      reading.cancel()
    }
  }

  private static func scan(_ url: URL) async throws -> Bool {
    let asset = AVURLAsset(url: url)
    guard let track = try await asset.loadTracks(withMediaType: .audio).first else { return false }
    let reader = try AVAssetReader(asset: asset)
    let output = AVAssetReaderTrackOutput(track: track, outputSettings: [
      AVFormatIDKey: kAudioFormatLinearPCM, AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false,
      AVLinearPCMIsBigEndianKey: false, AVLinearPCMIsNonInterleaved: false,
    ])
    guard reader.canAdd(output) else { throw reader.error ?? CocoaError(.fileReadUnknown) }
    reader.add(output)
    guard reader.startReading() else { throw reader.error ?? CocoaError(.fileReadUnknown) }
    defer { reader.cancelReading() }
    var piece = [UInt8](repeating: 0, count: pieceBytes)
    while let buffer = output.copyNextSampleBuffer() {
      try Task.checkCancellation()
      guard let block = CMSampleBufferGetDataBuffer(buffer) else {
        if CMSampleBufferGetNumSamples(buffer) == 0 { continue }
        throw reader.error ?? CocoaError(.fileReadUnknown)
      }
      let length = CMBlockBufferGetDataLength(block)
      var offset = 0
      while offset < length {
        try Task.checkCancellation()
        let count = min(pieceBytes, length - offset)
        let status = piece.withUnsafeMutableBytes { CMBlockBufferCopyDataBytes(block, atOffset: offset, dataLength: count, destination: $0.baseAddress!) }
        guard status == kCMBlockBufferNoErr else { throw reader.error ?? CocoaError(.fileReadUnknown) }
        for index in 0..<count where piece[index] != 0 { return true }
        offset += count
      }
    }
    try Task.checkCancellation()
    guard reader.status == .completed else { throw reader.error ?? CocoaError(.fileReadUnknown) }
    return false
  }
}
#endif
