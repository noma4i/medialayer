#if os(iOS)
@preconcurrency import AVFoundation
import Foundation
import MediaLayer
import MediaLayerUI

/// The upright pass of a take: the system writer stores the turn of the sensor as a matrix. Only when this pass encodes (mirror, crop or scale) does it turn the pixels so the file has an identity matrix. Otherwise the file keeps its matrix.
/// The front mirror of the profile and the framing (a centered square crop and a smaller output) are applied in the same pass, in pixels.
enum CaptureUpright {
  /// Runs after the system writer finished `url`. Nothing is written when the take needs no mirror, no crop and no scale: the file stays as the writer made it. A failure fails the take.
  static func run(_ url: URL, mirror: Bool, square: Bool = false, outputSize: PixelSize? = nil, preset: PixelSize? = nil) async throws {
    let started = DispatchTime.now().uptimeNanoseconds
    let asset = PrepareContainer.asset(url)
    guard let track = try await asset.loadTracks(withMediaType: .video).first else { return }
    let (size, transform, rate, frameRate, formats) = try await track.load(.naturalSize, .preferredTransform, .estimatedDataRate, .nominalFrameRate, .formatDescriptions)
    let rotation = Int((atan2(Double(transform.b), Double(transform.a)) * 180 / .pi).rounded())
    let framed = try captureVideoPlan(
      source: PixelSize(width: UInt32(size.width.rounded()), height: UInt32(size.height.rounded())), rotationDegrees: Int32(rotation),
      mirror: mirror, bitrate: UInt32(max(rate, 1)), frameRate: frameRate, square: square, outputSize: outputSize, preset: preset
    )
    guard let plan = framed.encode else { return }
    let hevc = formats.first.map { CMFormatDescriptionGetMediaSubType($0) == kCMVideoCodecType_HEVC } ?? false
    let audio = try await audioFacts(asset)
    let temp = url.deletingLastPathComponent().appendingPathComponent(".\(UUID().uuidString).upright")
    let entry = PrepareRunning()
    do {
      try await withTaskCancellationHandler {
        try await PrepareVideoWrite.run(source: url, output: temp, plan: plan, audio: audio, mirror: mirror, hevc: hevc, crop: framed.framing.crop, entry: entry, report: { _ in })
      } onCancel: { entry.cancel() }
      try Task.checkCancellation()
      _ = try FileManager.default.replaceItemAt(url, withItemAt: temp)
    } catch {
      try? FileManager.default.removeItem(at: temp)
      throw error
    }
    let milliseconds = (DispatchTime.now().uptimeNanoseconds - started) / 1_000_000
    MediaTrace.emit("camera", "take upright pass ms=\(milliseconds) mirror=\(mirror) rotation=\(rotation)")
  }

  /// The audio of the take as it was recorded: its own channels and rate. The bitrate is the measured one clamped once into the range the AAC encoder accepts for them.
  private static func audioFacts(_ asset: AVURLAsset) async throws -> PrepareAudio {
    let fallback = PrepareAudio(bitrate: 128_000, channels: 2, sampleRate: 44_100)
    guard let track = try await asset.loadTracks(withMediaType: .audio).first else { return fallback }
    let (rate, formats) = try await track.load(.estimatedDataRate, .formatDescriptions)
    guard let format = formats.first, let description = CMAudioFormatDescriptionGetStreamBasicDescription(format)?.pointee else { return fallback }
    let channels = max(description.mChannelsPerFrame, 1)
    let sampleRate = description.mSampleRate > 0 ? UInt32(description.mSampleRate) : fallback.sampleRate
    return PrepareAudio(bitrate: try encodeBitrate(measured: Double(rate), sampleRate: sampleRate, channels: channels), channels: channels, sampleRate: sampleRate)
  }

  /// The AAC encode bitrate for a measured rate: in range stays as measured, a missing or out of range one moves into the range of the platform encoder for this rate and channel count.
  static func encodeBitrate(measured: Double, sampleRate: UInt32, channels: UInt32) throws -> UInt32 {
    guard let pcm = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: Double(sampleRate), channels: AVAudioChannelCount(channels), interleaved: true),
      let aac = AVAudioFormat(settings: [AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: Double(sampleRate), AVNumberOfChannelsKey: Int(channels)]),
      let converter = AVAudioConverter(from: pcm, to: aac)
    else { throw CaptureAudioError.noEncodeBitrate(sampleRate: sampleRate, channels: channels) }
    let rates = (converter.applicableEncodeBitRates ?? []).map(\.intValue).filter { $0 > 0 }
    let preferred = converter.bitRate
    let chosen: Int
    if let low = rates.min(), let high = rates.max() {
      let usable = measured.isFinite && measured >= 1 ? Int(min(measured, Double(Int32.max))) : (preferred > 0 ? preferred : low)
      chosen = min(max(usable, low), high)
    } else if preferred > 0 {
      chosen = preferred
    } else {
      throw CaptureAudioError.noEncodeBitrate(sampleRate: sampleRate, channels: channels)
    }
    MediaTrace.emit("camera", "audio encode bitrate measured=\(measured) requested=\(chosen) rate=\(sampleRate) channels=\(channels) range=\(rates.min() ?? 0)...\(rates.max() ?? 0)")
    return UInt32(chosen)
  }
}

/// The platform AAC encoder offers no bitrate for the audio of a take, so no valid rate exists to request.
enum CaptureAudioError: Error {
  case noEncodeBitrate(sampleRate: UInt32, channels: UInt32)
}
#endif
