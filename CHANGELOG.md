# Changelog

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
- Android decoder failures name the decoder, codec error and surface state first.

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

## 3.70.0 - 2026-12-20

### Changed

- Android supports API level 31 and later.

## 3.69.1 - 2026-12-19

### Fixed

- Outgoing items accept a valid original after an earlier file was missing.
- Android failure subscribers receive only events published after they subscribe.
- Outgoing image covers and remote checks respect the memory budget and report refusals.
- Android restores the outgoing image cover when a replacement loads or fails.
- Seeking after cache removal uses the updated media length.
- Clearing all media removes cached image tones.
- Android outgoing items share state across list recycling and ignore superseded downloads.
- Android outgoing images accept late BlurHash covers, and outgoing videos keep their covers.
- Android video recording uses higher resolutions when available for the requested aspect ratio.

## 3.69.0 - 2026-12-18

### Added

- MediaLayer remoteFile reads a remote file through the media disk cache.

## 3.68.1 - 2026-12-18

### Fixed

- Images keep their loaded picture while their frame shrinks in a resize animation.

## 3.68.0 - 2026-12-17

### Added

- Capture profiles add aspect, square crop, output size, start zoom, Center Stage, mirror options.
- PhotoVideo capture mode takes photos and videos on one camera preview.
- MediaCamera setZoom sets an absolute zoom in main lens units with an optional ramp.
- Camera state reports measured camera facts and reachable zoom stops before the first take.
- MediaCamera focus and releaseFocus set and release tap focus at a preview point.
- Front photos can use an app-drawn screen flash with an acknowledgement and a timeout.
- The ultraWide profile option opens the iPhone ultra-wide back camera set.
- The flipWhileRecording profile option keeps a take across a lens change on capable cameras.

### Changed

- setTorch and setPhotoFlash with off, on and auto modes replace the single flash control.
- Camera photos and takes are written at the profile preset size on every phone.

### Removed

- MediaCamera setFlash, CameraState flash and CameraState hasFlash are removed.

## 3.67.1 - 2026-12-17

### Fixed

- iOS rejects camera recordings with missing or entirely silent microphone audio.
- iOS keeps the audio bitrate within encoder limits when rotating camera recordings.

## 3.67.0 - 2026-12-17

### Added

- Audio traces show system state changes and recording refusal reasons.

### Fixed

- Foreground recording requests recheck microphone access after an interruption without an end notification.

## 3.66.1 - 2026-12-15

### Fixed

- Video position updates avoid blocking the main thread on iOS.

## 3.66.0 - 2026-12-15

### Changed

- Uniform looping Android GIFs share frame timing at normal speed.
- Their first frame varies up to half its duration.

### Fixed

- Android GIFs play at the correct speed.

## 3.65.0 - 2026-12-13

### Changed

- HLS segments share initialization URLs.
- Rust `Chunk.init` uses `Option<Arc<str>>`.

### Fixed

- Background whole downloads respect limits.
- Whole download admission takes constant time.
- Re-declaring a failed replacement works.
- Header variants report readiness correctly after purge and clear.
- Outgoing copy recovery and retention work correctly.
- Ready outgoing copies clean up their covers.
- Background redeclaration renews kept original timestamps.
- Streaming works with one-byte buffers.
- Swift concurrency warnings are resolved.

## 3.64.0 - 2026-12-13

### Added

- `MediaFailure.download` reports occupancy, limit, and oldest age on slot timeout.
- `MediaPreparer.run` offers optional `photoFailure` diagnostics on the second read.

## 3.63.1 - 2026-12-13

### Fixed

- `MediaWholeHold.add` processes only new sources instead of every held source.

## 3.63.0 - 2026-12-10

### Added

- Kotlin `MediaVideo` takes `output = VideoOutputMode.Direct` to draw video through a `SurfaceView`.

## 3.62.2 - 2026-12-07

### Fixed

- A superseded Android zoom or flash step is not reported as a camera failure.
- The cache rebuilds its index when the system deletes cache files.

## 3.62.1 - 2026-12-03

### Fixed

- A proxy download slot timeout is reported as local capacity, not origin status 503.
- An iOS deactivation after the media server died is not reported as a session failure.

## 3.62.0 - 2026-12-03

### Changed

- The playback recovery pass reports stage Recovered instead of a Play failure.
- A Play failure reason carries the error domain and code on both platforms.

### Fixed

- A reused iOS player keeps the cover until the new video shows its first frame.
- The recovery pass leaves a player alone while the proxy still delivers its bytes.
- Prefetch waits until the playing video is Ready, also when its playlist is cached.

## 3.61.2 - 2026-12-03

### Fixed

- A video mounted playing on Android declares one start instead of two.
- Releasing the camera preview no longer crashes the capture session on iOS.

## 3.61.1 - 2026-12-02

### Fixed

- `imageSize` reads the pixel size of HEIF (HEIC, AVIF) images, turned by `irot`.
- `imageSize` reads past the first 1 MiB to find the JPEG or HEIF size.

## 3.61.0 - 2026-12-01

### Added

- Android camera previews offer a direct surface mode.

### Fixed

- Android video placeholders are resolved off the main thread.
- Android camera construction avoids reading the cache directory on the main thread.
- Android crop file checks run off the main thread.
- Android image and window views no longer miss a visibility or data change that lands while their observer starts.

## 3.60.0 - 2026-11-27

### Changed

- A player that becomes heard always takes the audio session for exclusive playback and asks for it again on every heard start, whatever audioFocus MediaLayer was opened with; other apps' sound stops (owner rule: a user play always plays).

### Fixed

- A new play clears an interruption pause; leaving any blocked audio state clears it too; a granted session ask leaves Android transient focus loss; a failed re-ask keeps the playback that was already held.
- iOS and Android re-read the call and audio-mode state on every foreground, so a stale call no longer blocks playback after the next return.
- The local proxy stays reachable: a rebind binds the new listener before closing the old one, survives a cancelled caller, rebinds after repeated accept errors, and reports Unhealthy when a rebind fails; every reload refreshes the playback route.
- Proxy permit waits end after 10 s with a 503, a direct body the player stopped reading releases its permit, and the memory step returns after the ledger frees room or 10 s after the last warning. Android background trim levels are no longer memory pressure.
- A native player call that does not return in 8 s, or two loads of one key without Ready, replace that player; Play on a failed or never-ready preload reloads at once; the foreground restore waits for the proxy repair.
- A visible item that should play and is not Ready after 6 s gets one recovery pass (proxy repair, new player), traced as `core heal reason=..` and reported as a Play failure 'healed ..'.
- The stage timer loop and the system signal worker restart after a panic, with a backoff from 100 ms to 5 s.
- Android: unloading a slot no longer clears a view that shows another slot.

## 3.59.0 - 2026-11-27

### Added

- FailureStage.play: a video or audio that the player finally gives up on is reported to the failure listeners with the player's error text. Apps with an exhaustive switch over FailureStage add the case.

