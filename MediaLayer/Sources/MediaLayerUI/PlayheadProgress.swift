import Foundation
import MediaLayer
import SwiftUI

/// The whole seconds left of the video a source plays, for a countdown label. It follows the reports of the player and changes only with the number. The view only reads: it mounts and plays nothing.
public struct MediaVideoRemainingSeconds<Content: View>: View {
  @ResolvedMediaContext private var context
  @State private var shown: Shown?
  private let item: MediaItem
  private let durationSeconds: Double
  private let content: (Int) -> Content

  public init(_ source: some MediaSource, durationSeconds: Double, @ViewBuilder content: @escaping (Int) -> Content) {
    self.item = source.item
    // NaN never equals itself and would restart the task on every update.
    self.durationSeconds = durationSeconds.isFinite && durationSeconds > 0 ? durationSeconds : 0
    self.content = content
  }

  public var body: some View {
    content(seconds(of: scope))
      .task(id: scope) { await follow(scope) }
  }

  private struct Scope: Equatable {
    let url: String
    let slots: ObjectIdentifier?
    let durationSeconds: Double
  }

  private struct Shown {
    let scope: Scope
    let seconds: Int
  }

  private var scope: Scope {
    Scope(url: item.url, slots: context.map { ObjectIdentifier($0.slots) }, durationSeconds: durationSeconds)
  }

  private func seconds(of scope: Scope) -> Int {
    if let shown, shown.scope == scope { return shown.seconds }
    return RemainingSeconds.of(durationSeconds: scope.durationSeconds, fraction: 0)
  }

  private func follow(_ scope: Scope) async {
    shown = nil
    guard scope.durationSeconds > 0, let slots = context?.slots else { return }
    let key = await SourceKey.of(item)
    guard !Task.isCancelled else { return }
    for await fraction in slots.progress.stream(for: key, resetsOnSlotLoss: true) {
      guard !Task.isCancelled else { return }
      let next = RemainingSeconds.of(durationSeconds: scope.durationSeconds, fraction: fraction)
      if next != seconds(of: scope) { shown = Shown(scope: scope, seconds: next) }
    }
  }
}

enum RemainingSeconds {
  static func of(durationSeconds: Double, fraction: Double) -> Int {
    guard durationSeconds.isFinite, durationSeconds > 0 else { return 0 }
    return Int(min(durationSeconds * (1 - min(max(0, fraction), 1)), Double(Int32.max)))
  }
}

/// The position of the video a source plays, drawn between the reports of the player. The view only reads: it mounts and plays nothing.
public struct MediaVideoProgress<Content: View>: View {
  @ResolvedMediaContext private var context
  @State private var playhead = AudioPlayhead()
  private let item: MediaItem
  private let content: (Double) -> Content

  public init(_ source: some MediaSource, @ViewBuilder content: @escaping (Double) -> Content) {
    self.item = source.item
    self.content = content
  }

  public var body: some View {
    TimelineView(.animation(paused: playhead.anchor.perMs == 0)) { context in
      content(playhead.progress(at: context.date))
    }
    .task(id: item.url) { await follow() }
  }

  private func follow() async {
    playhead = AudioPlayhead()
    guard let slots = context?.slots else { return }
    let key = await SourceKey.of(item)
    guard !Task.isCancelled else { return }
    for await report in slots.progress.reports(for: key) {
      playhead = AudioPlayhead(anchor: playheadNext(shown: playhead.anchor, report: report))
    }
  }
}
