@preconcurrency import AVFoundation
#if !os(tvOS)
  @preconcurrency import CallKit
#endif
import Foundation
import MediaLayer

func isExpectedSessionRefusal(_ error: Error) -> Bool {
  let value = error as NSError
  return value.domain == NSOSStatusErrorDomain && [
    AVAudioSession.ErrorCode.cannotInterruptOthers.rawValue,
    AVAudioSession.ErrorCode.insufficientPriority.rawValue,
    AVAudioSession.ErrorCode.cannotStartPlaying.rawValue,
    AVAudioSession.ErrorCode.isBusy.rawValue
  ].contains(value.code)
}

func isSessionGone(_ error: Error) -> Bool {
  let value = error as NSError
  return value.domain == NSOSStatusErrorDomain && [
    AVAudioSession.ErrorCode.mediaServicesFailed.rawValue,
    AVAudioSession.ErrorCode.expiredSession.rawValue
  ].contains(value.code)
}

func recordSessionFailure(_ error: Error) {
  if isExpectedSessionRefusal(error) { return }
  Media.recordNativeFailure(error, source: .session)
}

struct SystemAudioSession: AudioSessionPort {
  private let rest: SessionPlan

  init(focus: AudioFocus) { rest = .of(.playback(focus: focus)) }

  func systemEvents(_ sink: @escaping @Sendable (SystemAudioEvent) -> Void) -> @Sendable () -> Void {
      let center = NotificationCenter.default
      let session = AVAudioSession.sharedInstance()
      var tokens: [NSObjectProtocol] = []
      tokens.append(center.addObserver(forName: AVAudioSession.interruptionNotification, object: session, queue: nil) { note in
        guard let raw = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
              let type = AVAudioSession.InterruptionType(rawValue: raw) else { return }
        if type == .began {
          sink(.interruptionBegan)
        } else {
          let rawOptions = note.userInfo?[AVAudioSessionInterruptionOptionKey] as? UInt ?? 0
          sink(.interruptionEnded(shouldResume: AVAudioSession.InterruptionOptions(rawValue: rawOptions).contains(.shouldResume)))
        }
      })
      tokens.append(center.addObserver(forName: AVAudioSession.mediaServicesWereResetNotification, object: session, queue: nil) { _ in
        sink(.mediaServicesReset)
      })
      tokens.append(center.addObserver(forName: AVAudioSession.routeChangeNotification, object: session, queue: nil) { note in
        let raw = note.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt ?? 0
        let previous = (note.userInfo?[AVAudioSessionRouteChangePreviousRouteKey] as? AVAudioSessionRouteDescription)?.outputs.map(\.portType) ?? []
        let reason: RouteReason
        switch AVAudioSession.RouteChangeReason(rawValue: raw) {
        case .oldDeviceUnavailable: reason = .oldDeviceUnavailable
        case .newDeviceAvailable: reason = .newDeviceAvailable
        case .categoryChange: reason = .categoryChange
        case .override: reason = .override
        default: reason = .other
        }
        let current = session.currentRoute.outputs.map(\.portType)
        sink(.routeChanged(reason, hadPrivateOutput: hadPrivateOutput(previous) && !hadPrivateOutput(current)))
      })
      if #available(iOS 27.0, tvOS 27.0, *) {
        tokens.append(center.addObserver(forName: AVAudioSession.resumptionRecommendationNotification, object: session, queue: nil) { note in
          guard let context = note.userInfo?[AVAudioSession.resumptionContextKey] as? AVAudioSession.ResumptionContext else { return }
          sink(.resumption(shouldResume: context.recommendation == .shouldResume))
        })
      }
      let observation = AudioEventObservation(tokens)
      return { observation.cancel() }
  }

  func apply(_ plan: SessionPlan, activate: Bool) throws {
    let session = AVAudioSession.sharedInstance()
    try Self.sessionCall("category") { try session.setCategory(plan.category, mode: plan.mode, options: plan.options) }
    if activate {
      try Self.activateRestoring(
        activate: { try session.setActive(true) },
        restore: { try session.setCategory(rest.category, mode: rest.mode, options: rest.options) })
    }
  }

  static func activateRestoring(activate: () throws -> Void, restore: () throws -> Void) throws {
    do { try sessionCall("activate", activate) }
    catch {
      do { try sessionCall("restore after activation", restore) }
      catch where isSessionGone(error) {}
      catch { recordSessionFailure(error) }
      throw error
    }
  }

  /// badParam alone does not say which call failed, so its description names the operation.
  static func sessionCall(_ operation: String, _ call: () throws -> Void) throws {
    do { try call() }
    catch {
      let value = error as NSError
      guard value.domain == NSOSStatusErrorDomain && value.code == AVAudioSession.ErrorCode.badParam.rawValue else { throw error }
      var info = value.userInfo
      info[NSLocalizedDescriptionKey] = "\(operation): \(value.localizedDescription)"
      throw NSError(domain: value.domain, code: value.code, userInfo: info)
    }
  }

  func deactivate() throws {
    do {
      try Self.sessionCall("deactivate") {
        try AVAudioSession.sharedInstance().setActive(false, options: [.notifyOthersOnDeactivation])
      }
      try Self.sessionCall("restore after deactivation") {
        try AVAudioSession.sharedInstance().setCategory(rest.category, mode: rest.mode, options: rest.options)
      }
    } catch {
      let value = error as NSError
      if value.domain == NSOSStatusErrorDomain && value.code == AVAudioSession.ErrorCode.isBusy.rawValue {
        throw AudioSessionBusy(category: AVAudioSession.sharedInstance().category.rawValue)
      }
      throw error
    }
  }

  func overrideSpeaker(_ on: Bool) throws {
    #if os(tvOS)
      // Apple TV has no speaker port: the refusal keeps the route and reaches the app as a failure.
      if on { throw NSError(domain: NSOSStatusErrorDomain, code: AVAudioSession.ErrorCode.badParam.rawValue) }
      try Self.sessionCall("speaker override") { try AVAudioSession.sharedInstance().overrideOutputAudioPort(.none) }
    #else
      try Self.sessionCall("speaker override") { try AVAudioSession.sharedInstance().overrideOutputAudioPort(on ? .speaker : .none) }
    #endif
  }

  func outputVolume() -> Float { AVAudioSession.sharedInstance().outputVolume }

  func volumeChanges() -> AsyncStream<Float> {
    AsyncStream { continuation in
      let token = VolumeObservation(AVAudioSession.sharedInstance().observe(\.outputVolume, options: [.new]) { _, change in
        if let volume = change.newValue { continuation.yield(volume) }
      })
      continuation.onTermination = { _ in token.invalidate() }
    }
  }
}

