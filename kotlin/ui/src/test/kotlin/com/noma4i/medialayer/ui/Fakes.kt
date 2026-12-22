package com.noma4i.medialayer.ui
import com.noma4i.medialayer.ImageFetchResult
import com.noma4i.medialayer.ImageOrigin

import com.noma4i.medialayer.Kind
import com.noma4i.medialayer.MediaItem
import com.noma4i.medialayer.MediaLayer
import com.noma4i.medialayer.MediaState
import com.noma4i.medialayer.NoHandle
import com.noma4i.medialayer.PlayerEvents
import com.noma4i.medialayer.Placeholder
import com.noma4i.medialayer.Pressure
import com.noma4i.medialayer.StateListener
import com.noma4i.medialayer.Subscription
import com.noma4i.medialayer.TonePreparation
import com.noma4i.medialayer.PlaybackRoute
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.CopyOnWriteArrayList

internal class RecordingEvents : PlayerEvents(NoHandle) {
  val calls = SignallingList<String>()
  val generations = SignallingList<String>()
  val failureDetails = CopyOnWriteArrayList<String>()
  @Volatile var onReady: (UInt) -> Unit = {}

  override fun ready(slot: UInt, generation: ULong) { generations.add("ready:$slot:$generation"); calls.add("ready:$slot"); onReady(slot) }
  override fun visualReady(slot: UInt, generation: ULong) { generations.add("visualReady:$slot:$generation"); calls.add("visualReady:$slot") }
  override fun stalled(slot: UInt, generation: ULong, positionMs: ULong) { calls.add("stalled:$slot:$positionMs") }
  override fun failed(slot: UInt, generation: ULong, status: Int, detail: String) { generations.add("failed:$slot:$generation"); calls.add("failed:$slot:$status"); failureDetails.add(detail) }
  override fun ended(slot: UInt, generation: ULong) { generations.add("ended:$slot:$generation"); calls.add("ended:$slot") }
  override fun foreground() { calls.add("foreground") }
  override fun background() { calls.add("background") }
  override fun networkAvailable() { calls.add("network") }
  override fun memoryWarning(level: Pressure) { calls.add("memory:$level") }
}

private fun noteMainThreadFfi(into: MutableList<String>, call: String) {
  val onMain = runCatching { android.os.Looper.myLooper() == android.os.Looper.getMainLooper() }.getOrDefault(false)
  if (onMain) into.add(call)
}

internal class RecordingCounters(private val mainThreadFfi: MutableList<String>, private val observers: MutableList<String>) : com.noma4i.medialayer.ImageCounters() {
  val adds = AtomicInteger()
  val observed = java.util.concurrent.atomic.AtomicLong()

  override fun record(work: com.noma4i.medialayer.ImageWork) {
    noteMainThreadFfi(mainThreadFfi, "record")
    super.record(work)
  }

  override fun add(totals: com.noma4i.medialayer.ImageTotals) {
    noteMainThreadFfi(mainThreadFfi, "record")
    adds.incrementAndGet()
    observed.addAndGet(totals.observed)
    if (totals.observed != 0L) observers.add(if (totals.observed > 0) "Observe" else "Unobserve")
    super.add(totals)
    TestSignal.fire()
  }
}

internal fun drainFfi() {
  TestSignal.await("input drains finish", 5_000) { activeDrains.get() == 0 }
}

internal class NullPlace : com.noma4i.medialayer.MediaPlace(NoHandle) {
  override fun subscribePlayback(listener: com.noma4i.medialayer.PlaybackListener): Subscription = Subscription(NoHandle)
  override fun update(input: com.noma4i.medialayer.PlaceInput) = Unit
  override fun seek(fraction: Double) = Unit
  override fun itemState(state: MediaState) = Unit
  override fun release() = Unit
  override fun close() = Unit
}

