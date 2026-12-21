import XCTest

/// INV-AUDIO-121 with the real system reset: Settings > Developer > Reset Media Services while the probe app is off the screen.
/// In Settings only the rows `Developer` and `Reset Media Services`, the sheet buttons `Reset All Media Services` or, in cleanup,
/// `Cancel`, and the back button get a tap. An alert gets none.
final class MediaResetTests: XCTestCase {
  private static let bound: TimeInterval = 10
  private static let texts = ["playing", "wish", "reason", "plays", "failures", "resets", "position"]
  private let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
  private let settings = XCUIApplication(bundleIdentifier: "com.apple.Preferences")
  private let app = XCUIApplication()
  private var openedSettings = false
  private var beforeLeaving = -1  // the position sampled right before Settings opens

  override func setUp() {
    continueAfterFailure = false
    // Without a monitor XCTest answers an interrupting alert by itself. This one claims it and taps nothing.
    addUIInterruptionMonitor(withDescription: "no alert is answered") { _ in true }
  }

  private func text(_ id: String) -> XCUIElement { app.staticTexts["reset-\(id)"] }

  private func facts() -> String {
    let values = Self.texts.map { "\($0)=\(text($0).exists ? text($0).label : "?")" }
    let error = text("error").exists ? " error=\(text("error").label)" : ""
    return values.joined(separator: " ") + error
  }

  /// Progress for the stall guard of the script, and a screenshot.
  private func step(_ name: String, _ values: String? = nil) {
    print("PROBE_RESET \(name) \(values ?? facts())")
    attachScreen("reset-\(name)", keep: .keepAlways)
  }

  private func tap(_ id: String) throws {
    let button = app.buttons["reset-\(id)"]
    guard button.waitForExistence(timeout: Self.bound) else { throw Failure(description: "no reset-\(id) button") }
    button.tap()
  }

  private func expect(_ values: [String: String], _ step: String) throws {
    let expectations = values.map { id, value in
      XCTNSPredicateExpectation(predicate: NSPredicate(format: "label == %@", value), object: text(id))
    }
    guard XCTWaiter().wait(for: expectations, timeout: Self.bound) == .completed else {
      throw Failure(description: "\(step): expected \(values), got \(facts())")
    }
  }

  private func sample() throws -> Int {
    try tap("sample")
    return Int(text("position").label) ?? -1
  }

  /// The player clock moves: 2 samples of a live player differ. A looping tone may wrap, so any change counts.
  private func expectMoving(_ name: String) throws {
    let deadline = Date().addingTimeInterval(Self.bound)
    var first = try sample()
    repeat {
      let next = try sample()
      if first >= 0, next >= 0, next != first { return step(name) }
      if first < 0 { first = next }
      print("PROBE_RESET \(name) waiting position=\(first),\(next)")
    } while Date() < deadline
    throw Failure(description: "\(name): the player clock does not move: \(facts())")
  }

  private static let slack = 300  // ms a returned position may be short of the one before leaving

  /// The position of a player that came back: not behind the one before leaving, and below `limit` when given.
  private func expectPosition(_ position: Int, _ name: String, limit: Int = .max) throws {
    guard beforeLeaving >= 0, position >= beforeLeaving - Self.slack, position < limit else {
      throw Failure(description: "\(name): position \(position), before leaving \(beforeLeaving)")
    }
  }

  private func startPlaying() throws {
    app.launchArguments = ["-ProbeMediaReset"]
    addTeardownBlock { [unowned self] in
      printLog()  // the end of each test, passed or failed
      leaveSettings()
      app.terminate()
    }
    app.launch()
    let play = app.buttons["reset-play"]
    let ready = XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == true AND enabled == true"), object: play)
    guard XCTWaiter().wait(for: [ready], timeout: 2 * Self.bound) == .completed else {
      throw Failure(description: "no player in the probe app: \(facts())")
    }
    step("launch")
    play.tap()
    try expect(["playing": "true", "wish": "true", "plays": "1", "failures": "0"], "play")
    step("playing")
    try expectMoving("moving")
  }

  private var settingsInFront: Bool { settings.state == .runningForeground }

  /// A query of a suspended app does not return: `settings` is asked only while it is in front.
  private func alertLabel() -> String? {
    let asked = settingsInFront ? [springboard, settings] : [springboard]
    return asked.map { $0.alerts.firstMatch }.first { $0.exists }?.label
  }

  /// 1 line before and after each action on Settings or between the apps, so a stall names its place.
  private func act(_ name: String, _ action: () -> Void) {
    print("PROBE_RESET before \(name)")
    action()
    print("PROBE_RESET after \(name)")
  }

