package com.noma4i.medialayer.ui

import android.app.ActivityManager
import android.content.ComponentCallbacks2
import android.content.Context
import android.content.res.Configuration
import android.Manifest
import android.content.pm.PackageManager
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.Trace
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import com.noma4i.medialayer.DeviceMemory
import com.noma4i.medialayer.AudioFocus
import com.noma4i.medialayer.Fetcher
import com.noma4i.medialayer.KeyRewrite
import com.noma4i.medialayer.MediaLayer
import com.noma4i.medialayer.MemoryReleaser
import com.noma4i.medialayer.MicrophonePermission
import com.noma4i.medialayer.NativeCallbacks
import com.noma4i.medialayer.OpenConfig
import com.noma4i.medialayer.PlayerEventsInterface
import com.noma4i.medialayer.Pressure
import com.noma4i.medialayer.SettingsStore
import com.noma4i.medialayer.SpecDefaults
import com.noma4i.medialayer.defaultLimits
import com.noma4i.medialayer.defaultPoolSettings
import com.noma4i.medialayer.specDefaults
import java.io.File
import java.util.Collections
import java.util.WeakHashMap
import java.lang.ref.WeakReference
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.launch
import kotlinx.coroutines.ensureActive
import coil3.ImageLoader
import okhttp3.Call
import okhttp3.OkHttpClient

internal class HeldResources(val signals: SystemSignals?, val factory: ExoPlayerSlotFactory?, val imageLoader: ImageLoader?, val layer: MediaLayer?)

internal class Binding(val factory: ExoPlayerSlotFactory, val signals: SystemSignals, val imageLoader: ImageLoader, val link: AudioLink)

private class SystemMicrophonePermission(private val context: Context) : MicrophonePermissionPort, AutoCloseable {
  private val appOps = context.getSystemService(android.app.AppOpsManager::class.java)
  private var listener: android.app.AppOpsManager.OnOpChangedListener? = null
  /** Android cannot tell a permission never asked from a refused one without an activity: not granted is always `DENIED`. */
  override fun state() = if (context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) MicrophonePermission.GRANTED else MicrophonePermission.DENIED
  override fun listen(sink: (MicrophonePermission) -> Unit) {
    val callback = android.app.AppOpsManager.OnOpChangedListener { _, _ -> sink(state()) }
    listener = callback
    appOps.startWatchingMode(android.app.AppOpsManager.OPSTR_RECORD_AUDIO, context.packageName, callback)
  }
  override fun close() { listener?.let(appOps::stopWatchingMode); listener = null }
}

private val bindings: MutableMap<MediaLayer, Binding> = Collections.synchronizedMap(WeakHashMap())

private val openScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

internal val MediaLayer.binding: Binding? get() = bindings[this]

val MediaLayer.microphoneAvailability get() = binding?.link?.takeUnless { it.isClosed }?.microphoneAvailability ?: kotlinx.coroutines.flow.emptyFlow()
fun MediaLayer.callAudio(kind: MediaCallKind): MediaCallAudio = (binding?.link ?: throw com.noma4i.medialayer.MediaException.Closed()).call(kind)
suspend fun MediaLayer.readVolume(): MediaVolumeReading? = (binding?.link ?: throw com.noma4i.medialayer.MediaException.Closed()).readVolume()
fun MediaLayer.volumeRaises() = (binding?.link ?: throw com.noma4i.medialayer.MediaException.Closed()).volumeRaises()

fun MediaLayer.Companion.open(
  context: Context,
  fetcher: Fetcher? = null,
  settings: SettingsStore? = null,
  callFactory: Call.Factory? = null,
  audioFocus: MediaAudioFocus = MediaAudioFocus.Mix,
  imageMemoryBytes: Int? = null,
  videoOutputCounters: VideoOutputCounters? = null,
  cacheKeyRewrites: List<KeyRewrite> = emptyList(),
  adaptiveBitrate: Boolean = false
): Deferred<MediaLayer> =
  openMediaLayer(context, fetcher, settings, callFactory, lifecycle = ProcessLifecycleOwner.get().lifecycle, audioFocus = audioFocus, imageMemoryBytes = imageMemoryBytes, videoOutputCounters = videoOutputCounters, cacheKeyRewrites = cacheKeyRewrites, adaptiveBitrate = adaptiveBitrate) { MediaLayer.open(it) }