internal class NullWindow : com.noma4i.medialayer.MediaWindow(NoHandle) {
  override fun replace(active: UInt, sources: List<MediaItem?>) = Unit
  override fun replacePages(active: UInt, pages: List<List<MediaItem>>) = Unit
  override fun replaceRows(rows: List<List<MediaItem>>) = Unit
  override fun showRows(first: UInt, last: UInt) = Unit
  override fun subscribeReady(listener: com.noma4i.medialayer.WindowReadyListener) = Unit
  override fun moveTo(active: UInt) = Unit
  override fun setActive(isActive: Boolean) = Unit
  override fun release() = Unit
  override fun close() = Unit
}

private class RecordingPlace(private val layer: RecordingLayer, private val item: MediaItem) : com.noma4i.medialayer.MediaPlace(NoHandle) {
  @Volatile private var playback: com.noma4i.medialayer.PlaybackListener? = null
  @Volatile private var attempt = 0uL
  val url: String get() = item.url
  fun retried(turn: ULong) {
    attempt = turn
    playback?.changed(com.noma4i.medialayer.PlaybackState(last.playing, last.playing, null, null, attempt))
  }
  override fun subscribePlayback(listener: com.noma4i.medialayer.PlaybackListener): Subscription {
    playback = listener
    listener.changed(com.noma4i.medialayer.PlaybackState(last.playing, last.playing, null, null, attempt))
    return Subscription(NoHandle)
  }
  private var last = com.noma4i.medialayer.PlaceInput(false, false, 0uL, null, false, null, null, false, null)
  private var released = false

  override fun update(input: com.noma4i.medialayer.PlaceInput) {
    val before = last
    last = input
    layer.declared.add(input)
    val url = item.url
    if (input.visible != before.visible) { layer.items.add(item); layer.calls.add("visible:$url:${input.visible}") }
    if (input.playing != before.playing || (input.playing && input.group != before.group)) {
      layer.calls.add("playing:$url:${input.playing}" + (input.group?.let { ":$it" } ?: ""))
    }
    if (input.playing != before.playing || input.playGeneration != before.playGeneration) {
      playback?.changed(com.noma4i.medialayer.PlaybackState(input.playing, input.playing, null, null, attempt))
    }
    if (input.peeking != before.peeking) layer.calls.add("peeking:$url:${input.peeking}")
    input.muted?.takeIf { it != before.muted }?.let { layer.calls.add("muted:$url:$it") }
    input.rate?.takeIf { it != before.rate }?.let { layer.calls.add("rate:$url:$it") }
    if (input.viewToken != before.viewToken) {
      val events = layer.playerEvents() as? RecordingEvents
      events?.calls?.add(input.viewToken?.let { "attach:$url:$it" } ?: "detach:$url")
    }
  }

  override fun seek(fraction: Double) { layer.calls.add("seek:${item.url}:$fraction") }

  override fun itemState(state: MediaState) {
    layer.noteMain("itemState")
    layer.calls.add("itemState:${item.url}:${state::class.simpleName}")
    if (state is MediaState.Ended) playback?.changed(com.noma4i.medialayer.PlaybackState(false, false, null, null, attempt))
  }

  override fun release() {
    if (released) return
    released = true
    layer.calls.add("release:${item.url}")
    if (last.visible) layer.calls.add("visible:${item.url}:false")
  }

  override fun close() = Unit
}

internal class RecordingAudioInputs : com.noma4i.medialayer.AudioInputs(NoHandle) {
  override fun send(input: com.noma4i.medialayer.AudioInput): List<com.noma4i.medialayer.AudioAction> = emptyList()
}

