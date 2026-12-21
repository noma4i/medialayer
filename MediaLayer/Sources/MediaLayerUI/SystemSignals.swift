import Foundation
import MediaLayer
import Network
#if canImport(UIKit)
import AVFoundation
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

public struct SystemSignalNames {
  public var memoryWarning: Notification.Name
  public var background: Notification.Name
  public var foreground: Notification.Name
  /// The app became active again, also after a system prompt that never left the foreground.
  public var active: Notification.Name?

  public init(memoryWarning: Notification.Name, background: Notification.Name, foreground: Notification.Name, active: Notification.Name? = nil) {
    self.memoryWarning = memoryWarning
    self.background = background
    self.foreground = foreground
    self.active = active
  }

  #if canImport(UIKit)
  public static let system = SystemSignalNames(
    memoryWarning: UIApplication.didReceiveMemoryWarningNotification,
    background: UIApplication.didEnterBackgroundNotification,
    foreground: UIApplication.willEnterForegroundNotification,
    active: UIApplication.didBecomeActiveNotification
  )
  #else
  public static let system = SystemSignalNames(
    memoryWarning: Notification.Name("MediaLayerMemoryWarning"),
    background: NSApplication.didResignActiveNotification,
    foreground: NSApplication.didBecomeActiveNotification
  )
  #endif
}

/// INV-IMAGE-122: tells once when a network is usable again or the default one changes.
struct NetworkReturn<Identity: Equatable> {
  private enum State {
    case unseen, offline, online(Identity?), stopped
  }

  private var state = State.unseen

  /// The first input is the state found at the start and tells nothing.
  mutating func tells(satisfied: Bool, identity: Identity?) -> Bool {
    let previous = state
    if case .stopped = previous { return false }
    state = satisfied ? .online(identity) : .offline
    switch previous {
    case .offline: return satisfied
    case .online(let known): return satisfied && known != identity
    case .unseen, .stopped: return false
    }
  }

  mutating func stop() {
    state = .stopped
  }
}

protocol NetworkPaths: AnyObject {
  func start(_ report: @escaping @Sendable (_ satisfied: Bool, _ interface: String?) -> Void)
  func cancel()
}

final class SystemNetworkPaths: NetworkPaths {
  private let monitor = NWPathMonitor()
  private let queue = DispatchQueue(label: "com.noma4i.medialayer.network")

  func start(_ report: @escaping @Sendable (Bool, String?) -> Void) {
    monitor.pathUpdateHandler = { path in report(path.status == .satisfied, path.availableInterfaces.first?.name) }
    monitor.start(queue: queue)
  }

  func cancel() {
    monitor.cancel()
  }
}

/// The lock keeps `stop` final: a path already on the monitor queue tells nothing after it returns.
private final class NetworkWatch: @unchecked Sendable {
  private let lock = NSLock()
  private var rule = NetworkReturn<String>()
  private let events: PlayerEventsProtocol

  init(events: PlayerEventsProtocol) {
    self.events = events
  }

  func path(satisfied: Bool, interface: String?) {
    lock.withLock {
      if rule.tells(satisfied: satisfied, identity: interface) { events.networkAvailable() }
    }
  }

  func stop() {
    lock.withLock { rule.stop() }
  }
}

final class SystemSignals {
  let audio: AudioLink?
  private let center: NotificationCenter
  private let paths: NetworkPaths
  private let network: NetworkWatch
  private var tokens: [NSObjectProtocol] = []
  private var onRelease: () -> Void

  init(events: PlayerEventsProtocol, center: NotificationCenter, names: SystemSignalNames, audio: AudioLink? = nil, paths: NetworkPaths = SystemNetworkPaths(), onRelease: @escaping () -> Void = {}) {
    self.center = center
    self.audio = audio
    self.paths = paths
    self.onRelease = onRelease
    let network = NetworkWatch(events: events)
    self.network = network
    paths.start { satisfied, interface in network.path(satisfied: satisfied, interface: interface) }
    let refresh = names.active.map { name in
      center.addObserver(forName: name, object: nil, queue: nil) { _ in audio?.refreshPermission() }
    }
    tokens = [
      center.addObserver(forName: names.memoryWarning, object: nil, queue: nil) { _ in events.memoryWarning(level: .critical) },
      center.addObserver(forName: names.background, object: nil, queue: nil) { _ in events.background(); audio?.foreground(false) },
      center.addObserver(forName: names.foreground, object: nil, queue: nil) { _ in events.foreground(); audio?.foreground(true) }
    ] + (refresh.map { [$0] } ?? [])
  }

  deinit {
    stop()
  }

  func stop() {
    network.stop()
    paths.cancel()
    tokens.forEach { center.removeObserver($0) }
    tokens = []
    let release = onRelease
    onRelease = {}
    release()
  }
}