### Fixed

- Android: a return within 700 ms of hiding the app keeps video playing; background comes only from the process stop.

## 3.58.0 - 2026-11-27

### Fixed

- iOS front photo is no longer mirrored by the platform default of the photo connection; like Android, only CaptureProfile.mirrorFrontPhoto mirrors it. Apps that flipped the iOS front photo themselves drop that flip.

## 3.57.0 - 2026-11-26

### Added

- CaptureProfile.mirrorFrontPhoto (default false): the front photo and its preview are mirrored by the library, Android and iOS.

### Fixed

- iOS: a take is recorded at Apple's upright capture angle of its lens (3.53.3 hardcoded 90 and turned every front take on iPhone 17 by 90 degrees), a take held in landscape still keeps the portrait frame.
- Android front camera preview follows mirrorFrontVideo exactly like the recorded take again (3.53.4 made the preview the opposite of the take).

## 3.56.1 - 2026-11-26

### Added

- The media DSL takes `blurhash :<field>` in `video`; generated Swift and Kotlin video sources carry blurHash.

## 3.56.0 - 2026-11-26

### Added

- The MediaLayer trace logs the camera preview mirror (camera preview lens=... mirrorFrontVideo=... previewMirrored=...), Android and iOS.

### Changed

- A remote video without a cover shows its blurHash until the first frame (Android and iOS); before it showed nothing.

## 3.55.0 - 2026-11-26

### Added

- Android MediaImage takes alignment and colorFilter (like Compose Image); iOS MediaImage takes alignment and tint.

## 3.54.0 - 2026-11-26

### Added

- MediaProbeOutcome.File carries durationMs (null for images and containers without a duration), Android and iOS. A Swift `case .file(...)` pattern or a Kotlin `MediaProbeOutcome.File(...)` call needs the new field.

## 3.53.6 - 2026-11-26

### Fixed

- Android draws a picture that is already in memory (the preview of a `MediaImage`, the cover of a `MediaVideo`) in the first frame of a new page, before the place is reported on screen; before, the area stayed empty for 1-2 frames.

## 3.53.5 - 2026-11-25

### Fixed

- Android `MediaAudio` no longer loops: a voice ends and reports Ended, like iOS.
- A place that gets the play right (for example a short local sound) gets a player slot even when the prefetch window holds every slot; before, its play was dropped with no state change.

## 3.53.4 - 2026-11-24

### Fixed

- Android front camera viewfinder is no longer mirrored when the profile does not mirror the front video (photo), like iOS.

## 3.53.3 - 2026-11-24

### Fixed

- iOS landscape recordings keep the portrait preview frame instead of leveling to the horizon, like Android.

## 3.53.2 - 2026-11-23

### Fixed

- An image of another size stays available when the largest decode of the same source leaves memory, on both platforms.
- Android `MediaImage` passes `Ready` to its content while it draws the same picture of another size, like iOS.
- Android draws that picture in the first frame of a new `MediaImage`, its preview and a `MediaVideo` cover.

## 3.53.1 - 2026-11-23

### Fixed

- A `MediaImage` preview and a `MediaVideo` cover show the same picture already decoded at another size from the first frame, on both platforms.

## 3.53.0 - 2026-11-23

### Changed

- `MediaImage` shows the same picture already decoded at another size in its first frame, then the requested size replaces it.
- The tone of a video with a cover is documented as the tone of the cover.

## 3.52.0 - 2026-11-22

### Added

- `importMedia` takes a `directory` to copy into; the directory is created when missing.

## 3.51.0 - 2026-11-21

### Added

- `MediaImage` takes `backdrop: .blurred(radius:)` to fill its frame with a blurred copy of the image.
- `importMedia` takes a `progress` callback with copied and total bytes.

### Changed

- `MediaCropper` shows a screen-size photo at once, then a sharper decode replaces it.

### Fixed

- A free crop frame grows when two fingers spread and shrinks when they pinch.

## 3.50.3 - 2026-11-21

### Added

- `OutgoingMedia` keeps the sent original on screen until the server copy is cached and decoded.
- `OutgoingMediaView` takes a cover, a loader and a failure view per phase on both platforms.
- `Media.outgoing(key:)` returns a sent item and its phase from anywhere in the app.
- `OutgoingTesting.install` and `reset` let app tests drive an outgoing item with the testing fakes.
- `OutgoingMedia.prepareCover` returns when the cover is decoded, so a row shows it at once.

### Changed

- A mirrored iOS front take is delivered with the mirror in its pixels and no reflection matrix.

### Fixed

- iOS `MediaImage` draws its preview while a switched source prepares, without an empty frame.
- An outgoing item takes a local file declared after the item was created.
- The outgoing cover is drawn from the first frame, the blur hash shows until it decodes.
- The iOS outgoing loader and failure view fill the view frame, not the filled picture.

## 3.49.0 - 2026-11-20

### Added

- `MediaPreparer` prepares video and photo files by a descriptor, on both platforms.
- `mediaPrepareDescriptor` builds the descriptor of a video or photo intent.
- `mediaPrepareImportDescriptor` upgrades a saved 6.43 preparation row once.

### Removed

- `prepareVideo` and `prepareImage` on Swift `MediaLayer` and Kotlin `MediaLayer`, with no deprecated layer.
- `planVideo` and `planVideoSized` are no longer exported to the platforms.

### Changed

- A camera photo is turned upright by `encodeImage` and keeps its memory admission.
- `MediaCropResult` is applied through `PhotoEdit` and `MediaPreparer`, not `prepareImage`.

### Fixed

- iOS camera preview no longer blinks when a take starts.
- iOS `MediaPreparer` flattens a JPEG's transparency onto white, like Android and `encodeImage`, instead of black.
- Android `MediaImage` keeps a shown image when its source gains a blurHash for the same url, instead of drawing the blurHash until restart.
- Whole downloads that failed no longer fill the whole queue and refuse new ones.
- iOS reports no failure when the system refuses the audio session in the background.

## 3.48.0 - 2026-11-20

### Changed

- Camera video is recorded by the system writers again, as in 3.33.1: iOS `AVCaptureMovieFileOutput`, Android CameraX `Recorder`. Orientation and the front mirror come from the platform; the library adds no angle of its own.
- The camera preview mirrors exactly when the recorded file does: the front lens with `mirrorFrontVideo`, so preview, file and bubble show the same picture.
- `RecordEnd.microphoneLost` is no longer produced: the system writers own the microphone during a take.

### Fixed

- iOS takes longer than 10 s keep their audio track: the movie is written in one piece, not in fragments.
- A stop waiting when the layer closes ends with `interrupted` on Android, never hangs.

## 3.47.0 - 2026-11-20

### Added

- `CapturedClip.end` tells how a take ended, including the new `RecordEnd.microphoneLost`.

### Changed

