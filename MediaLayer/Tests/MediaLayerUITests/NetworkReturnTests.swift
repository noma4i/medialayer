import Foundation
import MediaLayer
import Testing
@testable import MediaLayerUI

private final class ManualPaths: NetworkPaths, @unchecked Sendable {
  private(set) var report: (@Sendable (Bool, String?) -> Void)?
  private(set) var isCancelled = false

  func start(_ report: @escaping @Sendable (Bool, String?) -> Void) { self.report = report }
  func cancel() { isCancelled = true }
}

struct NetworkReturnTests {
  @Test
  func inv_image_122_the_rule_tells_a_return_and_a_change() {
    var rule = NetworkReturn<String>()
    let steps: [(Bool, String?)] = [(true, "en0"), (false, nil), (true, "en0"), (true, "pdp_ip0"), (true, "pdp_ip0")]
    let told = steps.map { rule.tells(satisfied: $0.0, identity: $0.1) }
    #expect(told == [false, false, true, true, false])

    var offline = NetworkReturn<String>()
    let appearing: [(Bool, String?)] = [(false, nil), (true, "en0")]
    let fromNothing = appearing.map { offline.tells(satisfied: $0.0, identity: $0.1) }
    #expect(fromNothing == [false, true])
  }

  @Test
  func inv_image_122_the_signals_tell_the_core_until_stop() throws {
    let events = PlayerEventLog()
    let paths = ManualPaths()
    let signals = SystemSignals(
      events: events, center: NotificationCenter(),
      names: SystemSignalNames(memoryWarning: Notification.Name("test.memory"), background: Notification.Name("test.background"), foreground: Notification.Name("test.foreground")),
      paths: paths
    )
    let report = try #require(paths.report)
    report(true, "en0")
    report(false, nil)
    report(true, "en0")
    report(true, "pdp_ip0")
    report(true, "pdp_ip0")
    #expect(events.count("networkAvailable") == 2)

    signals.stop()
    report(false, nil)
    report(true, "en0")
    #expect(events.count("networkAvailable") == 2)
    #expect(paths.isCancelled)
  }
}