  private func refuseAlert() throws {
    if let label = alertLabel() { throw Failure(description: "an alert is on screen, nothing was touched: \(label)") }
  }

  private func element(_ label: String) -> XCUIElement? {
    let exact = NSPredicate(format: "label == %@", label)
    return [settings.buttons, settings.staticTexts].map { $0.matching(exact).firstMatch }.first { $0.exists }
  }

  /// The part of the Settings page where a tap reaches the row: under the navigation bar, above the floating bottom content.
  /// `isHittable` is not enough, it was true for a row covered by the search field.
  private func freeBand() -> (top: CGFloat, bottom: CGFloat) {
    let height = settings.windows.firstMatch.frame.height
    let navigation = settings.navigationBars.firstMatch
    var bottom = height
    for bar in [settings.searchFields.firstMatch, settings.toolbars.firstMatch] where bar.exists && bar.frame.minY > height / 2 {
      bottom = min(bottom, bar.frame.minY)
    }
    return (navigation.exists ? navigation.frame.maxY : 0, bottom)
  }

  /// A quarter of the height, held at the end: no fling, so a row is not passed by.
  private func drag(back: Bool) {
    let low = settings.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.65))
    let high = settings.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.4))
    (back ? high : low).press(forDuration: 0.05, thenDragTo: back ? low : high, withVelocity: .slow, thenHoldForDuration: 0.1)
  }

  /// True after 2 reads of the frame agree.
  private func rests(_ element: XCUIElement) -> Bool {
    let deadline = Date().addingTimeInterval(Self.bound)
    var last = element.frame
    repeat {
      let next = element.frame
      if next == last { return true }
      last = next
    } while Date() < deadline
    return false
  }

  /// The row, at rest inside the free band. nil = the page never showed it.
  /// Missing, or an empty frame (an off-screen row has one): not seen, a swipe forward.
  /// A frame outside the band: a slow drag towards the band. It fails at once when that drag did not move the row.
  private func row(_ label: String) throws -> XCUIElement? {
    var seen: CGRect?
    var dragged: CGRect?  // the frame before the last slow drag
    for turn in 0..<40 {
      try refuseAlert()
      guard settingsInFront else { throw Failure(description: "Settings left the screen while looking for `\(label)`") }
      guard let found = element(label), !found.frame.isEmpty else {
        dragged = nil
        act("swipe row=\(label) turn=\(turn)") { settings.swipeUp(velocity: .default) }
        continue
      }
      let atRest = rests(found)
      let frame = found.frame
      if frame.isEmpty { continue }
      seen = frame
      let band = freeBand()
      if atRest, frame.minY > band.top, frame.maxY < band.bottom { return found }
      if frame == dragged {
        throw Failure(description: "`\(label)` stays covered, a drag did not move it: frame \(frame), free \(band.top)..\(band.bottom)")
      }
      dragged = frame
      let back = frame.minY <= band.top
      act("drag row=\(label) turn=\(turn) back=\(back) frame=\(frame)") { drag(back: back) }
    }
    if let seen { throw Failure(description: "`\(label)` never came clear of the bars, last frame \(seen)") }
    return nil
  }

  private func button(_ label: String) -> XCUIElement {
    settings.buttons.matching(NSPredicate(format: "label == %@", label)).firstMatch
  }

  /// `Reset Media Services` opens a sheet (iOS 27): 1 tap on `Reset All Media Services` does the reset.
  private func chooseResetAll() throws {
    let all = button("Reset All Media Services")
    guard settingsInFront, all.waitForExistence(timeout: Self.bound) else {
      throw Failure(description: "no `Reset All Media Services` button after the row, nothing else was tapped")
    }
    act("tap Reset All Media Services") { all.tap() }
    let gone = XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: all)
    guard XCTWaiter().wait(for: [gone], timeout: Self.bound) == .completed else {
      throw Failure(description: "the reset sheet did not close")
    }
  }

  /// A sheet left open by a failed run is closed with its own `Cancel`, never under a system alert.
  private func cancelResetSheet() {
    guard !springboard.alerts.firstMatch.exists, button("Reset All Media Services").exists else { return }
    let cancel = button("Cancel")
    if cancel.exists, cancel.isHittable { act("tap Cancel") { cancel.tap() } }
  }

  private var onRoot: Bool { settings.navigationBars["Settings"].exists }

  /// Goes back until the root page of Settings. Taps only a back button.
  private func goRoot() {
    let back = settings.navigationBars.buttons.matching(NSPredicate(format: "identifier == %@ OR label == %@", "BackButton", "Settings")).firstMatch
    for _ in 0..<3 where !onRoot && back.exists { act("tap back") { back.tap() } }
  }

  private func leaveSettings() {
    guard openedSettings else { return }
    act("cleanup activate settings") { settings.activate() }
    let inFront = settings.wait(for: .runningForeground, timeout: Self.bound)
    if inFront { cancelResetSheet() }
    if let label = alertLabel() {
      print("PROBE_RESET cleanup alert left alone: \(label)")
    } else if inFront {
      goRoot()
      print("PROBE_RESET cleanup settings-root=\(onRoot)")
    } else {
      print("PROBE_RESET cleanup settings did not come to the front, not asked")
    }
    act("cleanup terminate settings") { settings.terminate() }
  }

  private func missing(_ what: String) throws {
    #if targetEnvironment(simulator)
    step("skip-settings", what)
    throw XCTSkip("the Settings of this simulator has \(what): only the Settings step is skipped, the app part passed")
    #else
    throw Failure(description: "Settings has \(what), no other row was touched")
    #endif
  }

  /// Leaves the app, resets the media services once and returns to the app without a tap in it.
  private func resetMediaServices() throws {
    try refuseAlert()
    beforeLeaving = try sample()
    print("PROBE_RESET before-leaving position=\(beforeLeaving)")
    openedSettings = true
    act("terminate settings") { settings.terminate() }
    act("launch settings") { settings.launch() }
    guard settings.wait(for: .runningForeground, timeout: Self.bound) else { throw Failure(description: "Settings did not come to the front") }
    _ = settings.navigationBars.firstMatch.waitForExistence(timeout: Self.bound)
    goRoot()
    guard onRoot else { throw Failure(description: "Settings shows no root page titled `Settings` (another language?)") }
    step("settings", "root")
    guard let developer = try row("Developer") else { return try missing("no `Developer` row") }
    act("tap Developer") { developer.tap() }
    guard settings.navigationBars["Developer"].waitForExistence(timeout: Self.bound) else {
      throw Failure(description: "the Developer page did not open")
    }
    step("developer", "open")
    guard let reset = try row("Reset Media Services") else { return try missing("no `Reset Media Services` row") }
    act("tap Reset Media Services") { reset.tap() }
    step("reset", "tapped")
    try chooseResetAll()
    step("reset", "chosen")
    try refuseAlert()
    act("activate probe") { app.activate() }
    printLog()
  }

  /// The diagnostic list of the app. Only while the app is in front: a query of a suspended app does not return.
  private func printLog() {
    guard app.state == .runningForeground else { return print("PROBE_RESET log not read, the probe app is not in front") }
    print("PROBE_RESET log \(text("log").exists ? text("log").label : "?")")
  }

  private func expectReset() throws {
    let counted = XCTNSPredicateExpectation(predicate: NSPredicate(format: "label != %@", "0"), object: text("resets"))
    guard XCTWaiter().wait(for: [counted], timeout: Self.bound) == .completed else {
      throw Failure(description: "the app saw no media services reset: \(facts())")
    }
    printLog()
  }

  func testResumesAfterReset() throws {
    try startPlaying()
    try resetMediaServices()
    step("returned")
    try expectReset()
    let resumed = ["playing": "true", "wish": "true", "plays": "1", "failures": "0"]
    try expect(resumed, "resume")
    step("resumed")
    let first = try sample()
    step("position-after-reset", "before=\(beforeLeaving) first=\(first)")
    try expectPosition(first, "resumed", limit: beforeLeaving + 20_000)
    try expectMoving("moving-after-reset")
    try expect(resumed, "still resumed")
  }

  func testPausedStaysPaused() throws {
    try startPlaying()
    try tap("pause")
    try expect(["playing": "false", "wish": "false"], "pause")
    step("paused")
    try resetMediaServices()
    try expectReset()
    _ = try sample()  // one round trip through the app, so a state that follows the reset has arrived
    try expect(["playing": "false", "plays": "1"], "paused after reset")
    step("stayed-paused")
    // The paused player comes back where it stood, and a second `play()` goes on from there.
    let deadline = Date().addingTimeInterval(5)
    var position = try sample()
    while abs(position - beforeLeaving) > Self.slack, Date() < deadline { position = try sample() }
    step("position-after-reset", "before=\(beforeLeaving) position=\(position)")
    guard beforeLeaving >= 0, abs(position - beforeLeaving) <= Self.slack else {
      throw Failure(description: "paused: position \(position), before leaving \(beforeLeaving)")
    }
    try tap("play")
    try expect(["playing": "true"], "second play")
    let played = try sample()
    step("played-after-reset", "before=\(beforeLeaving) first=\(played)")
    try expectPosition(played, "second play")
  }
}