internal class RecordingLayer(private val events: PlayerEvents = RecordingEvents()) : MediaLayer(NoHandle) {
  override fun audioInputs(): com.noma4i.medialayer.AudioInputs = RecordingAudioInputs()
  val cacheKeyReads = java.util.concurrent.atomic.AtomicInteger()
  val mainThreadFfi = CopyOnWriteArrayList<String>()
  private fun noteFfi(call: String) { noteMainThreadFfi(mainThreadFfi, call) }
  override fun cacheKey(url: String, headers: Map<String, String>): String { cacheKeyReads.incrementAndGet(); noteFfi("cacheKey"); return url }
  val calls = SignallingList<String>()
  val declared = CopyOnWriteArrayList<com.noma4i.medialayer.PlaceInput>()
  val listeners = SignallingList<Pair<String, StateListener>>()
  var closed = false
  var image: ByteArray = ByteArray(0)
  val counterWork = CopyOnWriteArrayList<String>()
  private val counters by lazy { RecordingCounters(mainThreadFfi, counterWork) }
  override fun imageStats(): com.noma4i.medialayer.ImageCounters { noteFfi("imageStats"); return counters }
  val counterObserved: Long get() = counters.observed.get()
  var preparedTones: TonePreparation? = null
  val toneChecks = AtomicInteger()
  var needsTone = false
  val placeholders = SignallingList<Pair<String, Boolean>>()

  override fun playerEvents(): PlayerEvents = events
  val items = CopyOnWriteArrayList<MediaItem>()

  @Volatile var placeFactory: ((MediaItem) -> com.noma4i.medialayer.MediaPlace)? = null
  @Volatile var placeError: com.noma4i.medialayer.MediaException? = null
  override fun openPlace(item: MediaItem): com.noma4i.medialayer.MediaPlace { noteFfi("openPlace"); placeError?.let { throw it }; return placeFactory?.invoke(item) ?: RecordingPlace(this, item).also { recordingPlaces.add(it) } }
  override fun openVideoWindow(): com.noma4i.medialayer.MediaWindow = NullWindow()
  override fun openImageWindow(name: String, rowsPerPage: UInt, reversed: Boolean): com.noma4i.medialayer.MediaWindow = NullWindow()
  internal fun noteMain(call: String) = noteFfi(call)
  override fun setMutedAll(muted: Boolean) { calls.add("mutedAll:$muted") }

  override fun subscribeState(key: String, listener: StateListener): Subscription {
    listeners.add(key to listener)
    return Subscription(NoHandle)
  }

  class ToneWatch(val item: MediaItem, val band: Float, val listener: com.noma4i.medialayer.ToneListener) {
    val closed = java.util.concurrent.atomic.AtomicBoolean(false)
  }
  val toneWatches = SignallingList<ToneWatch>()

  override fun subscribeTone(source: MediaItem, band: Float, listener: com.noma4i.medialayer.ToneListener): Subscription {
    noteFfi("subscribeTone")
    val watch = ToneWatch(source, band, listener)
    toneWatches.add(watch)
    return object : Subscription(NoHandle) { override fun close() { watch.closed.set(true) } }
  }

  fun emit(key: String, state: MediaState) = listeners.filter { it.first == key }.forEach { it.second.changed(state) }
  private val recordingPlaces = java.util.concurrent.CopyOnWriteArrayList<RecordingPlace>()
  private val retries = AtomicInteger()
  override suspend fun retry(item: MediaItem) {
    calls.add("retry:${item.url}")
    val turn = retries.incrementAndGet().toULong()
    listeners.filter { it.first == item.url }.forEach { it.second.changed(MediaState.Loading) }
    coreAttempt(item.url, turn)
  }

  /** The core's own retry command: the playback listener of each place of [url] hears [turn]. */
  fun coreAttempt(url: String, turn: ULong) = recordingPlaces.filter { it.url == url }.forEach { it.retried(turn) }