fun MediaLayer.Companion.open(
  context: Context,
  spec: String,
  fetcher: Fetcher? = null,
  settings: SettingsStore? = null,
  callFactory: Call.Factory? = null,
  audioFocus: MediaAudioFocus = MediaAudioFocus.Mix,
  imageMemoryBytes: Int? = null,
  videoOutputCounters: VideoOutputCounters? = null,
  cacheKeyRewrites: List<KeyRewrite> = emptyList(),
  adaptiveBitrate: Boolean = false
): Deferred<MediaLayer> =
  openMediaLayer(context, fetcher, settings, callFactory, defaults = { specDefaults(spec) }, lifecycle = ProcessLifecycleOwner.get().lifecycle, audioFocus = audioFocus, imageMemoryBytes = imageMemoryBytes, videoOutputCounters = videoOutputCounters, cacheKeyRewrites = cacheKeyRewrites, adaptiveBitrate = adaptiveBitrate) { MediaLayer.open(it) }

internal fun isEmulator(hardware: String = Build.HARDWARE): Boolean = hardware in EMULATOR_HARDWARE

private val EMULATOR_HARDWARE = setOf("goldfish", "ranchu", "cutf_cvm", "vbox86")

private fun platformDefaults(): SpecDefaults = SpecDefaults(defaultLimits(), defaultPoolSettings(), emptyList())

