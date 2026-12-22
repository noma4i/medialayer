import AVFoundation
import MediaLayer
import MediaLayerCapture
import MediaLayerUI
import SwiftUI

/// The text of the last report, shown on the phone so a person can read it next to the circle camera.
@MainActor
final class ProbeScreen: ObservableObject {
  static let shared = ProbeScreen()
  @Published var camera: MediaCamera?
  @Published var report = "MediaLayerProbe: waiting for the tests"
}

@main
struct ProbeApp: App {
  /// The app opens the layer at launch, as docs/getting-started.md says; `openMs` is the time it took.
  nonisolated(unsafe) static var openMs = 0
  static let opening = Task { () -> MediaLayer in
    UserDefaults.standard.set(true, forKey: "MLTrace")
    let started = Date()
    let layer = try await MediaLayer.open()
    openMs = Int(Date().timeIntervalSince(started) * 1000)
    return layer
  }

  var body: some Scene {
    WindowGroup {
      if CommandLine.arguments.contains("-ProbePermissionsOnly") {
        GrantsView()
      } else if CommandLine.arguments.contains("-ProbeMediaReset") {
        MediaResetView().mediaLayer(opening: Self.opening)
      } else {
        ProbeView().mediaLayer(opening: Self.opening)
      }
    }
  }
}

/// Permission-only mode for GrantTests: no layer, no recording. Each prompt starts from its own button.
struct GrantsView: View {
  @State private var state = "ready"
  @State private var camera = AVCaptureDevice.authorizationStatus(for: .video)
  @State private var microphone = AVCaptureDevice.authorizationStatus(for: .audio)

  var body: some View {
    VStack(spacing: 16) {
      Text(state).accessibilityIdentifier("state")
      Text(Self.name(camera)).accessibilityIdentifier("camera-status")
      Text(Self.name(microphone)).accessibilityIdentifier("microphone-status")
      if camera == .notDetermined {
        Button("request-camera") { ask(.video, "request-camera") }.accessibilityIdentifier("request-camera")
      }
      // The next prompt starts only after the camera is granted: a failure stops the chain.
      if microphone == .notDetermined && camera == .authorized {
        Button("request-microphone") { ask(.audio, "request-microphone") }.accessibilityIdentifier("request-microphone")
      }
    }
    .padding()
  }

  private func ask(_ type: AVMediaType, _ step: String) {
    state = step
    Task { @MainActor in
      let granted = await AVCaptureDevice.requestAccess(for: type)
      camera = AVCaptureDevice.authorizationStatus(for: .video)
      microphone = AVCaptureDevice.authorizationStatus(for: .audio)
      state = granted ? "granted" : "denied"
    }
  }

  private static func name(_ status: AVAuthorizationStatus) -> String {
    switch status {
    case .authorized: "authorized"
    case .notDetermined: "notDetermined"
    case .denied: "denied"
    case .restricted: "restricted"
    @unknown default: "unknown"
    }
  }
}

struct ProbeView: View {
  @ObservedObject private var screen = ProbeScreen.shared

  var body: some View {
    VStack(spacing: 16) {
      Group {
        if let camera = screen.camera {
          MediaCameraPreview(camera: camera)
        } else {
          Color.gray.opacity(0.2)
        }
      }
      .frame(width: 240, height: 240)
      .clipShape(Circle())
      Text(screen.report)
        .font(.system(size: 11, design: .monospaced))
        .frame(maxWidth: .infinity, alignment: .leading)
    }
    .padding()
  }
}
