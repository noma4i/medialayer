# MediaLayerProbe

A micro app that checks the library on a real iPhone with the real camera and microphone. The tests use only the public API the app uses
(`MediaCamera`, `MediaCameraPreview`, `MediaVoiceRecorder`); the only seam is `MediaTrace.observer`, which reads the trace lines of the library.

Run: copy `Local.xcconfig.example` to `Local.xcconfig` (untracked) and give your team, unlock the phone, then `bash scripts/check_device_ios.sh <device UDID>`.
Keep the phone unlocked and the app in front: the camera runs only then. `PROBE_ONLY` selects hosted tests only.

Preconditions: the phone is free (1 screenshot), a person or an Argent session watches it, and the run has a window and a dialog responder.
Without them do not start: the first launch raises the camera and microphone prompts of the probe app.

Workflow (the script prints `PHASE <name>` markers, also in `phases.log`):
1. `build-ProbeGrants`, `build-MediaLayerProbe`: `build-for-testing` for both schemes, before the phone is used.
2. `grants`: scheme `ProbeGrants`, only `GrantTests/GrantTests/testGrants`, parallel testing off. The test answers the prompts of this app only.
   Proof = rc 0, the test case line `passed` and `PROBE_GRANTS_CLEAR`. No proof = the hosted tests do not run.
   No output for 30 s = screenshot `stall-grants.png` and only this invocation is aborted.
   Before this phase the script reads the IDs of the probe app (both schemes must match the configured ID) and of the runner (`.granttests.xctrunner`) from the built `Info.plist` files. A build failure or a mismatch never touches the phone.
3. `hosted`: scheme `MediaLayerProbe`, `test-without-building`, same project and signing arguments. It passes only with real passed test cases, and every `PROBE_ONLY` name must pass with its exact class and method (`ProbeTests.testSquareFront`, never a prefix).
   Grants and recovery use the same exact comparison. Both Apple formats are read: `Test Case '-[Module.Class method]' passed` and `Test case 'Class.method()' passed`.
   No output for 30 s (hosted too) = screenshot `stall-hosted.png`, the invocation is aborted, recovery and cleanup follow. A take longer than 20 s prints its measured `recordedMs` every 20 s while it grows, so it never looks stuck.
   The wait of the interactive return check stays at 75 s, but a run stuck for 30 s needs a person or recovery, not the timeout.
4. `recovery`: after any failure, timeout, INT or TERM, `testDismissPending` runs first, without launching the app. It needs `passed` and `PROBE_GRANTS_CLEAR`.
5. `cleanup`: terminate and uninstall the probe app and its own `GrantTests` runner, never before the clear proof.
6. `final-proof`: `final.png` after the uninstall. A person opens it: no probe app, no dialog. Only then the phone is handed back. Never send it automatically.

Recovery: exit code 3 and `URGENT` mean the clear proof is missing. The app stays installed. Look at the phone, press Don't Allow only on the pending dialog of MediaLayerProbe itself, never on another dialog, read `recovery-failed.png`, then uninstall by hand.
Offline check of this path with stub commands: `bash scripts/check_probe_exit.sh`.

Media services reset (INV-AUDIO-121): `PROBE_RESET=1 bash scripts/check_device_ios.sh <device UDID>` runs only `MediaResetTests`.
The app (`-ProbeMediaReset`) plays a quiet looping tone, the test leaves it, taps Settings > Developer > `Reset Media Services` > `Reset All Media Services` once and returns.
A playing sound must continue without a second `play()`, a paused one must stay paused. It needs an English phone with Developer Mode.
In both cases the position must come back to where the player stood before the app left, not to 0.
The reset affects every app on the phone. An alert or a missing row fails the test and nothing else is tapped. After an aborted run, look at Settings by hand.
On a simulator without the row the tests are skipped after the app part.

Checks: `open` (READY in 5 s), `take_front_5s` (circle), `take_back_5s` (moment), `take_front_15s` (pause after stop not above 1.5 s), `trace_rules` (angle, no frameOutput commit while bound, audio track, no rewrite),
`coverage` (the coverage line as printed, `coverage=absent` before it exists; no take refused), `voice_5s`,
Moment API (`CaptureMode.photoVideo`): `testM1_photoVideoFactsPhotoMoviePhoto`, `testM2_zoomMainLensUnits`, `testM3_focusSettles`, `testM4_torchAndPhotoFlash`, `testM5_frontScreenFlash`.
The run is saved under `target/device-ios/<time>/`, with `files/` holding the clips, `probe.log` and the first frame of every clip as PNG:
look at the PNGs by eye, the orientation of a face is not a number.
