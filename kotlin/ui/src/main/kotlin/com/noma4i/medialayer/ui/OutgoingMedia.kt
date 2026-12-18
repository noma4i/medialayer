package com.noma4i.medialayer.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import com.noma4i.medialayer.Kind
import com.noma4i.medialayer.OutgoingEvent
import com.noma4i.medialayer.OutgoingFailure
import com.noma4i.medialayer.OutgoingKind
import com.noma4i.medialayer.OutgoingPhase
import com.noma4i.medialayer.OutgoingState
import com.noma4i.medialayer.OutgoingUpload
import com.noma4i.medialayer.RemoteResult
import com.noma4i.medialayer.outgoingDeclare
import com.noma4i.medialayer.outgoingNext
import com.noma4i.medialayer.outgoingView
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.withPermit

val OutgoingPhase.isBusy: Boolean get() = this is OutgoingPhase.Sending || this is OutgoingPhase.AwaitingRemote || this is OutgoingPhase.FetchingRemote

/** The phase as text for the semantics (`stateDescription`): sending, awaitingRemote, fetchingRemote, ready, failed.upload, failed.remote. */
val OutgoingPhase.name: String get() = when (this) {
  is OutgoingPhase.Sending -> "sending"
  is OutgoingPhase.AwaitingRemote -> "awaitingRemote"
  is OutgoingPhase.FetchingRemote -> "fetchingRemote"
  is OutgoingPhase.Ready -> "ready"
  is OutgoingPhase.Failed -> if (reason is OutgoingFailure.Upload) "failed.upload" else "failed.remote"
}

/** 0..1 for the loader: the upload progress while sending, the fetch progress while fetching, 0 otherwise. */
val OutgoingPhase.progress: Float get() = when (this) {
  is OutgoingPhase.Sending -> progress.toFloat()
  is OutgoingPhase.FetchingRemote -> progress.toFloat()
  else -> 0f
}

/**
 * The state of one outgoing item, shared by every [OutgoingMedia] of its key. The phase is decided by the core state machine, the library
 * fetches the remote copy and swaps it in when it is complete and decoded.
 */