- A microphone lost mid-take ends the take and delivers the clip with its sound.

### Fixed

- iOS stop never waits forever for the sound of a dead microphone.
- The camera preview is transparent until its first frame on both platforms.
- iOS preview layer no longer triggers a layout off the main thread.

## 3.46.0 - 2026-11-19

### Changed

- A refused memory reservation tells its cause: closed layer is notReady, full budget is memory.
- Android takes clip length and frame from its writer, never reading the file.

### Fixed

- iOS stop waits until the sound reaches the last video frame.
- iOS judges clip sound by the write-time ledger, never reading the file back.
- iOS front camera of iPhone 17 records upright: the take angle comes per lens.
- iOS preview and camera state follow a camera swapped on a mounted view.

## 3.45.0 - 2026-11-19

### Added

- `MediaTakeProgress(recorder)` and `rememberTakeProgress(recorder)` draw the voice take smoothly.

### Fixed

- A camera clip is judged for its sound while it records, the file is not read back after stop.
- iOS records upright frames from the camera, so no re-encode runs after stop.

## 3.44.0 - 2026-11-19

### Added

- `MediaVideoProgress` and `rememberPlayheadProgress(source)` draw the video position smoothly between player reports.
- `MediaTakeProgress` and `rememberTakeProgress(camera)` draw the running take against its limit smoothly.

## 3.43.0 - 2026-11-19

### Added

- iOS trace lines go to the unified log, switched on by the MLTrace user default.
- A trace line names a url that a place shows with another strategy than its whole hold.

### Fixed

- A video camera keeps its session graph still while a take starts and ends, so the preview does not flicker.
- A shown video place loads its whole before preload wholes queued ahead of it.
- A recorded video takes the turn of its preview, so no device pose turns it.
- A late encoder failure after a normal camera take end no longer warns on a dead thread.
- Camera clips read sound coverage from the packet table, and a rounded video end is no defect.

## 3.42.0 - 2026-11-19

### Added

- CameraRefusal audioTrackBroken: a clip whose sound track fails the coverage check, not microphoneSilent.

### Changed

- A voice or camera start retries the microphone three times, 1 s each, 200 ms apart.

### Fixed

- A shown whole-strategy place is never failed by the full whole queue.
- Android camera recording is not dropped by a GL error left by an earlier call.
- Android: a camera take started right after a voice stop waits for its microphone, not a silent-microphone refusal.
- A screen recreate no longer makes the process media environment Closed on Android and iOS.
- A voice start right after a camera take records instead of hanging while the preview lives.
- A voice start during a camera take is refused as microphone busy at once.
- A camera clip with a one-sample audio joint is no longer refused as a broken sound track.
- An Android microphone source silenced before its first sound now ends the waiting voice start.
- An Android audio input starts only after the input stopped for it released its AudioRecord.
- Microphone availability shows no sound only on a silence the platform reports.
- A recording of another app shows otherApp and no longer refuses a start.

## 3.41.2 - 2026-11-18

### Fixed

- Android voice and camera recordings end only after their microphone is released, so the next start is not refused.

## 3.41.1 - 2026-11-18

### Fixed

- iOS MediaLayerTesting package now depends on MediaLayerUI.
- Docs: a camera start with sound returns with the first live sound.

## 3.41.0 - 2026-11-18

### Added

- `MediaAudioDriver` in the testing modules drives call, silence, interruption and revoke on the real link.
- Add `NoSound` to microphone availability.
- Add `permissionNotAsked` to microphone availability; `permissionDenied` now means asked and refused.
- `Media.retry(source)` reloads a failed source without remounting its places.
- `VoiceState.recordedMs` publishes the elapsed recording time.
- `MediaVoiceRecorder` accepts `minTakeMs` and refuses shorter takes.
- Each place publishes `PlaybackState` with playing, wish, pause reason and play refusal.
- `MediaVideo(onPlaybackChange:)` reports each change of the core `PlaybackState`.
- Swift `AudioPlayback` gains `play()` and `pause()` like Kotlin `AudioControl`.
- `readRoute(item)` returns the local proxy route without starting playback.
- `MediaVoiceRecorder.state` and `states` show the take, its phase and its outcome.
- `CameraState` gains `take` and `outcome`, and `CameraPhase` gains `closed`.
- `MediaCallAudio.route` shows the applied call output or its failure.
- `Media.failures` streams every native failure with its source, domain and code.
- The screen stays on while sound plays, a camera previews or a call runs.
- One core rule owns the audio session, audio focus, recording and calls on both platforms.
- `callAudio(kind)` takes a CallKit, Telecom or unmanaged call with call states.
- `microphoneAvailability` names who holds the microphone, including calls of other apps.
- `VoiceRefusal` and `CameraRefusal` gain `interrupted` and `microphoneSilent`.
- A video take with sound starts only while the microphone sound flows.
- `CameraRefusal.microphoneBusy` names a camera refusal caused by a busy microphone.
- The trace writes audio session steps, recording holders and camera audio tracks.

### Changed

- `MediaVoiceRecorder.start` returns after the first live PCM, with the file already open.
- A voice source without sound ends the take once with `microphoneSilent` and no file.
- `MediaVoiceRecorder` leaves the microphone permission to the app on iOS and Android.
- Android voice records through the audio input owner and MediaCodec, without `MediaRecorder`.
- Android camera reads encoder profiles from the CameraX provider.
- Android camera video `CONFIGURE_FAILED` names the refused plan step and the camera facts.
- `playUrl` returns a library `MediaPlayer` with its own playback state.
- A play during a call or recording is refused and shows its refusal.
- After the library forgets a wish, one Play plays again.
- `MediaError.Voice` carries the `VoiceRefusal` reason.
- Kotlin `MediaCallKind.Telecom` takes the call endpoint control of the app.
- Speaker changes of CallKit and Telecom calls route without a new audio session.
- A lost or failed call session shows the call as interrupted until it returns.
- `microphoneAvailability` follows permission changes, other apps and refused sessions.
- Closing the layer ends cameras, recorders, calls, volume and availability streams.
- The audio session changes only after the recorder and players stopped.
- Swift `statsStream` throws its failure: read it with `for try await`.
- Kotlin `readVolume` is a suspend function and reads the volume off the main thread.
- `FailureListener` gains `closed`, and failure streams end when the layer closes.
- `Media.muted` changes only after the core accepted the mute.
- `clear` returns the error of the cache instead of hiding it.
- `PlaceInput` gains `playGeneration`: Kotlin callers pass its fields by name.
- A recording pauses playback, and its end resumes nothing.
- A lost headphone or Bluetooth output pauses playback and keeps `Media.muted` unchanged.
- An interruption resumes playback only when the system allows it.
- Android players share one audio focus request held by the library.
- The iOS recording session keeps headphones and Bluetooth as the output.
- `callAudio(kind)` throws `Closed` after the layer closes, and Swift `callAudio` is `async throws`.
- Kotlin `MediaVoiceRecorder.start` is a suspend function.
- Audio session, focus and speaker errors reach `Media.failure` with their system domain and code.
- The audio session follows the recording and playback demand after any system event.
- Internal test hooks do no work in release builds.
- A recording outcome is given once, a second stop is refused until the next start.
- A recording is turned upright while stopping, and a cancel stops the conversion.
- A recorded video comes out upright in its pixels, with no rotation tag.

