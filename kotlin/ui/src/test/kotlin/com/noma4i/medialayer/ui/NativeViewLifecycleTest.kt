package com.noma4i.medialayer.ui

import kotlinx.coroutines.CompletableDeferred
import android.content.Context
import android.os.Looper
import android.view.TextureView
import android.view.ViewGroup
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.unit.dp
import androidx.core.view.descendants
import androidx.lifecycle.Lifecycle
import androidx.media3.common.Player
import androidx.media3.test.utils.FakeMediaSource
import androidx.media3.test.utils.FakeClock
import androidx.test.core.app.ApplicationProvider
import com.noma4i.medialayer.Kind
import com.noma4i.medialayer.MediaSource
import com.noma4i.medialayer.PlaybackRoute
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@androidx.compose.runtime.Composable
private fun keyedProvider(opened: kotlinx.coroutines.Deferred<com.noma4i.medialayer.MediaLayer>, imageLoader: coil3.ImageLoader, players: SlotPlayers, content: @androidx.compose.runtime.Composable () -> Unit) =
  androidx.compose.runtime.CompositionLocalProvider(LocalSourceKey provides { it.url }) { MediaLayerProvider(opened, imageLoader, players, content) }

private data class LifecycleSource(override val url: String, override val kind: Kind) : MediaSource {
  override val headers: Map<String, String> get() = emptyMap()
}

@androidx.compose.runtime.Composable
private fun RemainingSeconds(url: String, duration: Double, values: MutableList<Int>) {
  val seconds by rememberVideoRemainingSeconds(LifecycleSource(url, Kind.VIDEO), duration)
  val value = seconds
  androidx.compose.runtime.SideEffect { values.add(value) }
}

@RunWith(MediaLayerTestRunner::class)
class NativeViewLifecycleTest {
  @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
  private val context = ApplicationProvider.getApplicationContext<Context>()
  private val layer = RecordingLayer()
  private val counters = VideoOutputCounters()
  private val factory = ExoPlayerSlotFactory(context, startMuted = true, videoOutputCounters = counters).onMainLooper().also {
    it.mediaSourceFor = { FakeMediaSource() }
    it.bind(layer.playerEvents())
  }
  private val loader = mediaImageLoader(context, ImageBytes { _, _ -> com.noma4i.medialayer.ImageFetchResult(pngBytes(), com.noma4i.medialayer.ImageOrigin.NETWORK) })
  private val looper = shadowOf(Looper.getMainLooper())

