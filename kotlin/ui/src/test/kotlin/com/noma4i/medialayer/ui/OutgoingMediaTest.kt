package com.noma4i.medialayer.ui

import android.content.Context
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Text
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import coil3.request.allowHardware
import com.noma4i.medialayer.Kind
import com.noma4i.medialayer.OutgoingPhase
import com.noma4i.medialayer.OutgoingUpload
import com.noma4i.medialayer.RemoteResult
import com.noma4i.medialayer.testing.FakeOutgoingRemote
import com.noma4i.medialayer.testing.ManualOutgoingClock
import com.noma4i.medialayer.testing.OutgoingTesting
import java.io.File
import kotlin.coroutines.CoroutineContext
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf

@RunWith(MediaLayerTestRunner::class)
class OutgoingMediaTest {
  @get:Rule val rule = createComposeRule()

  private val context = ApplicationProvider.getApplicationContext<Context>()
  private val layer = RecordingLayer()
  private val slots = ExoPlayerSlotFactory(context, startMuted = true).onMainLooper()
  private val looper = shadowOf(android.os.Looper.getMainLooper())
  private val remote = FakeOutgoingRemote()
  private val clock = ManualOutgoingClock()
  private val store = File(context.cacheDir, "outgoing-test").apply { deleteRecursively(); mkdirs() }
  private val original = File(context.cacheDir, "original.png").apply { writeBytes(pngBytes()) }
  private val loader by lazy { mediaImageLoader(context, ImageBytes { _, _ -> com.noma4i.medialayer.ImageFetchResult(pngBytes(), com.noma4i.medialayer.ImageOrigin.CACHE) }, stats = layer.imageStats()).newBuilder().allowHardware(false).build() }

  @Before fun install() = Outgoing.install(remote, clock, store)
  @After fun uninstall() = Outgoing.reset()

  private fun declare(key: String, local: File? = original, blurHash: String? = null) = OutgoingMedia(key, Kind.IMAGE, local, blurHash)