### Fixed

- Android camera: a cancelled `takePhoto` no longer leaves its photo file behind.
- Android camera: closing the layer now stops the camera thread too.
- Android camera: `clip(take)` no longer waits on the camera queue.
- Android camera: a clip stays until `clip(take)` or close.
- Android recording admission reads the microphone permission of that moment.
- iOS availability follows the first grant of the system prompt.
- Android camera and voice together no longer read as another app recording.
- `microphoneAvailability` read after close ends at once on both platforms.
- iOS animated frames and still images now share one `imageMemoryBytes` budget.
- iOS image playback rate ignores infinite, NaN and non-positive values.
- FFI window lists are shared with the stage instead of copied per replace.
- Replacing an FFI window no longer re-parses or re-declares items it already took.
- The external image loader timeout now covers the cache write and flush.
- A slow `FailureListener` no longer blocks the producer or other listeners.
- Camera: leaving the screen mid-take now gives the take an `interrupted` outcome.
- iOS camera: the session memory goes back only after the hardware stopped.
- iOS camera: a cancelled `startRecording` cancels its own take.
- iOS camera: a rejected torch or zoom drops only its own field.
- iOS camera: a new `states` subscription of a closed camera ends at once.
- iOS camera: the microphone input opens only after the recording is admitted.
- iOS camera: a cancelled `uprightVideo` no longer waits for a platform callback.
- iOS camera: a clip stays until `clip(take)` or close.
- Camera: a clip keeps the lens of its take.
- Camera: a stop waiting at close or unbind ends as `interrupted`.
- Camera: `stopRecording` during a starting take now ends it instead of being lost.
- Camera: torch and zoom commands reach the platform only after the camera opened.
- The Android camera take ends at its last video frame and cuts the sound there.
- A codec that throws inside an Android camera take callback now fails the take cleanly.
- A stopped microphone ends the sound of an Android camera take instead of hanging it.
- A corrupt WebP with chunk size minus eight no longer loops forever.
- A voice outcome carries the number of its own take, not the next.
- The voice length and `tooShort` count from the first microphone sample, not the hardware start.
- A second voice start is `MicrophoneBusy` and a stop without a take is `Empty`.
- iOS no longer reports voice refusals as native failures in `Media.failures`.
- The microphone is released at once after `microphoneSilent`; the next start opens a new one.
- Android voice recording no longer fails when the encoder has no free input.
- iOS voice recording waits for a busy writer and fails on a dropped buffer.
- iOS voice length comes from the written audio, like on Android.
- Android voice recording releases the encoder when it fails to configure or start.
- Android voice recording continues when the encoder announces the same output format again.
- iOS camera sound no longer runs past the last video frame.
- Android voice records again when the AAC encoder announces its format before the file opens.
- Android camera video uses AAC-LC when no encoder declares the camera AAC profile.
- A lens change on a failed camera starts a new attempt with that lens.
- Android camera no longer reports a closed capture memory after the session ends.
- Response bodies reach the core in pieces of up to 64 KiB.
- An Android camera switched with the flash on becomes ready and lights the torch.
- A place starting while a camera holds the audio session plays at once.
- `isPlaying` shows paused after the library pauses a place.
- A muted or buffering place pauses on a call, recording or interruption.
- A take finished by the duration limit reaches the app without a stop.
- A take lost by a media services reset shows its loss.
- A failed recorder ends the take with its native failure and deletes the file.
- A new call after a permanent focus loss takes its audio session.
- Kotlin camera and volume calls run off the main thread.
- Kotlin frame observers all receive frames.
- A file that cannot be deleted is reported instead of ignored.
- A call or recording changes the audio session only after playback has paused.
- Sound returns after a recording, a call or an interruption without an end.
- The first video note after a cold start records its sound or fails.
- An own Android call is not counted as an external call.
- A refused or delayed audio request recovers on any new demand.
- A change of audio demand during a pending system request is not lost.
- A switch from Bluetooth A2DP to HFP does not count as a lost output.
- The camera releases its microphone and memory holds when its start is cancelled.
- The end of an own call clears its communication mode on Android.
- Only a lost headphone, Bluetooth or other private output turns the global mute on.
- Sound comes back after a recording, an interruption or a media services reset.
- An Android audio focus taken by the system is requested again.
- The iOS camera preview keeps its frames when a recording starts or stops.
- A lens change asked while the camera stops or shoots is applied after.
- A camera and a voice recorder can hold the recording audio together.
- An iOS voice recording stopped right after its limit gives its file and ends once.
- An Android layer released twice reports no receiver error.
- A peeking neighbour page stays paused while a call hold is active.
- A call hold never hands playback to another waiting video.
- Closing a sibling place after a call keeps its key paused until a new declaration.
- A cancelled or cut block download keeps its bytes and resumes from where it stopped.
- A pending playback retry survives a stall or a pause of the same video.
- A source evicted from the cache is prefetched again when it re-enters the window.
- An Android video never shows an old cover after the cover changes.
- A one-shot video place ends once even when a window loaded the clip first.
- A fixed crop frame turned right and then left returns to the frame it had.
- Playback after a voice recording starts in the playback audio session on iOS.
- An Android image is drawn only in the frame it becomes ready.
- An Android video starts no cover request while it is off screen.

### Removed

- `callHold()`, replaced by external call detection and `callAudio(kind)`.
- `callAudio(managedBySystem:)`, `liveChanges` and `live`, replaced by `callAudio(kind)` and `states`.
- `MediaAudioSession.activateRecording()`, `deactivateRecording()` and `holdRecording()`, recorders hold the microphone themselves.
- `SystemSignalNames.outputLost`.

## 3.33.1 - 2026-11-14

### Fixed
- A paused audio keeps its playhead position while the player reloads.
- The playhead ignores a late player report that is up to a second behind.

## 3.33.0 - 2026-11-14

### Added
- Audio exposes a playhead that the view draws at the display frame rate.

## 3.32.0 - 2026-11-13

### Added
- A local video without a cover shows its first frame until the video renders.

### Changed
- Importing a picked file on Android copies it in the kernel when the provider gives a descriptor.

## 3.31.0 - 2026-11-13

### Changed
- Background unloads every player slot, including the playing one, and drops the image memory cache.

### Fixed
- An origin that answers 200 to a range request is served from the whole body.

## 3.30.8 - 2026-11-13

### Fixed
- The camera preview no longer blocks the main thread while the camera starts or stops.

## 3.30.7 - 2026-11-12

