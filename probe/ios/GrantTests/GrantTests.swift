import XCTest

/// Helpers both UI test cases use.
struct Failure: Error, CustomStringConvertible { let description: String }

extension XCTestCase {
  func attachScreen(_ name: String, keep: XCTAttachment.Lifetime = .deleteOnSuccess) {
    let attachment = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
    attachment.name = name
    attachment.lifetime = keep
    add(attachment)
  }

  func waitLabel(_ element: XCUIElement, _ expected: String, timeout: TimeInterval) -> Bool {
    let match = XCTNSPredicateExpectation(predicate: NSPredicate(format: "label == %@", expected), object: element)
    return XCTWaiter().wait(for: [match], timeout: timeout) == .completed
  }
}

/// Answers the camera and microphone prompts of MediaLayerProbe, and nothing else.
/// Only a SpringBoard alert of this app, with the known title and usage text of the expected step, gets a tap.
final class GrantTests: XCTestCase {
  private enum Step: CaseIterable {
    case camera, microphone

    var noun: String { self == .camera ? "Camera" : "Microphone" }
    var button: String { "request-\(noun.lowercased())" }
    var status: String { "\(noun.lowercased())-status" }
    var usage: String {
      self == .camera ? "MediaLayerProbe records a test clip with the camera." : "MediaLayerProbe records the sound of a test clip."
    }
  }

  private struct NoPrompt: Error, CustomStringConvertible { let description: String }

  private static let bound: TimeInterval = 5
  private static let dontAllow = ["Don\u{2019}t Allow", "Don't Allow"]
  private let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
  private let app = XCUIApplication()

  override func setUp() { continueAfterFailure = false }

  /// Current and legacy title of the own prompt for the step, with curly and straight quotes.
  private static func titles(for step: Step) -> [String] {
    ["\u{201C}MediaLayerProbe\u{201D}", "\"MediaLayerProbe\""].flatMap {
      ["Allow \($0) to access your \(step.noun.lowercased())?", "\($0) Would Like to Access the \(step.noun)"]
    }
  }

  /// The title and the usage text are 2 distinct exact texts of the alert, in any order.
  private static func matches(texts: [String], step: Step) -> Bool {
    texts.contains(step.usage) && texts.contains { titles(for: step).contains($0) }
  }

  private func shot(_ name: String) {
    attachScreen(name)
    print("PROBE_GRANTS shot \(name)")
  }

  private func launch() {
    app.launchArguments = ["-ProbePermissionsOnly"]
    app.launch()
    shot("launch")
  }

  private func text(_ id: String) -> String { app.staticTexts[id].label }

  /// The alert on screen with its label and static texts, or nil.
  private func alertFacts() -> (alert: XCUIElement, texts: [String])? {
    let alert = springboard.alerts.firstMatch
    guard alert.exists else { return nil }
    return (alert, [alert.label] + alert.staticTexts.allElementsBoundByIndex.map(\.label))
  }

  private func waitGone(_ alert: XCUIElement) -> Bool {
    let gone = XCTNSPredicateExpectation(predicate: NSPredicate(format: "exists == false"), object: alert)
    return XCTWaiter().wait(for: [gone], timeout: Self.bound) == .completed
  }

  private func waitText(_ id: String, _ expected: String) -> Bool {
    waitLabel(app.staticTexts[id], expected, timeout: Self.bound)
  }

  /// Presses the step button and waits for the alert itself: the app is covered by it.
  /// Returns the alert only for an exact match. A mismatch is a failure, an absent alert is `NoPrompt`.
  private func raisePrompt(_ step: Step) throws -> XCUIElement {
    let button = app.buttons[step.button]
    guard button.waitForExistence(timeout: Self.bound) else { throw Failure(description: "no \(step.button) button") }
    button.tap()
    guard springboard.alerts.firstMatch.waitForExistence(timeout: Self.bound), let facts = alertFacts() else {
      throw NoPrompt(description: "no prompt in \(Self.bound) s for \(step.noun)")
    }
    shot("prompt-\(step.noun.lowercased())")
    guard Self.matches(texts: facts.texts, step: step) else {
      throw Failure(description: "the alert is not the \(step.noun) prompt of MediaLayerProbe")
    }
    return facts.alert
  }