internal class OutgoingEntry(
  val key: String,
  val kind: Kind,
  local: File?,
  blurHash: String?,
  private val runtime: OutgoingRuntime
) {
  private val store = runtime.store()
  private val blurState = MutableStateFlow(blurHash)
  /** The first non-null blur hash declared for the key; a later one changes nothing. */
  val blurHashes: StateFlow<String?> = blurState.asStateFlow()
  val blurHash: String? get() = blurState.value
  /** The registry keeps this entry strongly: not ready yet, or a new remote is being fetched. Written under [lock]. */
  @Volatile internal var retained = true
    private set
  /**
   * The original kept by the library under the key until `ready` (also one kept before a relaunch), or the declared file when no store
   * is open. `null` from `ready` on.
   */
  @Volatile var local: File?
    private set
  /** The store folder of a held original, `null` without custody and from `ready` on: a repeated declaration only moves its time. */
  @Volatile private var custodied: File?

  /** A real original and the store folder holding it, `null` folder when it is the declared file itself. */
  private class Original(val file: File, val folder: File?)

  /** The kept copy of [declared] or the one already held for the key; else [declared] when it is a regular file; else `null`. Never a missing source. */
  private fun original(declared: File?): Original? {
    val kept = runCatching { if (declared != null) store?.adopt(key, declared) else store?.recover(key) }.getOrNull()
    if (kept != null) return Original(kept, kept.parentFile)
    return declared?.takeIf { it.isFile }?.let { Original(it, null) }
  }

  init {
    val original = original(local)
    custodied = original?.folder
    this.local = original?.file
  }

  private val lock = Any()
  private val coverState = MutableStateFlow<ImageBitmap?>(null)
  /** The small cover of [local], decoded once when the local is adopted, off Main; `null` from `ready` on. */
  val cover: StateFlow<ImageBitmap?> = coverState.asStateFlow()
  private var coverJob: Job? = null
  /** `ready` was reached: the original is given back and never taken again. Guarded by [lock]. */
  private var released = false
  private var state: OutgoingState = outgoingDeclare(key, kind.toOutgoing(), this.local != null, blurHash)
  private val phaseState = MutableStateFlow(state.phase)
  private var fetch: Job? = null
  private var fetchedUrl: String? = null
  /** The number of the newest fetch attempt; a result of an older one is dropped. Guarded by [lock]. */
  private var generation = 0L
  /** The attempt that has not reported its final result yet, 0 when none. Guarded by [lock]. */
  private var inFlight = 0L
  private var reask: Job? = null
  private var forwarding: Job? = null
  private var onScreen = 0

  init { this.local?.let { startCover(it) } }

  /** The phase, observable outside any view. */
  val phase: OutgoingPhase get() = phaseState.value
  val phases: StateFlow<OutgoingPhase> = phaseState.asStateFlow()

  val canOpen: Boolean get() = outgoingView(synchronized(lock) { state }).canOpen

  val hasLocal: Boolean get() = state.inputs.hasLocal

  /** The remote url from the server; `null` never takes a known url back. */
  var remote: String?
    get() = synchronized(lock) { state.inputs.remote }
    set(value) = fold(OutgoingEvent.Remote(value))

  /** One call: the upload state stream of DBlayer. Duplicates and out-of-order values are folded by the core. Calling again replaces the earlier stream. */
  fun forward(upload: Flow<OutgoingUpload>): Job {
    val job = runtime.scope.launch { upload.collect { fold(OutgoingEvent.Upload(it)) } }
    synchronized(lock) { forwarding?.cancel(); forwarding = job }
    return job
  }

  fun forward(upload: OutgoingUpload) = fold(OutgoingEvent.Upload(upload))

  /** Fetches the remote again; only from `failed(.remote)`. A failed upload is re-sent by the app and re-forwarded. */
  fun retry() = fold(OutgoingEvent.Retry)

  /** A declaration of the same key: re-adopts a kept local; a local for an entry that has none is taken now (custody as at creation) and folded into the core. */
  internal fun touch(declared: File?, declaredBlurHash: String?) {
    if (declaredBlurHash != null) blurState.compareAndSet(null, declaredBlurHash)
    // No lock and no file work here.
    custodied?.let { store?.renew(it); return }
    synchronized(lock) {
      if (released) return
      val kept = local
      if (kept != null) { custodied = runCatching { store?.adopt(key, kept) }.getOrNull()?.parentFile; return }
      if (declared == null) return
      val taken = original(declared) ?: return
      custodied = taken.folder
      local = taken.file
      startCover(taken.file)
      fold(OutgoingEvent.Local(true))
    }
  }

  private fun startCover(file: File) {
    coverJob?.cancel()
    coverJob = runtime.scope.launch {
      val admit = ProcessMediaEnvironment.current?.media?.viewDecodeAdmit()
      val decoded = runCatching { decodeImage(ImageInput { file.inputStream() }, COVER_SIDE, admit).asImageBitmap() }.getOrNull()
      synchronized(lock) { if (!released) coverState.value = decoded }
    }
  }

  /** Waits until the cover of the local is decoded (at once without a local). */
  internal suspend fun awaitCover() { coverJob?.join() }

  /** A composed view of this item is on screen: only then the "not ready yet" answer is asked again. */
  internal fun onScreen(visible: Boolean) {
    synchronized(lock) {
      onScreen = (onScreen + if (visible) 1 else -1).coerceAtLeast(0)
      if (onScreen == 0) { reask?.cancel(); reask = null } else scheduleReask()
    }
  }

  /** An entry that lost the registration race: its cover decode stops, the original stays with the winner. */
  internal fun dispose() { coverJob?.cancel() }

  /** The registry is told after the lock: it never takes this entry's lock, so the order is one way. */
  private fun fold(event: OutgoingEvent) {
    val moved = synchronized(lock) {
      state = outgoingNext(state, event)
      // Release first: a collector of the phase sees `ready` with local and cover already cleared.
      if (state.phase == OutgoingPhase.Ready) release()
      phaseState.value = state.phase
      val url = state.inputs.remote
      if (kind == Kind.IMAGE && url != null && state.inputs.remoteResult == null && (fetchedUrl != url || inFlight == 0L)) startFetch(url)
      scheduleReask()
      val holds = state.phase != OutgoingPhase.Ready || (url != null && state.inputs.remoteResult == null)
      (holds != retained).also { retained = holds }
    }
    if (moved) runtime.track(this)
  }

  private fun release() {
    reask?.cancel()
    reask = null
    if (released) return
    released = true
    custodied = null
    coverJob?.cancel()
    coverState.value = null
    local = null
    runCatching { store?.release(key) }
  }

  /** Starts the attempt that owns the answer for [url]; called under [lock]. Videos have no remote fetch (a cover only), as on Swift. */
  private fun startFetch(url: String) {
    fetch?.cancel()
    reask?.cancel()
    reask = null
    fetchedUrl = url
    val attempt = ++generation
    inFlight = attempt
    fetch = runtime.scope.launch {
      val result = try {
        runtime.slots.withPermit { runtime.remote.fetch(url) { progress -> report(attempt, url, RemoteResult.Fetching(progress)) } }
      } catch (error: CancellationException) {
        throw error
      } catch (error: Exception) {
        RemoteResult.Failed(null, error.message ?: error.toString())
      }
      report(attempt, url, result)
    }
  }

  /** The check and the fold are one step under the lock: a cancelled attempt that still returns changes nothing. */
  private fun report(attempt: Long, url: String, result: RemoteResult) {
    synchronized(lock) {
      if (generation != attempt || state.inputs.remote != url) return
      if (result !is RemoteResult.Fetching) inFlight = 0L
      fold(OutgoingEvent.RemoteResult(result))
    }
  }

  private fun scheduleReask() {
    if (kind != Kind.IMAGE || onScreen == 0 || reask?.isActive == true) return
    val after = outgoingView(state).reaskAfterMs ?: return
    val url = state.inputs.remote ?: return
    val attempt = generation
    reask = runtime.scope.launch {
      runtime.clock.sleep(after.toLong())
      synchronized(lock) { if (generation == attempt && state.inputs.remote == url && onScreen > 0 && inFlight == 0L) startFetch(url) }
    }
  }
}