  @Test
  @Config(sdk = [30, 31, 33, 34])
  fun inv_output_05_texture_requires_a_player_to_create_its_view() {
    val events = layer.playerEvents() as RecordingEvents
    val root = rule.activity.findViewById<ViewGroup>(android.R.id.content)
    rule.setContent {
      keyedProvider(CompletableDeferred(layer), loader, factory.players) {
        MediaVideo(LifecycleSource("first", Kind.VIDEO), modifier = Modifier.size(80.dp))
      }
    }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); events.calls.any { it.startsWith("attach:first:") } }
    rule.runOnIdle { assertEquals(0, root.descendants.count { it is TextureView }) }
    val token = events.calls.last { it.startsWith("attach:first:") }.substringAfterLast(':').toULong()
    val slot = factory.createSlot(0u)
    slot.load("first", PlaybackRoute("file:///bundle/first.mp4", emptyMap(), null, false, false))
    slot.play()
    slot.attach(token)
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); counters.snapshot()["setVideoTextureView"] == 1L }
    rule.runOnIdle { assertEquals(1, root.descendants.count { it is TextureView }) }
  }

  @Test
  fun inv_output_01_video_always_renders_through_texture_views_at_any_alpha_and_page_count() {
    val alphas = listOf(1f, 0.5f, 0f)
    val events = layer.playerEvents() as RecordingEvents
    val root = rule.activity.findViewById<ViewGroup>(android.R.id.content)
    val slots = alphas.indices.map { factory.createSlot(it.toUInt()) }
    rule.setContent {
      keyedProvider(CompletableDeferred(layer), loader, factory.players) {
        Column {
          alphas.forEachIndexed { index, alpha ->
            MediaVideo(LifecycleSource("page$index", Kind.VIDEO), alpha = alpha, modifier = Modifier.size(40.dp))
          }
        }
      }
    }
    alphas.indices.forEach { index ->
      val key = "page$index"
      rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); events.calls.any { it.startsWith("attach:$key:") } }
      val token = events.calls.last { it.startsWith("attach:$key:") }.substringAfterLast(':').toULong()
      slots[index].load(key, PlaybackRoute("file:///bundle/$index.mp4", emptyMap(), null, false, false))
      slots[index].play()
      slots[index].attach(token)
    }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); counters.snapshot()["setVideoTextureView"] == alphas.size.toLong() }
    rule.runOnIdle {
      assertEquals(alphas.size, root.descendants.count { it is TextureView })
      assertEquals(0, root.descendants.count { it is android.view.SurfaceView })
    }
  }

  @Test
  fun inv_output_08_direct_video_renders_through_a_surface_view_and_composited_stays_texture() {
    val events = layer.playerEvents() as RecordingEvents
    val root = rule.activity.findViewById<ViewGroup>(android.R.id.content)
    val slots = (0..1).map { factory.createSlot(it.toUInt()) }
    rule.setContent {
      keyedProvider(CompletableDeferred(layer), loader, factory.players) {
        Column {
          MediaVideo(LifecycleSource("direct", Kind.VIDEO), output = VideoOutputMode.Direct, alpha = 0.5f, cornerRadius = 8.dp, modifier = Modifier.size(40.dp))
          MediaVideo(LifecycleSource("default", Kind.VIDEO), modifier = Modifier.size(40.dp))
        }
      }
    }
    listOf("direct", "default").forEachIndexed { index, key ->
      rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); events.calls.any { it.startsWith("attach:$key:") } }
      val token = events.calls.last { it.startsWith("attach:$key:") }.substringAfterLast(':').toULong()
      slots[index].load(key, PlaybackRoute("file:///bundle/$index.mp4", emptyMap(), null, false, false))
      slots[index].play()
      slots[index].attach(token)
    }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); counters.snapshot()["setVideoSurfaceView"] == 1L && counters.snapshot()["setVideoTextureView"] == 1L }
    rule.runOnIdle {
      assertEquals(1L, counters.snapshot()["setVideoSurfaceView"])
      assertEquals(1L, counters.snapshot()["setVideoTextureView"])
      assertEquals(1, root.descendants.count { it is android.view.SurfaceView })
      assertEquals(1, root.descendants.count { it is TextureView })
    }
  }

  @Test
  fun inv_native_06_ten_page_changes_do_not_rebind_a_stable_player() {
    var page by mutableStateOf(0)
    var muted by mutableStateOf(false)
    val slots = (0..2).map { factory.createSlot(it.toUInt()) }
    val events = layer.playerEvents() as RecordingEvents
    rule.setContent {
      keyedProvider(CompletableDeferred(layer), loader, factory.players) {
        MediaVideo(LifecycleSource("video$page", Kind.VIDEO), muted = muted, modifier = Modifier.size(80.dp))
      }
    }
    for (next in 0..10) {
      if (next > 0) {
        slots[(next - 1) % 3].detach()
        slots[(next - 1) % 3].pause()
      }
      rule.runOnIdle { page = next }
      val key = "video$next"
      rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); events.calls.any { it.startsWith("attach:$key:") } }
      val token = events.calls.last { it.startsWith("attach:$key:") }.substringAfterLast(':').toULong()
      val slot = slots[next % 3]
      slot.load(key, PlaybackRoute("file:///bundle/$next.mp4", emptyMap(), null, false, false))
      slot.play()
      slot.attach(token)
      rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); counters.snapshot()["setVideoTextureView"] == (next + 1).toLong() }
      val before = counters.snapshot()
      rule.runOnIdle { muted = !muted }
      rule.waitForIdle()
      assertEquals(before, counters.snapshot())
      assertEquals(1L, counters.snapshot()["liveTextures"])
    }
    val counts = counters.snapshot()
    println("video-output $counts")
    assertEquals(3L, counts["create"])
    assertEquals(3L, counts["prepare"])
    assertEquals(11L, counts["attach"])
    assertEquals(null, counts["repeatAttach"])
    assertEquals(11L, counts["setVideoTextureView"])
  }

  @After
  fun release() {
    rule.activityRule.scenario.moveToState(Lifecycle.State.DESTROYED)
    factory.release()
    loader.shutdown()
    looper.idle()
  }

  @Test
  fun inv_idle_05_paused_video_does_not_repeat_progress_and_seek_resumes_it() {
    var reports = 0
    val slot = factory.createSlot(0u)
    slot.load("first", PlaybackRoute("https://o.test/a.mp4", emptyMap(), null, false, false))
    slot.play()
    rule.setContent {
      keyedProvider(CompletableDeferred(layer), loader, factory.players) {
        Column {
          repeat(2) { MediaVideo(LifecycleSource("first", Kind.VIDEO), modifier = Modifier.size(80.dp), onProgress = { reports++ }) }
        }
      }
    }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); reports >= 2 }
    slot.pause()
    looper.idle()
    rule.waitForIdle()
    val paused = reports
    val samples = PlayerProgress.sampleCount
    assertEquals(1, PlayerProgress.producerCount)
    rule.mainClock.advanceTimeBy(500)
    looper.idleFor(java.time.Duration.ofMillis(500))
    assertEquals(paused, reports)
    assertEquals(samples, PlayerProgress.sampleCount)
    slot.seek(200uL)
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); reports > paused }
  }

  @Test
  fun inv_playhead_17_remainingSeconds() {
    val clock = FakeClock(0)
    factory.clock = clock
    val slot = factory.createSlot(0u)
    val other = factory.createSlot(1u)
    var url by mutableStateOf("first")
    var duration by mutableStateOf(100.0)
    var shown by mutableStateOf(true)
    val first = mutableListOf<Int>()
    val second = mutableListOf<Int>()
    val invalid = mutableListOf<Int>()
    var fraction = -1.0
    rule.setContent {
      listOf(38.9, -1.0, Double.NaN, Double.POSITIVE_INFINITY, 1e12).forEach {
        val seconds by rememberVideoRemainingSeconds(LifecycleSource("first", Kind.VIDEO), it)
        androidx.compose.runtime.SideEffect { if (invalid.size < 5) invalid.add(seconds) }
      }
      keyedProvider(CompletableDeferred(layer), loader, factory.players) {
        MediaVideo(LifecycleSource("first", Kind.VIDEO), modifier = Modifier.size(80.dp), onProgress = { fraction = it })
        if (shown) {
          RemainingSeconds(url, duration, first)
          RemainingSeconds(url, duration, second)
        }
      }
    }
    fun play(until: () -> Boolean) = rule.waitUntil(COMPOSE_WAIT_MS) { clock.advanceTime(50); looper.idleFor(java.time.Duration.ofMillis(100)); until() }
    fun shows(value: Int) = play { first.lastOrNull() == value && second.lastOrNull() == value }
    fun seek(on: ExoPlayerSlot, positionMs: ULong) { on.seek(positionMs); looper.idle() }

    shows(100)
    assertEquals(listOf(38, 0, 0, 0, Int.MAX_VALUE), invalid)

    slot.load("first", PlaybackRoute("https://o.test/a.mp4", emptyMap(), null, false, false))
    slot.play()
    play { slot.sample().durationMs == 10_000uL && fraction > 0.0 }
    slot.pause()
    seek(slot, 2450uL)
    shows(75)
    assertEquals(1, PlayerProgress.producerCount)

    val published = first.toList()
    seek(slot, 2410uL)
    play { fraction == 0.241 }
    assertEquals("the same second was published again", published, first)
    seek(slot, 7500uL)
    shows(25)
    seek(slot, 2500uL)
    shows(75)
    repeat(20) { clock.advanceTime(50); looper.idleFor(java.time.Duration.ofMillis(100)) }
    rule.waitForIdle()
    assertEquals("a paused video kept counting", 75, first.last())

    slot.setRate(2f)
    slot.play()
    play { first.last() < 70 && slot.player!!.playbackParameters.speed == 2f }
    slot.pause()
    looper.idle()
    rule.waitForIdle()
    assertEquals("the video did not pause", false, slot.player!!.playWhenReady)
    val pausedAt = fraction
    val left = (100.0 * (1.0 - pausedAt)).toInt()
    println("playhead-pause first=${first.last()} second=${second.last()} fraction=$pausedAt positionMs=${slot.player!!.currentPosition}")
    assertEquals(left, first.last())
    assertEquals(left, second.last())
    assertTrue("no report after the seek to 0.25: $pausedAt", pausedAt > 0.25)
    val samples = PlayerProgress.sampleCount
    repeat(20) { clock.advanceTime(50); looper.idleFor(java.time.Duration.ofMillis(100)) }
    rule.waitForIdle()
    assertEquals(samples, PlayerProgress.sampleCount)
    assertEquals(pausedAt, fraction, 0.0)
    assertEquals(left, first.last())
    assertEquals(left, second.last())

    slot.play()
    play { slot.player!!.playbackState == Player.STATE_ENDED }
    shows(0)
    slot.pause()
    seek(slot, 0uL)
    shows(100)

    seek(slot, 2500uL)
    shows(75)
    rule.runOnIdle { duration = 40.0 }
    shows(30)

    rule.runOnIdle { url = "second" }
    shows(40)
    seek(slot, 5000uL)
    play { fraction == 0.5 }
    assertEquals("the old source still drives the label", 40, first.last())
    other.load("second", PlaybackRoute("https://o.test/b.mp4", emptyMap(), null, false, false))
    other.play()
    play { other.sample().durationMs == 10_000uL }
    other.pause()
    seek(other, 7500uL)
    shows(10)
    assertEquals(2, PlayerProgress.producerCount)
    other.unload()
    shows(40)
    assertEquals(1, PlayerProgress.producerCount)

    rule.runOnIdle { url = "first" }
    shows(20)
    rule.runOnIdle { shown = false }
    rule.waitForIdle()
    val disposed = first.toList()
    seek(slot, 7500uL)
    play { fraction == 0.75 }
    assertEquals(disposed, first)
    assertEquals("the countdown kept its own producer", 1, PlayerProgress.producerCount)
  }

  @Test
  fun inv_native_04_the_playing_owner_hands_the_view_back_when_it_leaves() {
    var newer by mutableStateOf(false)
    val events = layer.playerEvents() as RecordingEvents
    rule.setContent {
      keyedProvider(CompletableDeferred(layer), loader, factory.players) {
        Column {
          MediaVideo(LifecycleSource("first", Kind.VIDEO), modifier = Modifier.size(80.dp))
          if (newer) MediaVideo(LifecycleSource("first", Kind.VIDEO), modifier = Modifier.size(80.dp))
        }
      }
    }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); events.calls.any { it.startsWith("attach:first:") } }
    val first = events.calls.last { it.startsWith("attach:first:") }
    rule.runOnIdle { newer = true }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); events.calls.count { it.startsWith("attach:first:") } == 2 && factory.players.liveViews == 2 }
    val second = events.calls.last { it.startsWith("attach:first:") }
    assertNotEquals(first, second)
    rule.runOnIdle { newer = false }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); factory.players.liveViews == 1 && layer.calls.contains("release:first") }
    assertEquals(1, layer.calls.count { it == "release:first" })
    assertEquals(2, events.calls.count { it.startsWith("attach:first:") })
  }

  @Test
  fun inv_native_02_video_defaults_to_playing() {
    rule.setContent {
      keyedProvider(CompletableDeferred(layer), loader, factory.players) {
        MediaVideo(LifecycleSource("first", Kind.VIDEO), modifier = Modifier.size(80.dp))
      }
    }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); layer.calls.contains("playing:first:true") }
    assertTrue(layer.calls.contains("playing:first:true"))
  }

  @Test
  fun inv_native_03_video_url_replacement_releases_claim_and_attachment() {
    var url by mutableStateOf("first")
    rule.setContent {
      keyedProvider(CompletableDeferred(layer), loader, factory.players) {
        MediaVideo(LifecycleSource(url, Kind.VIDEO), modifier = Modifier.size(80.dp))
      }
    }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); layer.calls.contains("visible:first:true") }
    rule.runOnIdle { url = "second" }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); layer.calls.contains("visible:second:true") }
    val events = layer.playerEvents() as RecordingEvents
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); layer.calls.contains("release:first") && events.calls.any { it.startsWith("attach:second:") } }
    assertTrue(layer.calls.contains("visible:first:false"))
  }

  @Test
  fun inv_native_03_audio_url_replacement_replaces_playback_and_claim() {
    var url by mutableStateOf("first")
    var control: AudioControl? = null
    rule.setContent {
      keyedProvider(CompletableDeferred(layer), loader, factory.players) {
        MediaAudio(LifecycleSource(url, Kind.AUDIO)) { control = it; Box(Modifier.size(80.dp)) }
      }
    }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); layer.calls.contains("visible:first:true") }
    val previous = control
    rule.runOnIdle { url = "second" }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); layer.calls.contains("visible:second:true") }
    assertNotSame(previous, control)
    assertTrue(layer.calls.contains("visible:first:false"))
  }

  @Test
  fun inv_native_05_audio_progress_stops_in_background_and_resumes() {
    val clock = FakeClock(0)
    factory.clock = clock
    val slot = factory.createSlot(0u)
    slot.load("first", PlaybackRoute("https://o.test/audio", emptyMap(), null, false, false))
    slot.play()
    var control: AudioControl? = null
    var offset by mutableStateOf(0.dp)
    rule.setContent {
      keyedProvider(CompletableDeferred(layer), loader, factory.players) {
        Box(Modifier.offset(y = offset)) {
          MediaAudio(LifecycleSource("first", Kind.AUDIO)) { control = it; Box(Modifier.size(80.dp)) }
        }
      }
    }
    rule.waitUntil(COMPOSE_WAIT_MS) { clock.advanceTime(50); looper.idle(); slot.player?.isPlaying == true && control != null }
    rule.runOnIdle { control!!.play() }
    clock.advanceTime(1000)
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idleFor(java.time.Duration.ofMillis(100)); control!!.progress > 0 }
    rule.activityRule.scenario.moveToState(Lifecycle.State.CREATED)
    rule.waitForIdle()
    val background = control!!.progress
    clock.advanceTime(1000)
    looper.idleFor(java.time.Duration.ofMillis(1000))
    assertEquals(background, control!!.progress)
    rule.activityRule.scenario.moveToState(Lifecycle.State.RESUMED)
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idleFor(java.time.Duration.ofMillis(100)); control!!.progress > background }
    rule.runOnIdle { offset = 10000.dp }
    rule.waitForIdle()
    val offscreen = control!!.progress
    clock.advanceTime(1000)
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idleFor(java.time.Duration.ofMillis(100)); control!!.progress > offscreen }
  }

  @Test
  fun inv_audio_02_progress_seek_and_ended_ignore_the_host_frame() {
    val clock = FakeClock(0)
    factory.clock = clock
    val slot = factory.createSlot(0u)
    slot.load("first", PlaybackRoute("https://o.test/audio", emptyMap(), null, false, false))
    slot.play()
    var control: AudioControl? = null
    rule.setContent {
      keyedProvider(CompletableDeferred(layer), loader, factory.players) {
        MediaAudio(LifecycleSource("first", Kind.AUDIO)) { control = it; Box(Modifier.size(0.dp)) }
      }
    }
    rule.waitUntil(COMPOSE_WAIT_MS) { clock.advanceTime(50); looper.idle(); slot.player?.isPlaying == true && control != null }
    rule.runOnIdle { control!!.play() }
    clock.advanceTime(1000)
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idleFor(java.time.Duration.ofMillis(100)); control!!.progress > 0 }
    rule.runOnIdle { control!!.seek(0.5f) }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); layer.calls.contains("seek:first:0.5") }
    layer.emit("first", com.noma4i.medialayer.MediaState.Ended)
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); !control!!.isPlaying }
    assertEquals(com.noma4i.medialayer.MediaState.Ended, control!!.state)
  }

  @Test
  fun inv_audio_01_only_the_ended_state_of_the_core_stops_the_audio() {
    val clock = FakeClock(0)
    factory.clock = clock
    val slot = factory.createSlot(0u)
    slot.load("first", PlaybackRoute("https://o.test/audio", emptyMap(), null, false, false))
    slot.play()
    var control: AudioControl? = null
    rule.setContent {
      keyedProvider(CompletableDeferred(layer), loader, factory.players) {
        MediaAudio(LifecycleSource("first", Kind.AUDIO)) { control = it; Box(Modifier.size(80.dp)) }
      }
    }
    rule.waitUntil(COMPOSE_WAIT_MS) { clock.advanceTime(50); looper.idle(); slot.player?.isPlaying == true && control != null }
    rule.runOnIdle { control!!.play() }

    rule.waitUntil(30000) { clock.advanceTime(1000); looper.idle(); slot.player!!.playbackState == androidx.media3.common.Player.STATE_ENDED }
    rule.waitForIdle()

    assertEquals(androidx.media3.common.Player.STATE_ENDED, slot.player!!.playbackState)
    assertTrue("the player ended and stopped the control without the core", control!!.isPlaying)
    layer.emit("first", com.noma4i.medialayer.MediaState.Ended)
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); !control!!.isPlaying }
  }

  @Test
  fun inv_audio_08_every_core_end_rewinds_the_place_and_reports_once() {
    var control: AudioControl? = null
    var ends = 0
    rule.setContent {
      keyedProvider(CompletableDeferred(layer), loader, factory.players) {
        MediaAudio(LifecycleSource("first", Kind.AUDIO), playing = true, onEnd = { ends++ }) { control = it; Box(Modifier.size(80.dp)) }
      }
    }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); control != null }

    layer.emit("first", com.noma4i.medialayer.MediaState.Ended)
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); ends == 1 }
    layer.emit("first", com.noma4i.medialayer.MediaState.Ended)
    layer.emit("first", com.noma4i.medialayer.MediaState.Ready)
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); control!!.state == com.noma4i.medialayer.MediaState.Ready }
    layer.emit("first", com.noma4i.medialayer.MediaState.Ended)
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); ends == 2 }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); layer.calls.count { it == "seek:first:0.0" } == 2 }

    assertEquals(2, ends)
    assertTrue(!control!!.isPlaying && control!!.progress == 0f)
  }

  @Test
  fun inv_native_05_video_progress_stops_when_inactive_and_resumes() {
    val clock = FakeClock(0)
    factory.clock = clock
    val slot = factory.createSlot(0u)
    slot.load("first", PlaybackRoute("https://o.test/video", emptyMap(), null, false, true))
    slot.play()
    var offset by mutableStateOf(0.dp)
    var reports = 0
    rule.setContent {
      keyedProvider(CompletableDeferred(layer), loader, factory.players) {
        MediaVideo(LifecycleSource("first", Kind.VIDEO), modifier = Modifier.offset(y = offset).size(80.dp), onProgress = { reports++ })
      }
    }
    rule.waitUntil(COMPOSE_WAIT_MS) { clock.advanceTime(50); looper.idle(); slot.sample().durationMs != null && reports >= 2 }
    rule.activityRule.scenario.moveToState(Lifecycle.State.CREATED)
    rule.waitForIdle()
    val background = reports
    repeat(20) { rule.mainClock.advanceTimeBy(25); looper.idle() }
    assertEquals(background, reports)
    rule.activityRule.scenario.moveToState(Lifecycle.State.RESUMED)
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); reports > background }
    rule.runOnIdle { offset = 10000.dp }
    rule.waitForIdle()
    val offscreen = reports
    repeat(20) { rule.mainClock.advanceTimeBy(25); looper.idle() }
    assertEquals(offscreen, reports)
    rule.runOnIdle { offset = 0.dp }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); reports > offscreen }
  }

  // mutation: drop the TextureView when the slot leaves a view that is still composed (ViewHandle.show(null) removes
  // ContentFrame) -> the outgoing feed video goes plain black while it still slides out (Samsung A16, Android 2026-11-12,
  // feed-jank report-step2 "Outgoing video black frames"), or keep it after the page changes source (stale frame on B)
  @Test
  fun inv_output_06_aVideoKeepsItsLastFrameUntilItsPageChangesWhenItsPlayerLeaves() {
    var url by mutableStateOf("outgoing")
    val events = layer.playerEvents() as RecordingEvents
    val root = rule.activity.findViewById<ViewGroup>(android.R.id.content)
    rule.setContent {
      keyedProvider(CompletableDeferred(layer), loader, factory.players) {
        MediaVideo(LifecycleSource(url, Kind.VIDEO), modifier = Modifier.size(80.dp))
      }
    }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); events.calls.any { it.startsWith("attach:outgoing:") } }
    val token = events.calls.last { it.startsWith("attach:outgoing:") }.substringAfterLast(':').toULong()
    val slot = factory.createSlot(0u)
    slot.load("outgoing", PlaybackRoute("file:///bundle/outgoing.mp4", emptyMap(), null, false, false))
    slot.play()
    slot.attach(token)
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); counters.snapshot()["setVideoTextureView"] == 1L }
    val shown = rule.runOnIdle { root.descendants.filterIsInstance<TextureView>().single() }

    slot.detach()
    looper.idle()
    rule.waitForIdle()
    rule.runOnIdle {
      val kept = root.descendants.filterIsInstance<TextureView>().toList()
      assertEquals("the page lost its video surface while still on screen", listOf(shown), kept)
      assertTrue("the kept surface left the window", shown.isAttachedToWindow)
    }

    rule.runOnIdle { url = "next" }
    rule.waitForIdle()
    rule.runOnIdle { assertEquals("the old frame stayed on the next source", 0, root.descendants.count { it === shown }) }
  }
}
