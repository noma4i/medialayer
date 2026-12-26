# Changelog

## Unreleased

### Fixed

- Android and iOS distinguish unreadable image headers from pixel decoding failures.
- Android shows, crops and sends HEIC photos that the system decoder cannot read.
- Prefetch that nothing waits for reports no failure when downloads are busy.
- iOS playback resumes after the system destroys the audio session.
- Cache write failures identify the failed operation and error class.
- Android avoids a crash when tone preparation overlaps closing the media layer.

## 3.81.1 - 2026-12-24

### Fixed

- Android displays cached images immediately when tiles return at the same size.

## 3.81.0 - 2026-12-23

### Added

- Show remaining video seconds without updating the countdown on every frame.

## 3.80.2 - 2026-12-23

### Fixed

- SwiftUI images load when the source changes before the first frame.

## 3.80.1 - 2026-12-23

### Fixed

- Keep files stored in the last second before a close in the cache.

## 3.80.0 - 2026-12-23

### Added

- Add Apple TV support (tvOS 17) in MediaLayer and MediaLayerUI.

## 3.79.0 - 2026-12-22

### Added

- Add the iOS product MediaLayerCapture for the camera and voice recorder.

### Changed

- iOS camera and voice recording need `import MediaLayerCapture`.

## 3.78.1 - 2026-12-22

### Fixed

- iOS image content gets a ready state only with the drawn image.

## 3.78.0 - 2026-12-22

### Added

- Android plays a video with another decoder after two decoder failures.
- Android remembers the decoder that works on the phone until a firmware update.

### Fixed

- A video that fails before the user sees it reports no playback failure.
- A failed video gets all its retries again when the user returns to it.

## 3.77.1 - 2026-12-22

### Fixed

- Several native callbacks that return their first results at once do not crash Android.

## 3.77.0 - 2026-12-22

### Changed

- Generated Swift types come from the binary `MediaLayerBridge` module, so rebuild apps.
- The `medialayer.swift` release attachment is for information only.

### Removed

- Swift `RustBuffer` UniFFI converters are internal, so apps cannot call them.
