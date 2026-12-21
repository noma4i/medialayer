# Cache strategies

A strategy says how the library caches and preloads one kind of source. You declare it once in the `.mdl` file. The app writes no download, cancel or cleanup code: the library owns the whole life of the load.

| Strategy | Meaning |
| -------- | ------- |
| `window` (default) | Loads a few leading chunks of the sources around the visible page (`prefetch from:, to:`). Everything else loads when it is shown |
| `whole` | Downloads every part after declaration, independently of visibility. Playback uses the proxy and its cached parts |
| `on_demand` | Never part of the prefetch window. Loads only when a place shows or plays the source. The player pool still prepares the neighbours inside its `pool reach:` |

The names are the same in the `.mdl` file, in Swift (`CacheStrategy.window`, `.whole`, `.onDemand`) and in Kotlin (`CacheStrategy.WINDOW`, `.WHOLE`, `.ON_DEMAND`). Both platforms behave the same and are covered by the same cases.

## Declaring

`strategy` is an option of `video`, `image` and `audio` blocks. The generated source type carries it, so `MediaVideo`, `MediaImage` and `MediaAudio` need no extra argument.

```ruby
video :moment_circle do
  strategy :whole
end

audio :voice_note do
  strategy :whole
end

image :avatar do
  strategy :on_demand
end
```

Swift and Kotlin use the generated types like any other source. The strategy travels with the source, so there is nothing else to call:

### Swift

```swift
MediaVideo(MomentCircle(url: moment.circleUrl), playing: isActive)
```

### Kotlin

```kotlin
MediaVideo(source = MomentCircle(url = moment.circleUrl), playing = isActive)
```

A source is declared when a place shows it (`visible`) or when it is in a list a window object received through `replace` or `replace_pages`. The library looks at every item of the list, not only at the items around the active page, and starts a `whole` load for each `whole` item once. A `whole` or `on_demand` item is never part of the prefetch window, so it takes no window slot and no chunk budget.

## Declare whole sources without a window

An app that wants sources stored in full, with no place and no list on screen, opens one declaration object and gives it the sources. The object belongs to one app screen or one feed. The library does the rest:

- It stores every source it is given in full, whatever strategy the source itself carries: the declaration sets `whole`. It takes only `https` and `http` sources. A `file://` source, an empty URL and another scheme are ignored.
- It loads a source once, however many declarations and windows hold it. The load starts when the library is ready, even when the declaration was made before. It does not depend on what is on screen.
- It uses the same loader as every `whole` load, so blocks are retried and resumed the same way and the same queue limits apply.
- It cancels a load when the last declaration or window that holds the source lets go, when the object is released or dropped, and when the library closes.

The app keeps its own choice of data. A chat declares only the messages stored after it started to watch the conversation, so the history that was already there is never downloaded. The app opens the declaration after the first snapshot of the rows and gives it the sources of the rows that arrive later.

### Swift

```swift
let hold = MediaWholeHold()
hold.add(newItems, in: media)
hold.release()
```

### Kotlin

```kotlin
val hold = MediaWholeHold()
hold.add(media, newItems)
hold.release()
```

`MediaWholeHold.add` gives the sources that arrived. `declare` gives the full list: the hold compares it with the previous one, adds the sources that are new and removes the ones that left. In a view tree, `mediaWholeDeclared` (Swift) and `DeclareMediaWhole` (Kotlin) open the declaration when the view appears and release it when the view goes away.

## How `whole` loads

