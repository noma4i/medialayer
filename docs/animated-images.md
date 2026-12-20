# Animated images

`MediaImage` plays an animated GIF or WebP on its own. The app passes one value, `ImageAnimation`, to say whether it plays, how often and what it shows when it rests.

| Field | Meaning |
| ----- | ------- |
| `playing` (default `true`) | `false` rests the image on its rest frame |
| `repeats` (default forever) | `.forever`, or `.times(n)` loops and then stops on the rest frame |
| `rest` (default first) | The frame shown when the image rests: `.first` or `.last` |
| `ignoresReduceMotion` (default `false`) | `true` keeps the image playing when the system asks to remove animations |

Swift: `MediaImage(source, animation: ImageAnimation(repeats: .times(1), rest: .last))`.
Compose: `MediaImage(source, animation = ImageAnimation(repeats = Repeats.Times(1), rest = RestFrame.Last))`.

## When the image rests

The image rests when `playing` is `false`, or when the system setting "remove animations" is on and `ignoresReduceMotion` is `false`. The library reads the setting and follows its changes: iOS `accessibilityReduceMotion`, Android `ANIMATOR_DURATION_SCALE` equal to zero. The app writes no code for it.

## Off screen

An image that is off screen, in a hidden window or in the background draws no frames, decodes nothing and wakes nothing. It continues when it is visible again.

## Decoding

- iOS decodes frames from the bytes the core delivered (`FrameStream`). A GIF or WebP over the byte budget keeps a window of three frames. Decoding runs off the main thread and ends when the view leaves.
- iOS presents a frame by setting `CALayer.contents` of the animation view on a display-link tick, one write per frame change on the main thread. A frame that is not decoded yet leaves the previous frame on screen. The display link runs only while the image plays, so an image that is off screen, rested or in the background has no link. There is no `UIImageView.image` write per frame.
- Android plays an animated GIF on its own elapsed-time clock at every rate, 1 included. It paints the frames off the main thread and shows each frame at its time. A frame delay under 20 ms plays as 100 ms. A GIF with one frame is a still image.
- On Android API 30 the GIF frames come from the platform `Movie` decoder; rate and repeats work as on API 31 and above.
- Android aligns the first start of a GIF that repeats forever at rate 1 and has equal frame delays. The start time moves to the nearest multiple of the delay, so such GIFs change frames together and use less CPU. The first frame of that start can be shorter or longer by up to half a delay. All later frames keep their delays. A resume, a replay and a new rate never align again. A GIF with `.times(n)`, with different delays or at another rate is not aligned.
- Android plays an animated WebP at rate 1 through the Coil animated decoder and `AnimatedImageDrawable`. At another rate it paints the frames off the main thread and shows each frame at the scaled time, because the platform drawable has no speed control.
- The preview picture of `MediaImage` and a video cover keep the Coil decoder.

## Playback rate

`MediaImage` plays an animated GIF or WebP at a given speed. The app passes `playbackRate`, a number above 0: 2 plays twice as fast and 0.5 half as fast. A value that is not above 0 plays at 1. A still image and a resting image ignore it.

Swift: `MediaImage(source, playbackRate: 0.5)`.
Compose: `MediaImage(source, playbackRate = 0.5)`.

The rate scales the clock only. Frame order, frame delays, `repeats`, the rest frame, the reduce-motion rest and the pause off screen stay as at rate 1. A new rate changes the speed of the playing image from the frame it shows. On Android a change between two rates other than 1 loads nothing again. A change between 1 and another rate decodes the image again from the library cache, because the two have separate request identities.

## Rest frame on Android

A resting image never shows the running animated drawable. `RestFrame.First` asks Coil for a still decode of the source. `RestFrame.Last` decodes the last frame off the main thread: an animated WebP is parsed by its RIFF chunks and composed frame by frame, the last frame of a GIF is read with `Movie`. A source that is not animated falls through to the next decoder. The image that finished its `repeats` rests on its rest frame the same way, so Swift and Compose show the same frame.