  override suspend fun fetchImage(url: String, headers: Map<String, String>): ImageFetchResult { noteFfi("fetchImage"); calls.add("fetchImage:$url"); return ImageFetchResult(image, ImageOrigin.NETWORK) }
  override suspend fun reserveDecode(bytes: ULong): com.noma4i.medialayer.DecodeHold = object : com.noma4i.medialayer.DecodeHold(NoHandle) {
    override fun release() {}
  }
  @Volatile var placeholderGate: kotlinx.coroutines.CompletableDeferred<Unit>? = null
  override suspend fun placeholder(source: MediaItem, ready: Boolean): Placeholder {
    noteFfi("placeholder")
    placeholders.add(source.url to ready)
    placeholderGate?.await()
    return when {
      ready -> Placeholder.None
      source.kind == Kind.IMAGE -> source.blurHash?.let { Placeholder.BlurHash(it) } ?: Placeholder.None
      else -> source.cover?.let { Placeholder.Cover(it) } ?: Placeholder.FirstFrame
    }
  }

  override fun setTonePreparation(preparation: TonePreparation) { preparedTones = preparation }
  override suspend fun tonePixelsNeeded(source: MediaItem): Boolean { toneChecks.incrementAndGet(); return needsTone }
  override suspend fun readRoute(item: MediaItem): PlaybackRoute = PlaybackRoute(item.url, item.headers, null, false, false)

  override fun close() { closed = true }
}


/** Objects that a release must leave unreachable. Build it while they are alive, drop them, then call [assertCollected]. */
internal class CollectionWatch(vararg referents: Any) {
  private val collected = java.lang.ref.ReferenceQueue<Any>()
  private val held: Map<java.lang.ref.Reference<*>, String> =
    referents.associate { java.lang.ref.WeakReference(it, collected) to it.javaClass.simpleName }

  /** One collection, then the queue events of the whole group under one deadline. */
  fun assertCollected(timeoutMs: Long = 5_000) {
    val waiting = HashMap(held)
    System.gc()
    val deadline = System.nanoTime() + timeoutMs * 1_000_000
    while (waiting.isNotEmpty()) {
      val gone = collected.remove(((deadline - System.nanoTime()) / 1_000_000).coerceAtLeast(1)) ?: break
      waiting.remove(gone)
    }
    org.junit.Assert.assertEquals(emptyList<String>(), waiting.values.toList())
  }
}

internal fun kotlinx.coroutines.Deferred<MediaLayer>.blocking(): MediaLayer = kotlinx.coroutines.runBlocking { await() }.also { org.robolectric.Shadows.shadowOf(android.os.Looper.getMainLooper()).idle() }

/** The clock of the microphone attempts in a test: nothing fires until the test fires it. */
internal class ManualTimer : RetryTimer {
  private class Pending(val delayMs: Long, val run: () -> Unit) { @Volatile var done = false }
  private val pending = java.util.concurrent.CopyOnWriteArrayList<Pending>()

  override fun schedule(delayMs: Long, run: () -> Unit): AutoCloseable {
    val entry = Pending(delayMs, run)
    pending.add(entry)
    TestSignal.fire()
    return AutoCloseable { entry.done = true }
  }

  fun armed(delayMs: Long): Boolean = pending.any { !it.done && it.delayMs == delayMs }

  fun fire(delayMs: Long) {
    val entry = pending.first { !it.done && it.delayMs == delayMs }
    entry.done = true
    entry.run()
  }
}

internal fun codecInfo(name: String, mime: String = "video/avc"): androidx.media3.exoplayer.mediacodec.MediaCodecInfo =
  androidx.media3.exoplayer.mediacodec.MediaCodecInfo.newInstance(name, mime, mime, null, false, false, false, false, false)

/** [actionCode] 1 is a transient error, 0 a fatal one. */
internal fun codecException(errorCode: Int, actionCode: Int): android.media.MediaCodec.CodecException =
  android.media.MediaCodec.CodecException::class.java
    .getDeclaredConstructor(Int::class.javaPrimitiveType, Int::class.javaPrimitiveType, String::class.java)
    .apply { isAccessible = true }
    .newInstance(errorCode, actionCode, "codec failed")