private final class AudioEventObservation: @unchecked Sendable {
  private let tokens: [NSObjectProtocol]
  init(_ tokens: [NSObjectProtocol]) { self.tokens = tokens }
  deinit { cancel() }
  func cancel() { tokens.forEach(NotificationCenter.default.removeObserver) }
}

private final class VolumeObservation: @unchecked Sendable {
  private let token: NSKeyValueObservation
  init(_ token: NSKeyValueObservation) { self.token = token }
  func invalidate() { token.invalidate() }
}

struct SystemRecordingPermission: MicrophonePermissionPort {
  func state() -> MicrophonePermission {
    switch AVAudioApplication.shared.recordPermission {
    case .granted: return .granted
    case .undetermined: return .notAsked
    default: return .denied
    }
  }
}

#if os(tvOS)
/// Apple TV observes no calls: every sink gets 1 empty set.
final class SystemCallObserver: CallObserverPort {
  func calls(_ sink: @escaping @Sendable (Set<String>) -> Void) -> @Sendable () -> Void {
    sink([])
    return {}
  }

  func refresh() {}
}
#else
final class SystemCallObserver: NSObject, CallObserverPort, CXCallObserverDelegate, @unchecked Sendable {
  private let observer = CXCallObserver()
  private let lock = NSLock()
  private var sink: (@Sendable (Set<String>) -> Void)?

  override init() {
    super.init()
    observer.setDelegate(self, queue: DispatchQueue(label: "MediaLayer.calls"))
  }

  func calls(_ sink: @escaping @Sendable (Set<String>) -> Void) -> @Sendable () -> Void {
    lock.withLock { self.sink = sink }
    publish()
    return { [weak self] in self?.lock.withLock { self?.sink = nil } }
  }

  func callObserver(_ callObserver: CXCallObserver, callChanged call: CXCall) { publish() }

  func refresh() { publish() }

  private func publish() {
    let active = Set(observer.calls.filter { !$0.hasEnded }.map { $0.uuid.uuidString })
    lock.withLock { sink }?(active)
  }
}
#endif