/**
 * A sent media item. The app declares it and feeds it inputs ([forward], [remote]); the phase is decided by the core state machine,
 * the library fetches the remote copy and swaps it in when it is complete and decoded. Handles of one key share one state, which is
 * readable outside any composition. The app holds no state of its own for it.
 */
class OutgoingMedia internal constructor(private val entry: OutgoingEntry) {
  constructor(key: String, kind: Kind = Kind.IMAGE, local: File? = null, blurHash: String? = null) :
    this(Outgoing.runtime.let { runtime -> runtime.item(key, local, blurHash) { OutgoingEntry(key, kind, local, blurHash, runtime) } })

  /** The app's own rule for opening; the default is `ready` only. */
  @Volatile var openable: ((OutgoingPhase) -> Boolean)? = null

  val key: String get() = entry.key
  val kind: Kind get() = entry.kind
  /** The first blur hash declared for the key. */
  val blurHash: String? get() = entry.blurHash
  internal val blurHashes: StateFlow<String?> get() = entry.blurHashes

  /** The original kept by the library under the key until `ready`, or the declared file when no store is open; `null` from `ready` on. */
  val local: File? get() = entry.local
  val hasLocal: Boolean get() = entry.hasLocal

  /** Returns when the cover of the local is decoded, so a row can appear with the picture on its first frame; at once without a local. */
  suspend fun prepareCover() = entry.awaitCover()

  /** The small cover of [local], decoded once at adoption; `null` until then or without a local. */
  internal val cover: StateFlow<ImageBitmap?> get() = entry.cover

  /** A local that arrived after the item was declared: adopted (custody as at creation), the core is told. Does nothing when the item has one. */
  internal fun declareLocal(file: File?, blurHash: String? = null) = entry.touch(file, blurHash)

  /** The phase, observable outside any view. */
  val phase: OutgoingPhase get() = entry.phase

  /** The phase now and every change after it. */
  val phases: StateFlow<OutgoingPhase> get() = entry.phases
  val canOpen: Boolean get() = openable?.invoke(phase) ?: entry.canOpen

  /** The remote url from the server; `null` never takes a known url back. Setting it also means the upload is done. */
  var remote: String?
    get() = entry.remote
    set(value) { entry.remote = value }

  /** One call: the upload state stream of DBlayer. Duplicates and out-of-order values are folded by the core. Calling again replaces the earlier stream. */
  fun forward(upload: Flow<OutgoingUpload>): Job = entry.forward(upload)

  /** One upload state of DBlayer. */
  fun forward(upload: OutgoingUpload) = entry.forward(upload)

  /** Fetches the remote again; only from `failed(.remote)`. A failed upload is re-sent by the app and re-forwarded. */
  fun retry() = entry.retry()

  /** A composed view of this item is on screen: only then the "not ready yet" answer is asked again. */
  internal fun onScreen(visible: Boolean) = entry.onScreen(visible)
}

private fun Kind.toOutgoing(): OutgoingKind = when (this) {
  Kind.IMAGE -> OutgoingKind.IMAGE
  Kind.VIDEO -> OutgoingKind.VIDEO
  else -> throw IllegalArgumentException("outgoing media is an image or a video")
}

/**
 * The item of [key] from the registry, declared on first use. Same key = same item across row recycling.
 * [remote] and [upload] are inputs; the phase comes from the library.
 */
@Composable
fun rememberOutgoingMedia(key: String, kind: Kind = Kind.IMAGE, local: File? = null, blurHash: String? = null, remote: String? = null, upload: OutgoingUpload? = null): OutgoingMedia {
  val item = remember(key) { OutgoingMedia(key, kind, local, blurHash) }
  SideEffect {
    if (local != null || blurHash != null) item.declareLocal(local, blurHash)
    if (upload != null) item.forward(upload)
    if (remote != null) item.remote = remote
  }
  return item
}

private const val COVER_SIDE = 1024