internal fun openMediaLayer(
  context: Context,
  fetcher: Fetcher? = null,
  settings: SettingsStore? = null,
  callFactory: Call.Factory? = null,
  defaults: () -> SpecDefaults = ::platformDefaults,
  emulator: Boolean = isEmulator(),
  lifecycle: Lifecycle,
  audioFocus: MediaAudioFocus = MediaAudioFocus.Mix,
  imageMemoryBytes: Int? = null,
  videoOutputCounters: VideoOutputCounters? = null,
  cacheKeyRewrites: List<KeyRewrite> = emptyList(),
  adaptiveBitrate: Boolean = false,
  codecWarmup: CodecWarmup = CodecWarmup.process,
  audioPorts: AudioPorts? = null,
  volume: VolumePort? = null,
  slotFactory: com.noma4i.medialayer.PlayerSlotFactory? = null,
  install: () -> Unit = NativeCallbacks::install,
  scope: CoroutineScope = openScope,
  open: (OpenConfig) -> MediaLayer
): Deferred<MediaLayer> {
  ScreenWindows.know(context)
  val app = context.applicationContext
  var audio: AudioLink? = null
  val lock = Any()
  var factory: ExoPlayerSlotFactory? = null
  var reference: WeakReference<MediaLayer>? = null
  var imageLoader: ImageLoader? = null
  var signals: SystemSignals? = null
  fun detach(): HeldResources = synchronized(lock) {
    HeldResources(signals, factory, imageLoader, reference?.get()).also {
      signals = null
      factory = null
      imageLoader = null
    }
  }
  fun finish(held: HeldResources) {
    runCatching { held.factory?.release() }.onFailure { Media.recordNativeFailure(com.noma4i.medialayer.FailureSource.DEVICE, it) }
    runCatching { audio?.close() }.onFailure { Media.recordNativeFailure(com.noma4i.medialayer.FailureSource.SESSION, it) }
    runCatching { held.imageLoader?.shutdown() }.onFailure { Media.recordNativeFailure(com.noma4i.medialayer.FailureSource.DEVICE, it) }
  }
  fun unpublish(held: HeldResources) {
    held.layer?.let { bindings.remove(it) }
    if (Media.link === audio) Media.link = null
    onTestChange?.invoke()
  }
  val releaser = object : MemoryReleaser {
    override fun dropMemoryCaches() {
      synchronized(lock) { imageLoader }?.memoryCache?.clear()
      onTestChange?.invoke()
    }

    override suspend fun shutdown() {
      val held = detach()
      try {
        finish(held)
        audio?.awaitClosed()
      } finally {
        try { held.signals?.unregister() } finally { unpublish(held) }
      }
    }
  }
  val created = AtomicReference<MediaLayer?>()
  val opened = scope.async {
    val client by lazy(LazyThreadSafetyMode.NONE) { OkHttpClient() }
    Trace.beginSection("MediaLayer.open.platform")
    val slots: ExoPlayerSlotFactory
    val dir: File
    val device: DeviceMemory
    try {
      codecWarmup.start()
      slots = ExoPlayerSlotFactory(app, callFactory ?: client, startMuted = emulator, videoOutputCounters = videoOutputCounters)
      synchronized(lock) { factory = slots }
      dir = File(app.cacheDir, "medialayer").apply { mkdirs() }
      CaptureFiles.sweepOrphans(CaptureFiles.directory(app))
      OutgoingStore.sweep(File(dir, "outgoing"))
      device = deviceMemory(app)
    } finally { Trace.endSection() }
    ensureActive()
    Trace.beginSection("MediaLayer.open.jna")
    try { install() } finally { Trace.endSection() }
    MediaTrace.install()
    Trace.beginSection("MediaLayer.open.defaults")
    val resolved = try { defaults() } finally { Trace.endSection() }
    val config = OpenConfig(
      dir = dir.path,
      fetcher = fetcher ?: OkHttpFetcher(client),
      settings = settings ?: SharedPreferencesSettings(app),
      slots = slotFactory ?: slots,
      device = device,
      defaults = resolved.defaults,
      pool = resolved.pool,
      namespaceHeaders = resolved.namespaceHeaders,
      cacheKeyRewrites = cacheKeyRewrites,
      adaptiveBitrate = adaptiveBitrate,
      imageWindows = resolved.imageWindows,
      forwardHeaders = resolved.forwardHeaders,
      evictVideo = resolved.evictVideo,
      evictImage = resolved.evictImage,
      evictAudio = resolved.evictAudio,
      memoryReleaser = releaser,
      silent = emulator,
      audioFocus = when (audioFocus) { MediaAudioFocus.Exclusive -> AudioFocus.EXCLUSIVE; MediaAudioFocus.Duck -> AudioFocus.DUCK; MediaAudioFocus.Mix -> AudioFocus.MIX }
    )
    ensureActive()
    Trace.beginSection("MediaLayer.open.ffi")
    val layer = try { open(config) } finally { Trace.endSection() }
    created.set(layer)
    ensureActive()
    val link = AudioLink(layer, audioPorts ?: AudioPorts(AudioSystem(app), SystemMicrophonePermission(app)), volume ?: SystemVolume(app))
    layer.setMutedAll(Media.muted)
    audio = link
    slots.link = link
    Media.link = link
    synchronized(lock) { reference = WeakReference(layer) }
    val loader = mediaImageLoader(app, ImageBytes { url, headers ->
      val media = reference?.get() ?: throw CancellationException("MediaLayer was closed")
      media.fetchImage(url, headers)
    }, imageMemoryBytes, layer.imageStats(), PixelSizeMemo(), layer.viewDecodeAdmit())
    synchronized(lock) { imageLoader = loader }
    layer.setTonePreparation(ToneFrames(layer, app, loader))
    val events = layer.playerEvents()
    ensureActive()
    slots.bind(events)
    val registered = SystemSignals(app, events, lifecycle, link::foreground).also { it.register() }
    synchronized(lock) { signals = registered }
    bindings[layer] = Binding(slots, registered, loader, link)
    layer
  }
  opened.invokeOnCompletion { failure ->
    val layer = created.getAndSet(null)
    if (failure != null) {
      layer?.close()
      val held = detach()
      finish(held)
      scope.launch { try { held.signals?.unregister() } finally { unpublish(held) } }
    }
  }
  return opened
}

internal fun deviceMemory(context: Context): DeviceMemory {
  val manager = context.getSystemService(ActivityManager::class.java)
  val info = ActivityManager.MemoryInfo().also { manager.getMemoryInfo(it) }
  return DeviceMemory((info.totalMem / BYTES_PER_MB).toUInt(), manager.memoryClass.toUInt(), manager.isLowRamDevice)
}

private const val BYTES_PER_MB = 1024L * 1024L

/** INV-IMAGE-122: tells once when a network is usable again or the default one changes. */
internal class NetworkReturn<Identity : Any> {
  private var seen = false
  private var online = false
  private var known: Identity? = null

  /** The first input is the state found at the start and tells nothing. */
  fun tells(satisfied: Boolean, identity: Identity?): Boolean {
    val told = seen && satisfied && (!online || known != identity)
    seen = true
    online = satisfied
    known = identity
    return told
  }
}