### Fixed
- `prepareVideo` names the decoder maximum when the device cannot decode the source.

## 3.30.6 - 2026-11-12

### Fixed
- `MediaVideo` reports progress 1.0 before `onEnd`, also when `onEnd` removes the view.

## 3.30.5 - 2026-11-12

### Fixed
- Playback progress reaches 1.0 when a video ends, also when the video track is shorter than the item.

## 3.30.4 - 2026-11-12

### Fixed
- Android `MediaVideo` keeps its video frame size when the player leaves the view, so the outgoing feed video is not resized and does not flash black at swipe start.

## 3.30.3 - 2026-11-12

### Fixed
- Android `MediaVideo` with `ContentScale.Crop` fills its box like the cover does (same scale, same centre), no letterbox around a landscape video in a portrait box. `Fit` letterboxes both.
- Android `MediaVideo` shows its cover from the first composition until the first rendered frame, no black TextureView while the core has not answered the placeholder yet.

## 3.30.2 - 2026-11-12

### Changed
- Android fills the media3 decoder lists for H.264, H.265 and AAC once per process on a background thread when the library opens, so the first feed video no longer pays that lookup on the playback thread.

### Fixed
- Android `MediaVideo` keeps its last video frame on screen after the player leaves the view, until the view changes source. An outgoing feed video no longer goes black while it slides out.

## 3.30.1 - 2026-11-12

### Changed
- Android `MediaImage` reads one process-wide reduce-motion observer instead of registering a `ContentObserver` per image.

## 3.30.0 - 2026-11-11

### Added
- Swift `.mediaShape(_:)` with `MediaShape` (`.rectangle`, `.circle`, `.rounded(_:)`) rounds the `CALayer` that owns the contents of `MediaImage` and `MediaVideo`.
- Swift `.mediaGrayscale(_:)` draws `MediaImage`, still and animated, in grayscale: each frame is converted once, off the main thread for animations.

### Changed
- Swift visibility runs one pass per display frame for all observed views, and a frame without a change runs no pass.
- Swift animated images set `CALayer.contents` on a display-link tick with frames prepared off the main thread, no `UIImageView.image` write per frame.

### Migration
- iOS app: replace `.grayscale(1)` over `ChatGif` (`VideoNoteGifPreviewComponent`) with `.mediaGrayscale()` on the `MediaImage`.
- iOS app: replace `.clipShape(Circle())` over the video note with `.mediaShape(.circle)` on the `MediaVideo` (and on the `MediaImage` of its preview).
- Android: no equivalent in this release, iOS only. The Kotlin `MediaImage` and `MediaVideo` keep their current drawing, the Android app keeps its own clip and colour filter until a Kotlin option is asked for.
- `FrameImageView` is an internal type and is gone. App code does not use it, tests of the library use `FrameLayerView`.

## 3.29.1 - 2026-11-11

### Fixed
- Cancelling `prepareVideo` no longer crashes while a frame is being encoded.

## 3.29.0 - 2026-11-11

### Added
- `failureStream()` on Swift and `failureFlow()` on Kotlin report every load and store failure.
- Publish `com.noma4i:medialayer-testing` with `TestFetcher` for Android tests.
- Kotlin `MediaImage` plays animated images at a given playback rate.

### Changed
- prepareImage and encodeImage write the encoded photo to the file as it is encoded.
- `MediaImage` content gets the ready state in the frame the image is drawn.
- Swift `MediaImage` no longer cross-fades the placeholder into a cold image.
- The cache budget is the configured budget, a full phone no longer blanks images and video.
- Image loads fall back to a direct fetch when the disk cache refuses to store them.

### Fixed
- A video window without sources no longer takes the stage from the active window.

### Removed
- The `free_space` cache option, `Limits.freeSpaceFraction` and `OpenConfig.availableBytes`.

## 3.28.0 - 2026-11-06

### Added
- `callHold()` stops playback and recording while a call runs and restores nothing on release.

## 3.27.1 - 2026-11-02

### Fixed
- iOS `prepareVideo` returns a clean video untouched when its container tag is escaped as a Latin byte (such as `%A9too`), instead of copying it.
- An image window becomes ready when a source of its page failed before the window started following the page.

## 3.27.0 - 2026-10-31

### Added
- `importMedia(source)` copies picked media into a caller-owned file without re-encoding.

## 3.26.3 - 2026-10-29

### Added
- Android releases provide `medialayer` and `medialayer-ui` Maven modules.
- Releases provide a root SwiftPM package manifest for the published binary.

## 3.26.2 - 2026-10-27

### Fixed
- Window readiness stays true when the active page moves to an already cached page.

## 3.26.1 - 2026-10-27

### Fixed
- Image requests prepare cache keys and decode sizes outside the main thread.

## 3.26.0 - 2026-10-27

### Added
- `MediaSourceValue.raw`, `asset` and `bundled` take an image: `MediaImage` opens an Android drawable or asset on `Dispatchers.IO` and decodes it off the main thread with the usual memory admission and memory cache.

### Removed
- `bundledSourceError` (`bundled_source_error`) and the programming error of a bundled image source.

## 3.25.0 - 2026-10-27

### Added
- `MediaImageEncode.encode` encodes image bytes as JPEG or PNG without an open MediaLayer, for a notification extension or a push service, and refuses a raster above `limitBytes` with `MediaError.Overloaded`.

## 3.24.0 - 2026-10-26

### Changed
- A video cover stays until the first frame renders, and returns show no cover.

### Removed
- `CacheState` and the cache argument of `placeholderFor`.

## 3.23.1 - 2026-10-26

### Fixed
- Swift `MediaVideo` keeps its first-frame flag for the same source when the page leaves the screen and returns, as Compose does. `onFirstFrame` no longer fires again on every return.

### Added
- The trace prints `view state <key tail> <state>` and `view placeholder <key tail> blur|cover|none` for `MediaVideo` on both platforms, so a cover that is shown or removed during a page change can be read next to `view onScreen`.

## 3.23.0 - 2026-10-26

### Added
- `MediaCropSnapshot` carries `crop` and `rotation`, the area `confirm()` would give now, and `snapshot()` leaves the crop open.

### Fixed
- A gesture with a pan and a pinch calls `onPositionChange` twice, the pan report and then the pinch report, as in V2.

## 3.22.0 - 2026-10-26

### Added
- `MediaCrop.snapshot()` gives the final scale, move and change flag of the frame now, and `cancel()` returns the same.

### Changed
- `onPositionChange` receives a `CropGestureReport` with the kind, duration, largest move, scale and move changes and the final transform.

## 3.21.0 - 2026-10-26

### Added
- `MediaCrop` reports gestures through `onPositionChange` and `MediaCropResult` carries the final scale, move and change flag.

## 3.20.0 - 2026-10-26

### Added
- `prepareImage` counts the raster it decodes in `imageStats().snapshot()` (`decodes`, `decodedPixels`, `bitmapBytes`) on iOS and Android.

