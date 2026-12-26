# Failures

The library reports media load failures, cache store failures and every playback the player gives up on, on one stream. A prefetch that finds no free download slot is not reported while no view or player waits for the same download. The app forwards the stream to its error tracker.

## What is reported

| Field | Meaning |
| ----- | ------- |
| `kind` | `Image`, `Video` or `Audio` |
| `url` | The source URL |
| `stage` | `Load`: the origin failed (timeout, network error, status), or the proxy found no free download slot in time (reason `the proxy found no free download slot in time`, no origin answered); a visible image gets this reason only when the image downloads show no progress for the origin timeout plus the slot wait; a prefetch that finds no free slot is not reported, unless a view or a player began to wait for the same download. `Store`: the cache could not keep the response (budget reached with nothing to evict, disk full, write error). `Play`: the player gave up on a video or audio after its retries. `Recovered`: the core replaced the player or repaired the proxy for a visible item that was not Ready and received no bytes for 6 s; playback goes on, this is not a failure of the source |
| `reason` | Short text of the cause. For `Store` when the cache cannot write a download, it is `cache begin`, `cache append` or `cache commit` (the refused step), then `refused`, `purged` (the entry was removed during the write), `budget` (no space in the cache) or `io`. A system error adds `errno N`. It holds no path, URL or key. For `Play` it is the player's error text followed by `[domain#code, ...]`: the error domain and code, the underlying error and on iOS the last error log entry. On Android, a decoder failure puts the brackets before the error text. They hold the error name and code and the root cause class. They also hold these fields when available: `decoder=` (decoder name), `codec=`, `transient=` and `recoverable=` (codec error), a `valid` or `invalid` mark for the video output of the decoder, `info=` (codec diagnostics) and `cause=` (root cause text) |
| `download` | On a slot timeout, `occupied` counts active downloads and `limit` gives the slot limit for that queue. `oldestActiveMs` measures milliseconds since the oldest active download acquired its slot. It is null when no slot is in use. `holders` lists the downloads that hold the slots, oldest first, each with the last 24 characters of its URL path, its priority (`playback`, `prefetch`, `image`, `imagePrefetch`) and its age in milliseconds, plus `consumers` (requests that wait for it, a direct request counts 1) and `onScreen`. `onScreen` compares the base cache key of the download with the keys of visible places. The base key is the URL after the key rewrites, with the header namespace; a range download uses the same key without the range. The value is `true` until the last visible owner of the key is gone, `false` when no visible place has the key, and null when the failure comes from outside an open MediaLayer. Other failures have a null `download`. |

A store failure never leaves a view blank. The loaded bytes are still delivered: an image is shown from memory, a video plays from the network. The event only tells you the cache did not keep them.

Each failed load is reported once, however many views wait for it. Each automatic try of an image that fails is reported as its own failure. A playback is reported once, when the player gives up: a failure that a retry fixes is not reported.

## Swift

```swift
Task {
  for await failure in media.failureStream() {
    Sentry.capture(message: "\(failure.stage) \(failure.kind): \(failure.reason)")
  }
}
```

## Kotlin

```kotlin
scope.launch {
  media.failureFlow().collect { failure ->
    Sentry.captureMessage("${failure.stage} ${failure.kind}: ${failure.reason}")
  }
}
```

Ending the iteration or cancelling the collection cancels the watch. Events that happen before the watch starts are not replayed.

## Device and file failures

A second stream, `Media.failures`, reports every unexpected error of the platform: the audio session, the audio focus, the call speaker, a device step, the voice recorder, the camera and the removal of a file. Each event is a `NativeFailure`:

| Field | Meaning |
| ----- | ------- |
| `source` | `FailureSource`: `session`, `focus`, `speaker`, `device`, `recorder`, `camera` or `file` |
| `domain` | The system error domain (Swift `NSError.domain`) or the exception class (Kotlin) |
| `code` | The system error code, 0 or -1 when the platform gives none |
| `message` | The system text of the error. For the iOS audio session error -50 (`badParam`), it is `<operation>: <system text>`. The operation is `category`, `activate`, `restore after activation`, `deactivate`, `restore after deactivation` or `speaker override` |

One error gives one event. A refusal that the library turns into a state is not a failure: iOS `cannotInterruptOthers`, `insufficientPriority` and `cannotStartPlaying`, Android focus `FAILED` and `DELAYED`, and closing MediaLayer. An iOS refusal because the media server died (`mediaServicesFailed`) or the session expired (`expiredSession`) is not a failure: a deactivation counts as released, and an activation waits for the reset of the media services or a return to the foreground. A file that MediaLayer could not delete (a refused recording, a capture nobody took) is a `file` event. A flash or zoom command that the camera refused is a `camera` event, and `CameraState` keeps the old flash and zoom. `Media.failure` keeps the last error for a view that shows it.

Android also sends a `device` event with domain `MediaCodec` when another video decoder rescues a video, and when the phone remembers that decoder. The message names the MIME type and both decoders. `Media.failure` does not change.

### Swift

```swift
Task {
  for await failure in Media.failures {
    Sentry.capture(message: "\(failure.source) \(failure.domain) \(failure.code): \(failure.message)")
  }
}
```

### Kotlin

```kotlin
scope.launch {
  Media.failures.collect { failure ->
    Sentry.captureMessage("${failure.source} ${failure.domain} ${failure.code}: ${failure.message}")
  }
}
```

Events that happen while nobody listens are not replayed.
