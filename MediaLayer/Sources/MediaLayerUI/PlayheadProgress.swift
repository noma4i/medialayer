import Foundation
import MediaLayer
import SwiftUI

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