  /// Denies the pending prompt of this app only. A foreign alert is never touched or named.
  /// Returns true after the prompt is gone, or when no alert was pending.
  private func denyPending() -> Bool {
    guard let facts = alertFacts() else { return true }
    shot("pending")
    guard Step.allCases.contains(where: { Self.matches(texts: facts.texts, step: $0) }) else {
      print("PROBE_GRANTS foreign alert left alone")
      return false
    }
    let deny = facts.alert.buttons.matching(NSPredicate(format: "label IN %@", Self.dontAllow)).firstMatch
    guard deny.exists else { return false }
    deny.tap()
    return waitGone(facts.alert)
  }

  /// Runs on every exit of a test that raised prompts: deny, check again, only then the marker.
  /// The result tells the caller whether it may terminate the app.
  @discardableResult
  private func recover() -> Bool {
    let denied = denyPending()
    shot("after-cleanup")
    let clear = denied && !springboard.alerts.firstMatch.exists
    if clear { print("PROBE_GRANTS_CLEAR") } else { XCTFail("a prompt is still pending, not cleared") }
    return clear
  }

  private func grant(_ step: Step) throws {
    let status = text(step.status)
    if status == "authorized" { print("PROBE_GRANTS skip \(step.noun)"); return }
    guard status == "notDetermined" else { throw Failure(description: "\(step.noun) is \(status), no prompt can appear") }
    let alert = try raisePrompt(step)
    let allow = alert.buttons.matching(NSPredicate(format: "label == %@", "Allow")).firstMatch
    guard allow.exists else { throw Failure(description: "no exact Allow button") }
    allow.tap()
    guard waitGone(alert), waitText("state", "granted"), waitText(step.status, "authorized") else {
      throw Failure(description: "\(step.noun) not granted: state \(text("state"))")
    }
  }

  func testGrants() throws {
    launch()
    defer { if recover() { app.terminate() } }
    for step in Step.allCases { try grant(step) }
  }

  /// Recovery for an interrupted run. Does not launch the app.
  func testDismissPending() {
    recover()
  }

  /// Simulator only: a real prompt of this app, then the failure path. The prompt must end denied and gone.
  func testFailurePathDeniesOwnPrompt() throws {
    #if targetEnvironment(simulator)
    launch()
    defer { if recover() { app.terminate() } }
    guard text(Step.camera.status) == "notDetermined" else { throw XCTSkip("camera is \(text(Step.camera.status)), no prompt to fail on") }
    do { _ = try raisePrompt(.camera) } catch let error as NoPrompt { throw XCTSkip("simulator hardware absent: \(error)") }
    XCTAssertTrue(recover())
    XCTAssertTrue(waitText("state", "denied"), "state after Don't Allow: \(text("state"))")
    XCTAssertEqual(text(Step.camera.status), "denied")
    XCTAssertEqual(text(Step.microphone.status), "notDetermined", "no next prompt after a failure")
    XCTAssertFalse(app.buttons[Step.microphone.button].exists)
    #else
    throw XCTSkip("simulator only")
    #endif
  }

  func testMatchesOnlyOwnPromptOfStep() {
    for step in Step.allCases {
      let noun = step.noun.lowercased()
      let other = Step.allCases.first { $0 != step }!
      for quote in [("\u{201C}", "\u{201D}"), ("\"", "\"")] {
        let current = "Allow \(quote.0)MediaLayerProbe\(quote.1) to access your \(noun)?"
        let legacy = "\(quote.0)MediaLayerProbe\(quote.1) Would Like to Access the \(step.noun)"
        for title in [current, legacy] {
          XCTAssertTrue(Self.matches(texts: [title, step.usage], step: step), "own prompt")
          XCTAssertTrue(Self.matches(texts: [step.usage, title], step: step), "order does not matter")
          XCTAssertFalse(Self.matches(texts: [title, other.usage], step: step), "mismatched usage")
          XCTAssertFalse(Self.matches(texts: [title], step: step), "usage is a distinct text")
          XCTAssertFalse(Self.matches(texts: [title, step.usage], step: other), "different step")
        }
        let unknown = "Allow \(quote.0)Other\(quote.1) to access your \(noun)?"
        XCTAssertFalse(Self.matches(texts: [unknown, step.usage], step: step), "unknown app")
      }
    }
  }
}