## 3.19.0 - 2026-10-26

### Added
- `CameraState.refusedMs` gives the length of a recording refused as too short.

### Changed
- `MediaError.Camera` carries `recordedMs`, the length of a recording that is too short.

## 3.18.1 - 2026-10-26

### Changed
- The 3.8.0 notes list the private slot commands, async `create` and removed `replaceImageWindow`.

## 3.18.0 - 2026-10-26

### Fixed
- `prepareVideo` never returns a file with the location, creation time, device or tags of its source: a file that fits but carries them is copied without encoding and without them (`isNew` is true), a clean file stays as it is. The core names such keys with `videoMetadataToStrip`.

## 3.17.0 - 2026-10-26

### Added
- `MediaCropper` lets the user move and scale a photo crop frame with fixed or free proportions on iOS and Android, and `prepareImage` takes the result as `crop` and `rotation`.

## 3.16.2 - 2026-10-26

### Fixed
- A `MediaImage` or `MediaVideo` whose ancestor moves without a layout pass (offset, transform, layer position, bounds origin, `clipsToBounds`, hidden layer) now reports its first visibility on iOS without a touch.

### Added
- `ML_TRACE` and the Android trace print `view onScreen <key tail> <true|false>` and `image load <key tail> start|done|failed`.

## 3.16.1 - 2026-10-26

### Fixed
- `prepareImage` decodes a photo at the size its crop and output ask for, not at the full size of the file: a 50 MP photo cut to 1080 pixels holds under a third of its pixels, and the Ledger is asked for the decoded raster.

## 3.16.0 - 2026-10-26

### Added
- `CaptureProfile.stabilization` steadies the recorded video: `.circle` is cinematic, `.moment` and `.photo` are off.

## 3.15.0 - 2026-10-26

### Added
- `MediaCamera` takes photos and records video with a preview on iOS (`AVCaptureSession`) and Android (CameraX). The app declares a profile (`.photo`, `.moment`, `.circle` or its own) and a `MediaCameraPreview`. The camera runs only while the preview is on screen and the app is in front, and the library releases the camera, the microphone focus and the memory budget by itself.
- The core decides the format of the camera, the limits and verdicts of a recording, the zoom, the flash, the one restart after a reset of the camera service and the state of the camera (`capture_step`).
- A photo is an upright JPEG, a clip carries its length and frame. `MediaError.Camera` names the reason: permission, no camera, busy, too short, memory.
- `observeFrames` gives the frames of the preview to the app for a face search.

## 3.14.0 - 2026-10-26

### Added
- `prepareImage` takes `enlarge`: with `maxSize` a smaller photo is fitted up into the rectangle with its proportions kept (540x960 into 1080x1920 gives 1080x1920). The default stays without enlarging.

## 3.13.0 - 2026-10-26

### Added
- `prepareImage` takes `maxSize` (fits the result into a rectangle, never enlarges), `crop` (a rectangle in fractions of the upright photo), `outputSize` (the exact size) and `mirror` (flips the result horizontally). The core plans every size, the order is turn, crop, mirror, fit. An edit that holds no pixel is refused with `MediaError.Fetch` (`MediaException.Fetch`).
- `MediaLayer.encodeImage` saves an image in memory (Swift `CGImage` or `UIImage`, Kotlin `Bitmap`) as a JPEG or PNG file, and encodes the bytes of an image (such as WebP) as JPEG or PNG bytes. Both take their memory from the shared budget, a JPEG flattens transparency onto white.
- `MediaImageDecode.imageSize` gives the size of an image in memory, with the EXIF turn applied, from its header.
- Core `photo_plan` and `image_encode_plan`.

## 3.12.1 - 2026-10-26

### Added
- Trace lines `stage suspend` and `stage resume` name the playback suspensions that hold the groups.

### Fixed
- Voice recordings use AAC at 44.1 kHz, mono, 128 kbit/s.

## 3.12.0 - 2026-10-26

### Added
- `MediaImageDecode.decode` decodes a local file, a `Uri` (Android) or bytes into an upright `Bitmap` (Swift `PlatformImage`): the EXIF turn is applied, the long side is cut to `maxSide`, the work runs off the main thread and takes its raster from the shared memory budget. A refusal is a `MediaException` (Swift `MediaError`).
- `MediaImageLoad.loadBitmap` loads a picture by URL straight into an upright image of the wanted side, with an optional circle mask. It works without an open layer.
- `MediaVoiceRecorder` records a voice message to an m4a file (AAC, mono) with its length, a wave level 0 to 1 while recording, the audio focus for recording and a configurable longest length. A refused microphone permission, a busy microphone and an empty recording are `MediaException.Voice` (Swift `MediaError.Voice`) with the same text on both platforms.
- Core `image_decode_plan`, `voice_level`, `voice_limit_ms` and `voice_refusal_text`.

## 3.11.1 - 2026-10-26

### Added
- Trace line `stage play dropped: <key> <reason>` when a play right is asked for and no play reaches the slot.

### Fixed
- Tearing down an on-screen probe no longer writes view state during the teardown (iOS exclusive-access crash on leaving a screen). `MediaImage` releases its place claim and `MediaVideo` re-declares its place on a source change without that write.

## 3.11.0 - 2026-10-26

### Removed
- Swift `localFileUrl(path:)`, `remoteUrl(text:)` and Kotlin `localFileUrl`, `remoteUrl`. The core applies one rule (`normalizeItem`) when it takes a declaration in.

### Changed
- `MediaSourceValue` initializers and factories keep the declared text and call nothing native. `MediaSourceValue.url`, `cover` and `blurHash` are the text as declared.
- A text that is no source url (`remote` with another scheme, `file` with a relative path, any other scheme) gives its place `MediaState.Failed` with `the source has no url`.
- Android image fetch and decode run outside the main thread by explicit Coil contexts.

## 3.10.1 - 2026-10-26

### Added
- Trace on Android: `adb shell setprop log.tag.MediaLayerTrace VERBOSE` writes core and player slot events to logcat under the tag `MediaLayerTrace`.

## 3.10.0 - 2026-10-26

### Removed
- Kotlin `MediaOutput` and the `output` parameter of `MediaVideo`.
- `VideoOutputCounters` entries `setVideoSurfaceView`, `clearVideoSurfaceView`, `surfaceCreate` and `liveSurfaces`.

### Changed
- Android video is always drawn through a `TextureView`.

## 3.9.3 - 2026-10-26

### Fixed
- Audio that finished playing starts from the beginning when shown again.

## 3.9.2 - 2026-10-26

### Fixed
- A seek issued before a place closes reaches the player.

## 3.9.1 - 2026-10-26

### Changed
- Nuke and Coil image decodes take memory from the shared budget while decoding.
- A refused memory budget during an image decode gives `MediaState.Failed` and `Media.failure`.
- An image with a side above 16384 is refused before decoding.

