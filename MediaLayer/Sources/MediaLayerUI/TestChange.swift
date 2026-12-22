import Foundation

package enum TestChange {
  private static let lock = NSLock()
  nonisolated(unsafe) private static var callback: (@Sendable () -> Void)?

  static func install(_ callback: @escaping @Sendable () -> Void) {
    lock.withLock { self.callback = callback }
  }

  package static func fire() {
    #if DEBUG
    lock.withLock { callback }?()
    #endif
  }
}
