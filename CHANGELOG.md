# Changelog

## Unreleased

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

## 3.76.0 - 2026-12-21

### Added

- An opening option lets the player switch HLS quality; it is off by default.
- A visible image that failed on a network error loads again by itself.
- Rust `Loader.load_shown` and `proxy::Attempt` let loads of one image share requests.

### Changed

- The Android library declares the ACCESS_NETWORK_STATE permission.
- Rust `LoadError` has `reason` and `transient` fields.
- Rust `Prefetcher.set_shown` replaces `unshow_whole`.
- Rust `PlaceVisibility.set` is replaced by paired `enter` and `leave` calls.

### Fixed

- A permanently rejected prefetch load stays stopped after an automatic resume.
- A visible image waits for a busy download lane while other downloads still progress.
- HLS films with many audio tracks start without loading each track on Android.
- A cancelled playback download keeps up to one block and can resume it.
- A visible `whole` image asks once per retry after an HTTP failure.

## 3.75.0 - 2026-12-21

### Changed

- iOS playback that is still wanted resumes by itself after a media services reset.
- An iOS audio activation refused by a dead media server pauses playback without a failure.
- Android decoder failures name the decoder, codec error and video output state first.

### Fixed

- A cached image whose file the system deleted downloads again without a failure.
- A disposed iOS player cannot silence a new player.
- Playback keeps its position after a media services reset on iOS.
- An interruption before the first sound keeps the play wish.

## 3.74.0 - 2026-12-21

### Added

- Each busy download holder reports its waiting requests and whether it is on screen.

## 3.73.0 - 2026-12-21

### Added

- A busy download failure names the downloads that hold the download lane.
- Video preparation failures on iOS name the platform error.

## 3.72.0 - 2026-12-21

### Added

- HLS playlists load in their own parallel lane, eight at once by default.
- A cache key pattern with a token group caches playlists and serves them with the current token.
- The cache keeps 500 MiB of device storage free and shrinks its budget itself.
- Cached playlists unopened for seven days are removed.

### Fixed

- A response the cache cannot store reaches the player without a second download.
- Long HLS playlists reach the player without a delay that grew with each playlist.

## 3.71.0 - 2026-12-20

### Added

- Disk budget caps per media kind beside the shared budget.
- Cache key rewrite patterns let tokenized media URLs share one cache entry.

### Changed

- Android supports API level 30 and later.