## 3.9.0 - 2026-10-26

### Added
- `MediaAudioSession.volumeRaises()` reports each raise of the device volume.

### Changed
- A refused memory budget reaches `Media.failure`.
- `prepareImage` refuses a photo with a side above 16384.
- Animation decodes share the memory budget of the library.

### Fixed
- Cancelling an Android rest frame decode stops it between frames.
- Cancelling an Android video tone read releases the reader at once.

## 3.8.0 - 2026-10-26

### Added
- `MediaLayer.open` takes defaults for `fetcher` and `settings`.
- `.mediaLayer(opening:)` and `MediaLayerProvider(Deferred)` connect the layer without readiness code.
- `MediaPlace`, `MediaWindow` and `PlaybackSuspension` objects own input through a bounded queue.
- `MediaPlaces.seek(key:fraction:)` and `MediaLayer.seek(key, fraction)` seek without a mounted view.
- `MediaAudio(onEnd:)` rewinds ended audio and reports the end once.
- `MediaState.isFailed`, `isSounding` and `isBuffering` answer common state questions.
- `MediaAudioSession.readVolume()` reads the Android volume.
- `MediaLayer.imageSize(source)` reads the image size from the file header.
- `MediaImage(_:preview:)` shows a local preview while the remote image loads.
- Windows report readiness, follow visible rows and support a reversed list.
- `resetUserData()` clears all data and the saved limits in one call.
- `MediaImage` reads `file://` sources through the core within the limit.
- `WithMediaTone` and `rememberMediaTone` observe the tone of a source.
- `View.mediaPlaybackSuspended` and `SuspendMediaPlayback` suspend playback while a view is mounted.
- `MediaWholeHold`, `mediaWholeDeclared` and `DeclareMediaWhole` declare sources to load whole.
- `MediaSourceValue` builds file, remote and bundled sources and cleans their url.
- Android `android.resource://` and `asset:///` sources load as local files.
- `MediaLayerTesting` and `:testing` give `TestFetcher` and `PlayerSnapshot` for app tests.
- `ImageAnimation` plays GIF and WebP with repeats, rest frame and reduced motion.
- `MediaLayer.mediaInfo(source)` reads duration and frame size of a local file.
- `prepareVideo` and `prepareImage` prepare media for sending.
- `MediaImageLoad.load` loads an image without opening a layer.
- `MediaError.Timeout` and `MediaException.Timeout` report a load that timed out.

### Changed
- `MediaImage` takes an `animation` argument.
- `MediaAudio` takes `playing` and `onEnd`, `AudioControl.seek` takes a fraction.
- Slot commands of `AVQueuePlayerSlot` and `ExoPlayerSlot` are private.
- `PlayerSlotFactory.create` is async in Swift and suspend in Kotlin and returns `CreatedPlayer`.
- `Media.setMuted(_:)` throws, and `Media.failure` reports the last open or input failure.
- Overloaded input reports `MediaError.Overloaded`, and closed objects report `MediaError.Closed`.
- `ImageWork.cancel` takes no key.
- Ended audio rewinds to the start and pauses.
- Android open prepares its resources off the calling thread.
- Closing the layer cancels declared loads and releases response bodies once.
- Mute on simulators and emulators comes from the library.

### Fixed
- Abandoned image decodes and queued waiters cancel at once.
- BlurHash decode memory stays within the response limit.
- A stale seek cannot cancel a newer seek.
- Slot commands run one at a time and ignore events of older loads.
- A delayed recovery action cannot apply to a newer load.
- A changed `playing` input reaches a mounted `MediaAudio`.
- The elected play intent applies when a source materializes.
- Open resources release when the open is cancelled or fails.
- Unfinished disk writes open off the polling thread.

### Removed
- The `silent` parameter of `MediaLayer.open` in Swift and Kotlin.
- The `key` field of `ImageWork.Cancel`.
- `attachView` and `detachView` of `MediaPlaces`, replaced by place objects.
- `replaceImageWindow`, replaced by `mediaImageWindow` and `MediaImageWindow`.

## 3.7.0 - 2026-10-23

### Added
- `MediaLayer.suspendPlayback(allowGroups:)` pauses every player until its `PlaybackSuspension` is released.
- `MediaVideo` and `MediaAudio` take a `group` that a suspension can allow to keep playing.
- Losing the audio output, such as unplugged headphones, turns the global mute on.

### Changed
- `MediaPlaces.setPlaying` and `MediaLayer.setPlaying` take `groups` with the groups of the playing views.
- `SystemSignalNames` takes an `outputLost` notification name.
- A changed `group` of a mounted `MediaVideo` or `MediaAudio` reaches the player choice.

## 3.6.2 - 2026-10-23

### Fixed
- Android first launch with another JNA library in the process cannot deadlock.

## 3.6.1 - 2026-10-23

### Fixed
- Audio seek before load keeps the fraction until the duration is known.

## 3.6.0 - 2026-10-23

### Changed
- Kotlin library uses Coil 3 and takes `coil3.ImageLoader` in `MediaLayerProvider` and `MediaLayer.image`.
- Kotlin `MediaImage` draws through `AsyncImage` without a painter per tile in composition.

## 3.5.0 - 2026-10-23

### Changed
- Swift `MediaImagePipeline.decodeSize` takes the `places` of the layer.

### Fixed
- `MediaImage` makes at most one core call per image on the main thread.

## 3.4.1 - 2026-10-23

### Fixed
- `MediaImage` composition takes image counters once per layer instead of once per image.

## 3.4.0 - 2026-10-23

### Changed
- `MediaLayer.seek` takes a fraction from 0 to 1 instead of milliseconds.
- Swift `AudioPlayback.seek(to:)` and Kotlin `AudioControl.seek(fraction)` seek by fraction.

### Fixed
- Audio seek works before the audio loads and applies when the slot is ready.

## 3.3.2 - 2026-10-22

### Fixed
- iOS xcframework build packs the static library in every slice.

## 3.3.1 - 2026-10-22

### Fixed
- Audio progress, seek and ended work when the host view has an empty or off-screen frame.

## 3.3.0 - 2026-10-22

### Changed
- Kotlin library requires Android 13 (API 33) or newer.
- Kotlin `MediaOutput.Window` draws video on a `SurfaceView` on every supported Android version.

### Fixed
- Android player switches video output on its own thread, not the main thread.

## 3.2.0 - 2026-10-22

### Changed
- Swift `MediaLayer.open` is `async throws` and builds the core off the calling thread.
- Kotlin `MediaLayer.open` returns `Deferred<MediaLayer>` and builds the core off the main thread.
- Kotlin `MediaLayerProvider` takes `Deferred<MediaLayer>` and waits for the open to finish.

## 3.1.0 - 2026-10-22

### Added
- `MediaLayer.close()` on iOS releases system signals, slots, images and the core once.