/** INV-IMAGE-122, INV-ANDROID-09: the system side can keep a callback after unregister, so this one holds only the events until [stop]. */
internal class NetworkWatch(events: PlayerEventsInterface) : ConnectivityManager.NetworkCallback() {
  private val lock = Any()
  private val rule = NetworkReturn<Network>()
  private var events: PlayerEventsInterface? = events

  /** The start state enters the rule first; a callback that comes during [register] waits for the lock. */
  fun start(current: Network?, register: () -> Unit): Unit = synchronized(lock) {
    rule.tells(current != null, current)
    register()
  }

  /** Final: a callback after it tells nothing. */
  fun stop(): Unit = synchronized(lock) { events = null }

  override fun onAvailable(network: Network) = report(true, network)

  override fun onLost(network: Network) = report(false, null)

  private fun report(satisfied: Boolean, network: Network?): Unit = synchronized(lock) {
    val listener = events ?: return@synchronized
    if (rule.tells(satisfied, network)) listener.networkAvailable()
  }
}

@Suppress("DEPRECATION", "OVERRIDE_DEPRECATION")
internal class SystemSignals(
  private val context: Context,
  private val events: PlayerEventsInterface,
  private val lifecycle: Lifecycle,
  private val microphoneForeground: (Boolean) -> Unit = {}
) : ComponentCallbacks2, DefaultLifecycleObserver {
  private val registrationLock = Any()
  private var registered = false
  private var unregistered = false
  private var networks: ConnectivityManager? = null
  private var networkWatch: NetworkWatch? = null

  fun register(): Unit = synchronized(registrationLock) {
    if (registered || unregistered) return
    SystemReduceMotion.install(context)
    context.registerComponentCallbacks(this)
    registered = true
    watchNetwork()
    onMain { synchronized(registrationLock) { if (registered) lifecycle.addObserver(this) } }
  }

  suspend fun unregister() {
    val done = CompletableDeferred<Unit>()
    onMain {
      runCatching {
        synchronized(registrationLock) {
          if (!registered) return@synchronized
          registered = false
          unregistered = true
          context.unregisterComponentCallbacks(this@SystemSignals)
          lifecycle.removeObserver(this@SystemSignals)
          networkWatch?.let { watch ->
            try {
              networks?.unregisterNetworkCallback(watch)
            } finally {
              watch.stop()
              networkWatch = null
              networks = null
            }
          }
        }
      }.fold({ done.complete(Unit) }, { done.completeExceptionally(it) })
    }
    done.await()
  }

  /** Called under [registrationLock]. */
  private fun watchNetwork() {
    val manager = context.getSystemService(ConnectivityManager::class.java)
      ?: return Media.recordNativeFailure(com.noma4i.medialayer.FailureSource.DEVICE, IllegalStateException("ConnectivityManager is missing"))
    val watch = NetworkWatch(events)
    try {
      watch.start(manager.activeNetwork) { manager.registerDefaultNetworkCallback(watch) }
      networks = manager
      networkWatch = watch
    } catch (error: RuntimeException) {
      watch.stop()
      Media.recordNativeFailure(com.noma4i.medialayer.FailureSource.DEVICE, error)
    }
  }

  private val isBackground = AtomicBoolean(false)

  override fun onTrimMemory(level: Int) {
    pressure(level)?.let { events.memoryWarning(it) }
  }

  override fun onLowMemory() = events.memoryWarning(Pressure.CRITICAL)

  override fun onConfigurationChanged(newConfig: Configuration) = Unit

  override fun onStart(owner: LifecycleOwner) {
    isBackground.set(false)
    microphoneForeground(true)
    events.foreground()
  }

  override fun onStop(owner: LifecycleOwner) = goBackground()

  private fun goBackground() {
    if (isBackground.compareAndSet(false, true)) { microphoneForeground(false); events.background() }
  }

  private fun pressure(level: Int): Pressure? = when (level) {
    ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL -> Pressure.CRITICAL
    ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW -> Pressure.MODERATE
    else -> null
  }

  private fun onMain(work: () -> Unit) {
    if (Looper.myLooper() == Looper.getMainLooper()) work() else {
      Handler(Looper.getMainLooper()).post(work)
      onTestChange?.invoke()
    }
  }
}