  private fun waitFor(condition: () -> Boolean) = rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); condition() }

  private fun described(key: String): String? = rule.onNodeWithTag("outgoing-$key").fetchSemanticsNode().config.getOrNull(SemanticsProperties.StateDescription)

  @Test
  fun the_public_testing_seam_drives_an_item_to_ready() {
    val seamRemote = FakeOutgoingRemote()
    OutgoingTesting.install(seamRemote, ManualOutgoingClock())
    try {
      val url = "https://cdn/seam.png"
      seamRemote.hold(url)
      val item = declare("seam")
      item.remote = url
      waitFor { seamRemote.requestCount(url) == 1 }
      assertFalse(item.phase == OutgoingPhase.Ready)
      seamRemote.complete(url)
      waitFor { item.phase == OutgoingPhase.Ready }
      assertTrue(item.canOpen)
    } finally {
      OutgoingTesting.reset()
    }
  }

  @Test
  fun inv_outgoing_12_there_is_a_picture_in_every_frame_from_sending_to_ready_with_a_late_remote() {
    val item = declare("m12")
    remote.hold("https://cdn/m12.png")
    rule.setContent { MediaLayerProvider(CompletableDeferred(layer), loader, slots.players) { OutgoingMediaView(item, Modifier.size(50.dp)) } }
    waitFor { rule.onAllNodes(hasContentDescription("cover")).fetchSemanticsNodes().isNotEmpty() }
    assertEquals("sending", described("m12"))

    item.forward(OutgoingUpload.Sent)
    item.remote = "https://cdn/m12.png"
    waitFor { described("m12") == "fetchingRemote" }
    rule.onNodeWithContentDescription("cover").assertExists()

    remote.complete("https://cdn/m12.png")
    waitFor { described("m12") == "ready" && rule.onAllNodes(hasContentDescription("cover")).fetchSemanticsNodes().isEmpty() }
    rule.onNodeWithContentDescription("cover").assertDoesNotExist()
  }

  @Test
  fun inv_outgoing_19_a_late_local_is_taken_and_its_cover_is_ready_on_the_first_frame() {
    val item = declare("m19", local = null, blurHash = "LEHV6nWB2yk8pyo0adR*.7kCMdnj")
    assertFalse(item.hasLocal)
    assertEquals(null, item.cover.value)
    declare("m19", local = original)
    assertTrue(item.hasLocal)
    assertTrue(item.local != null)
    waitFor { item.cover.value != null }
    var loaderHasLocal = false
    rule.setContent { MediaLayerProvider(CompletableDeferred(layer), loader, slots.players) { OutgoingMediaView(item, Modifier.size(50.dp), cover = OutgoingCover.BlurredLocal(12.dp), loader = { _, hasLocal -> loaderHasLocal = hasLocal }) } }
    rule.onNodeWithContentDescription("cover-blurred").assertExists()
    assertTrue(loaderHasLocal)
  }

  @Test
  fun inv_outgoing_19_missing_then_valid() {
    val gone = File(context.cacheDir, "gone.png")
    fun listing() = store.walkTopDown().filter { it != store }.map { "${it.relativeTo(store).path}${if (it.isDirectory) "/" else ":${it.length()}"}" }.toList()
    val first = declare("m19-first", local = gone)
    val missingListing = listing()
    val folder = File(context.cacheDir, "m19-dir-src").apply { deleteRecursively(); mkdirs(); File(this, "dummy").writeText("other key") }
    val directoryItem = declare("m19-dir", local = folder)
    val directoryListing = listing()
    assertEquals(emptyList<String>(), missingListing)
    assertFalse(directoryItem.hasLocal)
    assertEquals(null, directoryItem.local)
    assertEquals(emptyList<String>(), directoryListing)
    assertTrue(File(folder, "dummy").exists())
    assertFalse(first.hasLocal)
    assertEquals(null, first.local)
    runBlocking { first.prepareCover() }
    assertEquals(null, first.cover.value)
    val firstFile = File(context.cacheDir, "m19-first.png").apply { writeBytes(pngBytes()) }
    declare("m19-first", local = firstFile)
    assertTrue(first.hasLocal)
    runBlocking { first.prepareCover() }
    assertTrue(first.cover.value != null)
    firstFile.delete()
    assertTrue(first.local!!.exists())

    val late = declare("m19-late", local = null)
    declare("m19-late", local = gone)
    assertFalse(late.hasLocal)
    assertEquals(null, late.local)
    val lateFile = File(context.cacheDir, "m19-late.png").apply { writeBytes(pngBytes()) }
    declare("m19-late", local = lateFile)
    assertTrue(late.hasLocal)
    runBlocking { late.prepareCover() }
    assertTrue(late.cover.value != null)
    lateFile.delete()
    val kept = late.local!!
    assertTrue(kept.exists())
    declare("m19-late", local = gone)
    assertEquals(kept, late.local)
    assertTrue(late.hasLocal)

    Outgoing.install(remote, clock, store)
    val rebuilt = declare("m19-late", local = gone)
    assertTrue(rebuilt.hasLocal)
    assertEquals(kept, rebuilt.local)
    assertTrue(kept.isFile)
    assertEquals(2, store.listFiles()!!.count { it.isDirectory })
    assertTrue(first.local!!.isFile)
    assertEquals(pngBytes().size.toLong(), first.local!!.length())
    assertEquals(pngBytes().size.toLong(), kept.length())
  }

  @Test
  fun inv_outgoing_13_the_blurred_cover_is_only_before_ready() {
    val item = declare("m13")
    remote.hold("https://cdn/m13.png")
    rule.setContent { MediaLayerProvider(CompletableDeferred(layer), loader, slots.players) { OutgoingMediaView(item, Modifier.size(50.dp), cover = OutgoingCover.BlurredLocal(12.dp)) } }
    waitFor { rule.onAllNodes(hasContentDescription("cover-blurred")).fetchSemanticsNodes().isNotEmpty() }
    item.remote = "https://cdn/m13.png"
    remote.complete("https://cdn/m13.png")
    waitFor { described("m13") == "ready" && rule.onAllNodes(hasContentDescription("cover-blurred")).fetchSemanticsNodes().isEmpty() }
    rule.onNodeWithContentDescription("cover-blurred").assertDoesNotExist()
  }

  @Test
  fun inv_outgoing_14_a_remote_failure_keeps_the_local_picture_and_retry_reaches_ready() {
    val item = declare("m14")
    val url = "https://cdn/m14.png"
    remote.answer(url, RemoteResult.Failed(500u, "boom"))
    rule.setContent { MediaLayerProvider(CompletableDeferred(layer), loader, slots.players) { OutgoingMediaView(item, Modifier.size(50.dp), failure = { Text("failed-overlay") }) } }
    item.remote = url
    waitFor { described("m14") == "failed.remote" }
    rule.onNodeWithContentDescription("cover").assertExists()
    rule.onNodeWithText("failed-overlay").assertExists()

    remote.hold(url)
    item.retry()
    waitFor { described("m14") == "fetchingRemote" }
    remote.complete(url)
    waitFor { described("m14") == "ready" }
    assertEquals(2, remote.requestCount(url))
  }

  @Test
  fun inv_outgoing_15_can_open_only_at_ready_and_the_app_rule_overrides() {
    val item = declare("m15")
    remote.hold("https://cdn/m15.png")
    assertFalse(item.canOpen)
    item.remote = "https://cdn/m15.png"
    assertFalse(item.canOpen)
    item.openable = { it is OutgoingPhase.FetchingRemote }
    assertTrue(item.canOpen)
    item.openable = null
    remote.complete("https://cdn/m15.png")
    waitFor { item.phase == OutgoingPhase.Ready }
    assertTrue(item.canOpen)
    item.openable = { false }
    assertFalse(item.canOpen)
  }

  @Test
  fun inv_outgoing_16_at_most_two_remote_fetches_run_at_once_with_ten_items() {
    (0 until 10).forEach { remote.hold("https://cdn/album$it.png") }
    val items = (0 until 10).map { declare("album$it", blurHash = null) }
    items.forEachIndexed { index, item -> item.remote = "https://cdn/album$index.png" }
    waitFor { remote.inFlight == 2 }
    assertEquals(2, remote.peakInFlight)
    (0 until 10).forEach { remote.complete("https://cdn/album$it.png") }
    waitFor { items.all { it.phase == OutgoingPhase.Ready } }
    assertEquals(2, remote.peakInFlight)
  }

  @Test
  fun inv_outgoing_17_the_original_is_kept_for_the_same_key_and_released_at_ready() {
    val item = declare("m17")
    val kept = item.local!!
    assertTrue(kept.exists())
    assertTrue(kept.path.startsWith(store.path))
    assertEquals(kept, declare("m17", File(context.cacheDir, "other.png")).local)
    assertTrue(OutgoingStore(store).held("m17"))
    remote.answer("https://cdn/m17.png", RemoteResult.Complete)
    item.remote = "https://cdn/m17.png"
    waitFor { item.phase == OutgoingPhase.Ready }
    waitFor { !OutgoingStore(store).held("m17") }
  }

  @Test
  fun inv_outgoing_17_a_new_registry_recovers_the_kept_original_without_a_supplied_local() {
    val kept = declare("m17r").local!!
    val meta = File(kept.parentFile, "meta")
    meta.writeText("123\n456")
    Outgoing.install(remote, clock, store)
    assertTrue(original.delete())
    val restored = declare("m17r", local = null)
    assertEquals(kept, restored.local)
    assertTrue(kept.exists())
    assertTrue(restored.hasLocal)
    val times = meta.readText().lines().map { it.toLong() }
    assertEquals(123L, times[0])
    assertTrue(times[1] > 456L)
    waitFor { restored.cover.value != null }
  }

  @Test
  fun inv_outgoing_17_ready_clears_local_and_cover_and_redeclaring_takes_nothing_back() {
    val item = declare("m17c")
    val kept = item.local!!
    waitFor { item.cover.value != null }
    remote.answer("https://cdn/m17c.png", RemoteResult.Complete)
    item.remote = "https://cdn/m17c.png"
    waitFor { item.phase == OutgoingPhase.Ready }
    assertEquals(null, item.local)
    assertEquals(null, item.cover.value)
    assertEquals(null, declare("m17c").local)
    remote.hold("https://cdn/m17c2.png")
    item.remote = "https://cdn/m17c2.png"
    assertEquals(null, declare("m17c").local)
    assertFalse(kept.exists())
    assertFalse(OutgoingStore(store).held("m17c"))
  }

  @Test
  fun inv_outgoing_17_a_decode_that_is_late_for_ready_publishes_no_cover() {
    val queued = java.util.concurrent.ConcurrentLinkedQueue<Runnable>()
    val dispatcher = prepareDispatcher
    prepareDispatcher = object : CoroutineDispatcher() {
      override fun dispatch(context: CoroutineContext, block: Runnable) { queued.add(block) }
    }
    try {
      val item = declare("m17d")
      waitFor { queued.isNotEmpty() }
      remote.answer("https://cdn/m17d.png", RemoteResult.Complete)
      item.remote = "https://cdn/m17d.png"
      waitFor { item.phase == OutgoingPhase.Ready }
      while (true) (queued.poll() ?: break).run()
      runBlocking { item.prepareCover() }
      assertEquals(null, item.cover.value)
    } finally {
      prepareDispatcher = dispatcher
    }
  }

  private fun withQueuedRenewals(body: (queued: java.util.Queue<Runnable>, runQueued: () -> Unit) -> Unit) {
    val queued = java.util.concurrent.ConcurrentLinkedQueue<Runnable>()
    val runQueued = { while (true) (queued.poll() ?: break).run() }
    // The drain is shared: an earlier test's renewal must be written before this one queues its own.
    waitFor { OutgoingStore.renewalsIdle }
    val dispatcher = OutgoingStore.renewalDispatcher
    OutgoingStore.renewalDispatcher = object : CoroutineDispatcher() {
      override fun dispatch(context: CoroutineContext, block: Runnable) { queued.add(block) }
    }
    try {
      body(queued, runQueued)
    } finally {
      runQueued()
      OutgoingStore.renewalDispatcher = dispatcher
    }
  }

  @Test
  fun inv_outgoing_17_a_declaration_after_ready_queues_no_renewal() = withQueuedRenewals { queued, _ ->
    val item = declare("m17q")
    remote.answer("https://cdn/m17q.png", RemoteResult.Complete)
    item.remote = "https://cdn/m17q.png"
    waitFor { item.phase == OutgoingPhase.Ready }
    declare("m17q")
    declare("m17q")
    assertEquals(0, queued.size)
  }

  @Test
  fun inv_outgoing_17_a_repeated_declaration_writes_its_time_off_the_caller() = withQueuedRenewals { _, runQueued ->
    Outgoing.install(remote, clock, File(store, "touch"))
    val meta = File(declare("m17t").local!!.parentFile, "meta")
    meta.writeText("123\n456")
    declare("m17t")
    declare("m17t")
    assertEquals("123\n456", meta.readText())
    runQueued()
    val times = meta.readText().lines().map { it.toLong() }
    assertEquals(123L, times[0])
    assertTrue(times[1] > 456L)
  }

  @Test
  fun inv_outgoing_17_a_pending_renewal_beats_the_sweep_and_never_brings_a_released_original_back() = withQueuedRenewals { _, runQueued ->
    val root = File(store, "sweep")
    var time = 1_000_000L
    val custody = OutgoingStore(root) { time }
    val kept = custody.adopt("m17s", original)!!
    val meta = File(kept.parentFile, "meta")
    time += 25 * 60 * 60 * 1000L
    val newest = time
    val folder = kept.parentFile!!
    custody.renew(folder)
    OutgoingStore(root) { newest }.sweep()
    assertTrue(kept.exists())
    assertEquals("1000000\n$newest", meta.readText())
    time -= 60 * 60 * 1000L
    custody.renew(folder)
    runQueued()
    assertEquals("1000000\n$newest", meta.readText())
    custody.renew(folder)
    OutgoingStore(root).release("m17s")
    custody.renew(folder)
    runQueued()
    assertFalse(kept.parentFile!!.exists())
  }

  @Test
  fun inv_outgoing_12_a_composed_view_keeps_the_picture_after_ready_until_the_remote_is_drawn() {
    val drawn = CompletableDeferred<Unit>()
    val slow = mediaImageLoader(context, ImageBytes { _, _ -> drawn.await(); com.noma4i.medialayer.ImageFetchResult(pngBytes(), com.noma4i.medialayer.ImageOrigin.CACHE) }, stats = layer.imageStats()).newBuilder().allowHardware(false).build()
    val item = declare("m12k")
    waitFor { item.cover.value != null }
    rule.setContent { MediaLayerProvider(CompletableDeferred(layer), slow, slots.players) { OutgoingMediaView(item, Modifier.size(50.dp)) } }
    rule.onNodeWithContentDescription("cover").assertExists()
    remote.answer("https://cdn/m12k.png", RemoteResult.Complete)
    item.remote = "https://cdn/m12k.png"
    waitFor { described("m12k") == "ready" }
    assertEquals(null, item.cover.value)
    rule.onNodeWithContentDescription("cover").assertExists()
    drawn.complete(Unit)
    waitFor { rule.onAllNodes(hasContentDescription("cover")).fetchSemanticsNodes().isEmpty() }
  }

  private class ReplacementScene(
    val key: String,
    val item: OutgoingMedia,
    val covers: () -> Int,
    val a: String,
    val b: String,
    val gateA2: CompletableDeferred<Unit>,
    val gateB: CompletableDeferred<Unit>,
    val aEntries: java.util.concurrent.atomic.AtomicInteger,
    val loader: coil3.ImageLoader
  )

  /** Controls shared by the replacement tests: cover 1 before A, 1 while A decodes, 0 once A is drawn, 1 while B is held. */
  private fun replacementScene(key: String): ReplacementScene {
    val gateA = CompletableDeferred<Unit>()
    val gateA2 = CompletableDeferred<Unit>()
    val gateB = CompletableDeferred<Unit>()
    val entries = java.util.concurrent.atomic.AtomicInteger()
    val a = "https://cdn/$key-a.png"
    val b = "https://cdn/$key-b.png"
    val slow = mediaImageLoader(context, ImageBytes { url, _ ->
      (if (url == b) gateB else if (entries.incrementAndGet() == 1) gateA else gateA2).await()
      com.noma4i.medialayer.ImageFetchResult(pngBytes(), com.noma4i.medialayer.ImageOrigin.CACHE)
    }, stats = layer.imageStats()).newBuilder().allowHardware(false).build()
    val tag = "$key-cover"
    val covers = { rule.onAllNodesWithTag(tag).fetchSemanticsNodes().size }
    val item = declare(key)
    waitFor { item.cover.value != null }
    rule.setContent { MediaLayerProvider(CompletableDeferred(layer), slow, slots.players) { OutgoingMediaView(item, Modifier.size(50.dp), cover = OutgoingCover.Custom { Text("cover", Modifier.testTag(tag)) }) } }
    rule.waitForIdle()
    assertEquals("initial cover", 1, covers())

    remote.answer(a, RemoteResult.Complete)
    item.remote = a
    waitFor { described(key) == "ready" }
    rule.waitForIdle()
    assertEquals("cover while A decodes", 1, covers())
    gateA.complete(Unit)
    waitFor { covers() == 0 }
    assertEquals("cover after A drawn", 0, covers())

    remote.hold(b)
    item.remote = b
    waitFor { remote.requestCount(b) == 1 && described(key) == "fetchingRemote" }
    rule.waitForIdle()
    assertEquals("cover count while B is pending", 1, covers())
    return ReplacementScene(key, item, covers, a, b, gateA2, gateB, entries, slow)
  }

  @Test
  fun inv_outgoing_12_remote_replacement_cover() {
    val s = replacementScene("m12r")
    remote.complete(s.b, RemoteResult.Failed(500u, "boom"))
    waitFor { described(s.key) == "failed.remote" }
    rule.waitForIdle()
    assertEquals("cover count after B failed", 1, s.covers())

    remote.answer(s.b, RemoteResult.Complete)
    s.item.retry()
    waitFor { described(s.key) == "ready" }
    rule.waitForIdle()
    assertEquals("cover count while retried B decodes", 1, s.covers())
    s.gateB.complete(Unit)
    waitFor { s.covers() == 0 }
    assertEquals(0, s.covers())
  }

  @Test
  fun inv_outgoing_12_remote_return_cover() {
    val s = replacementScene("m12t")
    s.loader.memoryCache?.clear()
    remote.answer(s.a, RemoteResult.Complete)
    s.item.remote = s.a
    waitFor { described(s.key) == "ready" && s.aEntries.get() == 2 }
    rule.waitForIdle()
    val blocked = s.covers()
    assertEquals(2, s.aEntries.get())
    assertEquals("cover count while the second A decodes", 1, blocked)
    s.gateA2.complete(Unit)
    waitFor { s.covers() == 0 }
    assertEquals(0, s.covers())
  }

  @Test
  fun inv_outgoing_18_not_ready_is_asked_again_every_five_seconds_only_while_on_screen() {
    val item = declare("m18")
    val url = "https://cdn/m18.mp4"
    remote.answer(url, RemoteResult.NotReady)
    item.remote = url
    waitFor { remote.requestCount(url) == 1 && item.phase is OutgoingPhase.FetchingRemote }
    clock.advance()
    assertEquals(1, remote.requestCount(url))
    item.onScreen(true)
    waitFor { clock.sleeping == 1 }
    clock.advance()
    waitFor { remote.requestCount(url) == 2 }
    item.onScreen(false)
  }

  private val scopeChildren get() = Outgoing.runtime.scope.coroutineContext[kotlinx.coroutines.Job]!!.children

  @Test
  fun inv_outgoing_17_audit_a_live_handle_keeps_its_identity_past_512_other_keys() {
    val first = declare("a17", local = null)
    remote.answer("https://cdn/a17.png", RemoteResult.Complete)
    first.remote = "https://cdn/a17.png"
    waitFor { first.phase == OutgoingPhase.Ready }
    val others = (0 until 520).map { declare("other$it", local = null) }
    others.forEachIndexed { index, item -> remote.answer("https://cdn/o$index.png", RemoteResult.Complete); item.remote = "https://cdn/o$index.png" }
    waitFor { others.all { it.phase == OutgoingPhase.Ready } }
    assertEquals(OutgoingPhase.Ready, Media.outgoing("a17")?.phase)
    assertTrue(first.phases === declare("a17", local = null).phases)
    // A busy item is never evicted: 512 ready ones after it change nothing.
    val busy = declare("b17", local = null)
    remote.hold("https://cdn/b17.png")
    busy.remote = "https://cdn/b17.png"
    (0 until 520).forEach { declare("more$it", local = null).also { item -> remote.answer("https://cdn/m$it.png", RemoteResult.Complete); item.remote = "https://cdn/m$it.png" } }
    assertTrue(busy.phases === declare("b17", local = null).phases)
    remote.complete("https://cdn/b17.png")
    waitFor { busy.phase == OutgoingPhase.Ready }
  }

  @Test
  fun inv_outgoing_07_audit_a_cancelled_attempt_that_returns_late_changes_nothing() {
    val attempts = java.util.concurrent.atomic.AtomicInteger()
    val first = CompletableDeferred<Unit>()
    val third = CompletableDeferred<Unit>()
    Outgoing.install({ _, _ ->
      when (attempts.incrementAndGet()) {
        1 -> { kotlinx.coroutines.withContext(kotlinx.coroutines.NonCancellable) { first.await() }; RemoteResult.Complete }
        2 -> kotlinx.coroutines.awaitCancellation()
        3 -> { third.await(); RemoteResult.Failed(500u, "boom") }
        else -> RemoteResult.Complete
      }
    }, clock, store)
    val item = declare("m07", local = null)
    item.remote = "https://cdn/a07.png"
    waitFor { attempts.get() == 1 }
    item.remote = "https://cdn/b07.png"
    waitFor { attempts.get() == 2 }
    item.remote = "https://cdn/a07.png"
    waitFor { attempts.get() == 3 }
    first.complete(Unit)
    // The cancelled first attempt is a child until it has reported, so one child left = its result was dropped or taken.
    waitFor { scopeChildren.count() == 1 }
    assertTrue(item.phase is OutgoingPhase.FetchingRemote)
    third.complete(Unit)
    waitFor { item.phase is OutgoingPhase.Failed }
    item.retry()
    waitFor { item.phase == OutgoingPhase.Ready }
    assertEquals(4, attempts.get())
  }

  @Test
  fun inv_outgoing_19_audit_the_first_blur_hash_is_kept_and_a_late_one_is_seen_on_the_same_key() {
    val first = declare("m19a", local = null, blurHash = null)
    assertEquals(null, first.blurHash)
    declare("m19a", local = null, blurHash = "LEHV6nWB2yk8pyo0adR*.7kCMdnj")
    declare("m19a", local = null, blurHash = "L00000fQfQfQfQfQfQfQfQfQfQfQ")
    assertEquals("LEHV6nWB2yk8pyo0adR*.7kCMdnj", first.blurHash)
    val declared = androidx.compose.runtime.mutableStateOf<String?>(null)
    lateinit var composed: OutgoingMedia
    rule.setContent { composed = rememberOutgoingMedia("m19b", blurHash = declared.value) }
    assertEquals(null, composed.blurHash)
    declared.value = "LEHV6nWB2yk8pyo0adR*.7kCMdnj"
    rule.waitForIdle()
    assertEquals("LEHV6nWB2yk8pyo0adR*.7kCMdnj", composed.blurHash)
    declared.value = "L00000fQfQfQfQfQfQfQfQfQfQfQ"
    rule.waitForIdle()
    assertEquals("LEHV6nWB2yk8pyo0adR*.7kCMdnj", composed.blurHash)
  }

  @Test
  fun inv_outgoing_12_audit_a_video_remote_is_never_fetched_as_a_picture() {
    val video = OutgoingMedia("m12v", Kind.VIDEO, null, null)
    remote.hold("https://cdn/m12v.mp4")
    video.remote = "https://cdn/m12v.mp4"
    // A held fetch would stay a child of the scope: none is started for a video.
    assertEquals(0, scopeChildren.count())
    assertEquals(0, remote.requestCount("https://cdn/m12v.mp4"))
    assertFalse(video.phase == OutgoingPhase.Ready)
  }

  @Test
  fun inv_memory_14_outgoing_decode_budget() {
    val manager = context.getSystemService(android.app.ActivityManager::class.java)
    shadowOf(manager).setMemoryInfo(android.app.ActivityManager.MemoryInfo().apply { totalMem = 8L shl 30; availMem = 4L shl 30 })
    shadowOf(manager).setMemoryClass(256)
    val owner = object : androidx.lifecycle.LifecycleOwner {
      override val lifecycle = androidx.lifecycle.LifecycleRegistry.createUnsafe(this)
    }
    val media = openMediaLayer(context as android.app.Application, settings = SharedPreferencesSettings(context), lifecycle = owner.lifecycle) { com.noma4i.medialayer.MediaLayer.open(it) }.blocking()
    val fetchUrl = android.net.Uri.fromFile(original).toString()
    assertTrue(fetchUrl, fetchUrl.startsWith("file:///"))
    val restored = runBlocking { media.limits() }
    try {
      ProcessMediaEnvironment.install(MediaEnvironment(media, null, loader, media.imageStats()))
      runBlocking { media.setLimits(restored.copy(memoryBudget = 1uL)) }

      val refused = runCatching { runBlocking { media.reserveDecode(4096uL) } }.exceptionOrNull()
      assertTrue(refused.toString(), refused is com.noma4i.medialayer.MediaException.Overloaded)
      assertTrue(runBlocking { media.fetchImage(fetchUrl, emptyMap()) }.bytes.contentEquals(pngBytes()))

      Media.failure = null
      val starved = declare("m14-starved")
      runBlocking { starved.prepareCover() }
      val coverFailure = Media.failure
      Media.failure = null
      val fetched = runBlocking { LayerOutgoingRemote.fetch(fetchUrl) {} }
      val fetchFailure = Media.failure
      assertEquals(null, starved.cover.value)
      assertTrue(fetched.toString(), fetched is RemoteResult.Failed)
      val seen = "cover decode failure: $coverFailure, fetch decode failure: $fetchFailure"
      assertTrue(seen, coverFailure is com.noma4i.medialayer.MediaException.Overloaded && fetchFailure is com.noma4i.medialayer.MediaException.Overloaded)

      runBlocking { media.setLimits(restored) }
      Media.failure = null
      val admitted = declare("m14-admitted")
      runBlocking { admitted.prepareCover() }
      assertTrue(admitted.cover.value != null)
      assertEquals(RemoteResult.Complete, runBlocking { LayerOutgoingRemote.fetch(fetchUrl) {} })
      assertEquals(null, Media.failure)
    } finally {
      runCatching { runBlocking { media.setLimits(restored) } }
      Media.failure = null
      ProcessMediaEnvironment.reset()
      media.close()
    }
  }
}