### Changed
- `limits()` and `stats()` throw `MediaError` when the library failed to assemble.
- Saved limits are read once while the library assembles and apply to every part.
- Prefetch, whole downloads and tone work wait in the background until the app returns.
- Slot commands of a replaced source are dropped before they reach the player.
- Audio stops only on the ended state reported by the core.
- Image exports do not change the state of a place.
- Video covers decode at their placement size on iOS and Android.
- Image cancellation statistics are one total instead of a map of URLs.
- The disk cache verifies each 256 KiB segment once before serving it.
- Cached responses are read in batches, with one buffer per batch.
- Held proxy requests wake on playhead events instead of polling the player.

### Fixed
- Resumed downloads reject a response with another `Content-Range` offset or length.
- A slow rejected response stops reading when its last consumer leaves.
- Connection permits return only after the platform closes the response.
- Header registry and playlist maps evict their oldest entries instead of clearing all.
- Declarations made before assembly keep the last request per key.
- A slot sample runs outside the stage lock.
- Native item states without an owning view leave no place behind.

## 3.0.0 - 2026-10-22

### Added
- `LoadedSlots.of(media)` returns the playback slots of one opened media object on iOS.

### Changed
- `MemoryReleaser` implementations provide `shutdown()`, called once when the media object closes.
- `mediaImageLoader` takes `ImageCounters` as a value instead of a stats lambda.
- On iOS, playback slots, view hosts and the image loader belong to one media object.
- On iOS, offscreen images and videos load and attach only inside the viewport.
- Animated GIFs on iOS decode as a stream and keep a bounded window of frames.
- GIF frames on iOS follow the delay of each frame.
- Image memory cache hits do not count as image requests.
- The disk cache index has a new format, existing caches are discarded on open.
- Cache writes flush once per commit, and the index saves only changed records.
- Saved disk limits apply before the first startup eviction.
- `purge(url)` cancels prefetch and tone work of that source only.

### Fixed
- Closing the media object on Android releases players, image memory, callbacks and the UI binding.
- On Android, a player state change wakes only the subscribers of that key.
- Readahead set before the Android player exists applies after the player loads.
- A failed cache file deletion keeps the entry and its disk accounting.
- Eviction keeps a newer version that replaced the selected entry.
- `purge` cancels prefetch before deleting files, so late writes do not recreate entries.

### Removed
- `MediaLayer.release()` on Android, use `close()`.
- `SlotPlayers.keyed` on Android, use `player(key)`.
- `LoadedSlots.shared` on iOS, use `LoadedSlots.of(media)`.

## 2.1.0 - 2026-10-21

### Added
- `media.imageStats().snapshot()` reports image requests, decoded pixels, placement pixels and cache hits.
- `MediaVideo` takes `output = MediaOutput.Window` for an experimental SurfaceView output on Android.
- `MediaVideo` takes `cornerRadius` and `alpha` parameters.
- Android traces show image requests, image decodes and video output attach calls.
- Video output counters report attach, detach and texture creation work.

### Changed
- Image decode size follows the placement size and treats `size` as an upper limit.
- `fetchImage` returns the bytes together with their source, cache or network.
- Playing slot counts include slots that preroll the next video.

## 2.0.0 - 2026-10-21

### Added
- `cache { free_space 25.percent }` limits the disk budget to a share of free space.
- `Limits.freeSpaceFraction` changes that share at runtime.
- `MediaLayer.open` on Android needs no fetcher or call factory.
- `MediaLayer.open` writes Android trace sections for startup measurements.
- `build_ios.sh --device` and `build_kotlin.sh --release` build only the release targets.

### Changed
- `MediaImage` has one rendering path and composes once in lists.
- `subscribeTone` takes a media item instead of a URL.
- Tone is prepared only on request, from a decode of at most 64 pixels.
- `imageMemoryBytes` is optional and defaults to a quarter of the Android memory class.
- `OpenConfig` takes `availableBytes` for the free disk space.
- Android fetching and playback share one HTTP client.
- ExoPlayer tries another decoder when the first one fails.
- Origin requests always ask for identity encoding.
- Playback progress is read once per key and only for active views.
- Playlists are parsed once and reused for playback and prefetch.
- Cache reads reuse the checked file for a response.
- Release builds use one code generation unit and narrower Android keep rules.

### Fixed
- HLS playlists arrive unpacked when the origin compresses them.
- Loaded animations stop outside the viewport.
- A whole download keeps separate entries for each header namespace.
- A stalled whole download times out when no bytes arrive.
- Android release builds include `core-ktx`.

### Removed
- `MediaWeight` and the `weight` parameter of `MediaImage`.
- `DEFAULT_IMAGE_MEMORY_BYTES`.

## 1.0.0 - 2026-10-21

### Added
- Media files (`.mdl`) declare video, image and audio sources and generate typed Swift and Kotlin.
- `MediaVideo`, `MediaImage` and `MediaAudio` declare a place and take a free player from the pool.
- A local caching proxy and one disk cache serve images, video and audio.
- Cache strategies `window`, `whole` and `on_demand` are chosen per source.
- Eviction strategies `lru`, `fifo`, `lfu`, `largest_first` and `expire_after` are chosen per kind.
- Limits change at runtime through `set_limits` and persist in the platform settings store.
- BlurHash, cover and first-frame placeholders are drawn before the media is ready.
- `tone` reads the average, dominant and band colors of a decoded image or video frame.
- `MediaAudioFocus` sets the iOS audio session and Android audio focus policy.
- `MediaLayer.cacheKey(url, headers)` gives native image loaders the identity of the disk cache.
- One-shot image export, `MediaOutput.Window`, `MediaWeight.Tile`, playback position and playback rate.
- Memory pressure levels recycle players and shrink caches.
- Every cache entry carries its length and a SHA-256 prefix checked on first read.

### Changed
- `open(spec)` applies `forward_headers` of the first video before the origin is used.
- `open(spec)` applies the eviction override of the first declaration of each kind.
- `MediaVideo` plays by default on both platforms.
- The generator rejects duplicate options, numbers that do not fit and colliding type names.
- The generator compile check requires `swiftc` and `kotlinc`.

### Fixed
- A `whole` download reports success only when the cache holds the full source.
- A source warmed by a window loads the remaining bytes when it is declared `whole`.
- `clear` and `purge` drop the old playlist plan of an HLS source.
- A declaration without headers does not reuse the cached answer of the previous user.
- A late memory-pressure result does not unload newly assigned sources.
- Cancelling an asynchronous call cancels its inner work and frees the response body.
- The last subscription to an unused place releases the place.
- A failed cache index write is retried.
- Lowering and raising the concurrency limit keeps the reserve for playback.
- Sampling a native player does not wait for its creation.
- Replacing the URL of a video or audio view releases the previous source.
- Progress polling stops in the background and off screen.
- Image caches keep separate entries for one URL with different headers.

### Removed
- `transport_headers`.