| Source | Load |
| ------ | ---- |
| Video and audio file | Every 1 MiB block in order. The first block gives the total length |
| Image | One request for the whole file |
| HLS | The playlist of the first variant (one variant by default; with [quality switching](getting-started.md#quality-switching) the other variants load only when the player asks), then every segment and init segment of it |
| `file://` | Nothing. A local file is never fetched |

- **Dedup.** Loads use the disk key: URL plus the configured header namespace. Different namespaces load independently in whole and window requests. A repeated declaration of the same key shares pending work or skips completed work. Playback shares stored and pending blocks with the same key.
- **Queues.** Blocks use the prefetch lane `slots` (video, audio, HLS) or `image_slots` (images), so the reserved playback permit and the playing source never wait for them. Whole videos and audios load one at a time in the order they were declared, whole images `min(2, max_concurrent - 1)` at a time: prefetch never takes the permit reserved for shown images, so the default `max_concurrent` 2 runs one whole image at a time and 3 or more run two. A foreground playback does not cancel a `whole` load: the player reads the blocks that are stored and shares the ones that are running.
- **Waiting for a slot.** An image on screen waits while the image lane is alive: each new or finished download and each received byte renews the wait. It fails only after the origin timeout plus 10 seconds without any of them (40 seconds with the default `timeout` of 30 seconds). An image prefetch, a video, an audio and a playlist wait 10 seconds. A prefetched image that comes on screen while it waits starts the longer wait at that moment. See [failures](failures.md).
- **Cancel.** Moving the window, scrolling and hiding the place do not cancel it. `purge(url)` and `clear` make the library forget what it loaded, so the next declaration loads the source again. The library stops all loads when the app goes to the background and starts the unfinished ones again in the foreground. Releasing a declaration cancels the loads that no other declaration or window holds. Closing the library cancels all loads.
- **Restart and resume.** Every finished block is on disk. A block cut by a restart is dropped. The next declaration skips the stored blocks and loads only the missing ones, so a half-loaded file resumes where it stopped.
- **Errors.** While a view shows an ordinary `whole` image, its prefetch and its display share one request per attempt, also when the request fails at once. Only the schedule of [Retry a failed source](declaring-media.md#retry-a-failed-source) starts the next attempt. A standalone `whole` preload, with no view showing the source, tries a block with a transient failure 3 times, with waits of 0.5 and 1 second between the tries. Then the load stops and keeps every completed block. It starts again at the next declaration, at a manual retry or when the app returns to the foreground. A permanent rejection, such as HTTP 404, is tried once: the return to the foreground does not start it again, only a manual retry or a new declaration does. There are no background retries.
- **Timeout.** Writing bytes or completing a block resets the wait limit. A stalled load reports `TimedOut` after its retries and retains completed blocks. Total download duration is not limited.
- **Disk.** Eviction removes ordinary entries before stored `whole` parts. Each group uses the configured [eviction strategy](limits-and-eviction.md). Completion checks every part. Missing parts fail the load. Protection belongs to stored entries and ends when those entries are removed.
- **Admission.** Pending whole declarations are limited by `dedupeMaxEntries`. Excess declarations receive a failed completion and can be declared again later. A source a place shows is never refused by this limit.
- **Promotion.** Declaring a window source as whole downloads its remaining parts, including when its window load is still running.
- **Reset.** Clear and purge cancel pending work and discard the remembered plan, byte accounting and completion state.
- **Memory.** A `whole` load writes to disk in chunks and holds the same bounded proxy buffers as any download. The memory ceiling and the pool are unchanged.

## Resume a cancelled playback download

A player can drop its request while the library downloads a whole video or audio file for it. The library can keep the start it has written. A later request for the whole file, or from a position inside that start to the end, then asks the origin only for the rest.

The scope is narrow:

- The origin reported the length of the file, and the kept start is at most one block (1 MiB). A longer partial download is dropped.
- Only a playback download that was cancelled is kept this way. Images and playlists are never kept, and neither is a whole download that failed with an error.
- The kept start lives in the running process only. It does not survive a restart.
- At most 8 unfinished downloads are kept, blocks and file starts together. The oldest is dropped first.
- `clear`, `purge(url)` and stopping the proxy discard it.
- An ordinary partial download is not a complete cache hit: the file does not count as cached.

The library asks for the rest with a `Range` request, plus `If-Range` when the origin sent a strong `ETag`. A server is not obliged to support ranges. An answer with the whole file starts the download again from zero. An answer for another remainder or another version discards the kept start.

## Disk budgets

`budget` is the shared disk ceiling for images, video and audio. Three optional caps add a limit for one kind each: `imageBudget`, `videoBudget`, `audioBudget` (bytes). A cap that is not set means no limit for that kind.

| Variant | Settings | Behaviour |
| --- | --- | --- |
| Shared only | `budget` | All kinds share one ceiling. The eviction strategy picks the entries to remove from the whole cache. |
| Per kind | `budget` plus all three caps | Each kind stays under its own cap. The total stays under `budget`. |
| Mixed | `budget` plus one or two caps | The capped kinds stay under their caps. The other kinds share the rest of `budget`. |

- **Cap reached.** A kind at or over its cap evicts only entries of that kind, with the cache strategy of that kind, down to `shrinkTo` times the cap. Other kinds keep their entries.
- **Total reached.** Over `budget`, the global eviction order runs as before.
- **Writes.** A write needs room under its kind cap and under `budget`. With no room under the cap, the library evicts inside that kind first. If there is still no room, the write fails with `NotEnoughSpace`.
- **Live change.** `setLimits` applies new caps at once. A lowered cap evicts to `shrinkTo` times the new cap.
- **Refused values.** A cap above `budget` or a cap of 0 is an invalid limit and `setLimits` throws.
- **Protected entries.** Entries in use by a player or a writer are never evicted, with or without caps.

Declare the caps in `Limits`. The three fields are optional and stay unset by default. In the media file, write them as keys of `budget`: `budget 2.gib, image: 200.mib, video: 1.gib`. Saved limits can clear a cap that the media file sets.

## Platforms

Swift and Kotlin differ in no case: the names, the behaviour and the list of tested cases are the same.
