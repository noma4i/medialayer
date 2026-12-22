package com.noma4i.medialayer.ui

import android.graphics.SurfaceTexture
import android.view.Surface
import androidx.media3.common.Format
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import androidx.media3.exoplayer.analytics.AnalyticsListener
import androidx.media3.exoplayer.mediacodec.MediaCodecDecoderException
import androidx.media3.exoplayer.mediacodec.MediaCodecInfo
import androidx.media3.exoplayer.mediacodec.MediaCodecRenderer
import androidx.media3.exoplayer.mediacodec.MediaCodecSelector
import androidx.media3.exoplayer.video.MediaCodecVideoDecoderException
import androidx.media3.exoplayer.video.MediaCodecVideoRenderer
import androidx.media3.test.utils.FakeClock
import androidx.media3.test.utils.FakeMediaSource
import com.noma4i.medialayer.NativeFailure
import com.noma4i.medialayer.SettingsStore
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import okhttp3.OkHttpClient
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

private const val AVC = "video/avc"
private const val HW = "c2.hw.avc"
private const val SW = "c2.sw.avc"
private const val DAY_MS = 24L * 60 * 60 * 1000

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
internal class DecoderChoiceTest : ExoPlayerSlotRig() {
  private class CountingStore(private val behind: SettingsStore) : SettingsStore {
    var writes = 0
    override fun read(key: String) = behind.read(key)
    override fun write(key: String, value: String) { writes++; behind.write(key, value) }
    override fun remove(key: String) { writes++; behind.remove(key) }
  }

  private val store by lazy { CountingStore(SharedPreferencesSettings(context, "decoders-${System.nanoTime()}")) }
  private var clock = 1_000_000L
  private var installed = listOf(codecInfo(HW), codecInfo(SW))

  /** A process: its own slot factory, its own [DecoderChoice] on the shared storage, the renderers of production. */
  private fun process(fingerprint: String = "firmware-1") =
    ExoPlayerSlotFactory(context, OkHttpClient(), startMuted = true).onMainLooper().also {
      it.clock = FakeClock(true)
      it.mediaSourceFor = { FakeMediaSource() }
      it.decoders = DecoderChoice(store, fingerprint, { clock }, MediaCodecSelector { _, _, _ -> installed })
      it.bind(events)
      factories.add(it)
    }

  private fun ExoPlayerSlot.loaded(key: String, looping: Boolean = true): ExoPlayerSlot {
    load(key, this@DecoderChoiceTest.route.copy(looping = looping))
    idle()
    return this
  }

  /** The order that the video renderer of this slot's player gets from its selector. */
  private fun ExoPlayerSlot.order(): List<String> {
    val player = player!!
    val renderer = (0 until player.rendererCount).map(player::getRenderer).filterIsInstance<MediaCodecVideoRenderer>().single()
    val field = MediaCodecRenderer::class.java.getDeclaredField("mediaCodecSelector").apply { isAccessible = true }
    return (field.get(renderer) as MediaCodecSelector).getDecoderInfos(AVC, false, false).map { it.name }
  }

  private fun decoding(cause: Throwable?) = PlaybackException("x", cause, PlaybackException.ERROR_CODE_DECODING_FAILED)

  private fun ExoPlayerSlot.fail(decoder: String, times: Int = 1) = repeat(times) {
    loadEvents!!.onPlayerError(decoding(MediaCodecDecoderException(codecException(-1010, 0), codecInfo(decoder))))
  }

  private fun ExoPlayerSlot.render(decoder: String) {
    val time = AnalyticsListener.EventTime(0, Timeline.EMPTY, 0, null, 0, Timeline.EMPTY, 0, null, 0, 0)
    decoderEvents.onVideoDecoderInitialized(time, decoder, 0, 0)
    loadEvents!!.onRenderedFirstFrame()
  }

  /** 2 faults of HW, then SW shows the video and it leaves the slot. */
  private fun ExoPlayerSlot.rescue(key: String) {
    loaded(key).fail(HW, 2)
    render(SW)
    unload()
    idle()
  }

  private fun published(block: () -> Unit): List<NativeFailure> {
    val seen = CopyOnWriteArrayList<NativeFailure>()
    val scope = CoroutineScope(Dispatchers.Unconfined)
    scope.launch(start = CoroutineStart.UNDISPATCHED) { Media.failures.collect { if (it.domain == "MediaCodec") seen.add(it) } }
    try { block() } finally { scope.cancel() }
    return seen
  }

  @Test
  fun inv_decoder_01_the_second_fault_puts_a_decoder_last_for_this_video_in_every_slot() {
    val factory = process()
    val first = factory.trackedSlot(0u).loaded("k")
    assertEquals(listOf(HW, SW), first.order())
    first.fail(HW)
    assertEquals(listOf(HW, SW), first.order())
    first.fail(HW)
    assertEquals(listOf(SW, HW), first.order())

    val second = factory.trackedSlot(1u).loaded("k")
    assertEquals(listOf(SW, HW), second.order())
    second.loaded("other")
    assertEquals(listOf(HW, SW), second.order())
  }

  @Test
  fun inv_decoder_01_when_every_decoder_failed_the_one_with_fewer_faults_goes_first() {
    val slot = process().trackedSlot(0u).loaded("k")
    slot.fail(HW, 2)
    slot.fail(SW, 2)
    assertEquals(listOf(HW, SW), slot.order())
    slot.fail(HW)
    assertEquals(listOf(SW, HW), slot.order())
  }

  @Test
  fun inv_decoder_01_a_single_decoder_keeps_its_place() {
    installed = listOf(codecInfo(HW))
    val slot = process().trackedSlot(0u).loaded("k")
    slot.fail(HW, 2)
    assertEquals(listOf(HW), slot.order())
  }

  @Test
  fun inv_decoder_02_two_rescued_videos_are_remembered_on_the_next_start() {
    val events = published {
      val factory = process()
      factory.trackedSlot(0u).rescue("first")
      assertEquals(listOf(HW, SW), process().trackedSlot(1u).loaded("new").order())

      val ending = factory.trackedSlot(2u).loaded("second", looping = false)
      ending.fail(HW, 2)
      ending.render(SW)
      ending.loadEvents!!.onPlaybackStateChanged(Player.STATE_ENDED)
      assertEquals(listOf(SW, HW), process().trackedSlot(3u).loaded("new").order())
    }

    assertEquals(
      listOf("$AVC: $SW played a video that $HW failed", "$AVC: $SW goes before $HW from now on"),
      events.map { it.message }
    )
    assertNull(Media.failure)
  }

  @Test
  fun inv_decoder_02_a_loop_repeat_counts_a_rescue_once_per_video() {
    val slot = process().trackedSlot(0u).loaded("first")
    slot.fail(HW, 2)
    slot.render(SW)
    repeat(2) { slot.loadEvents!!.onMediaItemTransition(null, Player.MEDIA_ITEM_TRANSITION_REASON_REPEAT) }
    assertEquals(listOf(HW, SW), process().trackedSlot(1u).loaded("new").order())

    slot.loaded("second").fail(HW, 2)
    slot.render(SW)
    slot.loadEvents!!.onMediaItemTransition(null, Player.MEDIA_ITEM_TRANSITION_REASON_REPEAT)
    assertEquals(listOf(SW, HW), process().trackedSlot(2u).loaded("new").order())
  }

  @Test
  fun inv_decoder_02_a_decoder_that_also_failed_the_video_rescues_nothing() {
    val factory = process()
    listOf("first", "second").forEach { key ->
      val slot = factory.trackedSlot(0u).loaded(key)
      slot.fail(HW, 2)
      slot.fail(SW)
      slot.render(SW)
      slot.unload()
      idle()
    }
    assertEquals(listOf(HW, SW), process().trackedSlot(1u).loaded("new").order())
    assertEquals(0, store.writes)
  }

  private fun remembered() {
    val factory = process()
    factory.trackedSlot(0u).rescue("first")
    factory.trackedSlot(1u).rescue("second")
  }

  @Test
  fun inv_decoder_02_a_record_dies_with_another_firmware_or_after_30_days() {
    remembered()
    clock += 30 * DAY_MS - 1
    assertEquals(listOf(SW, HW), process().trackedSlot(2u).loaded("new").order())

    clock += 1
    assertEquals(listOf(HW, SW), process().trackedSlot(3u).loaded("new").order())
    assertNull(store.read(AVC))

    remembered()
    assertEquals(listOf(HW, SW), process("firmware-2").trackedSlot(4u).loaded("new").order())
    assertNull(store.read(AVC))
  }

  @Test
  fun inv_decoder_02_two_faults_of_the_learned_decoder_remove_the_record() {
    remembered()
    val factory = process()
    val slot = factory.trackedSlot(2u).loaded("third")
    slot.fail(SW)
    assertEquals(listOf(SW, HW), factory.trackedSlot(3u).loaded("new").order())
    slot.fail(SW)

    assertNull(store.read(AVC))
    assertEquals(listOf(HW, SW), slot.order())
    assertEquals(listOf(HW, SW), factory.trackedSlot(4u).loaded("new").order())
  }

  @Test
  fun inv_decoder_03_only_a_decode_fault_of_the_decoder_itself_counts() {
    val dead = Surface(SurfaceTexture(0)).also { it.release() }
    val fatal = codecException(-1010, 0)
    val info: MediaCodecInfo = codecInfo(HW)
    val named = MediaCodecDecoderException(fatal, info)
    val format = Format.Builder().setSampleMimeType(AVC).build()
    val notFaults = mapOf(
      "reclaimed" to PlaybackException("x", named, PlaybackException.ERROR_CODE_DECODING_RESOURCES_RECLAIMED),
      "transient" to decoding(MediaCodecDecoderException(codecException(-1010, 1), info)),
      "insufficient resource" to decoding(MediaCodecDecoderException(codecException(android.media.MediaCodec.CodecException.ERROR_INSUFFICIENT_RESOURCE, 0), info)),
      "invalid surface" to decoding(MediaCodecVideoDecoderException(fatal, info, dead)),
      "decoder init" to PlaybackException("x", MediaCodecRenderer.DecoderInitializationException(format, fatal, false, info), PlaybackException.ERROR_CODE_DECODER_INIT_FAILED),
    )
    val factory = process()

    notFaults.entries.forEachIndexed { index, (name, error) ->
      val slot = factory.trackedSlot(index.toUInt()).loaded(name)
      repeat(2) { slot.loadEvents!!.onPlayerError(error) }
      assertEquals(name, listOf(HW, SW), slot.order())
    }
  }

  @Test
  fun inv_decoder_03_playback_without_faults_writes_nothing() {
    val slot = process().trackedSlot(0u).loaded("k", looping = false)
    assertEquals(listOf(HW, SW), slot.order())
    slot.render(HW)
    slot.loadEvents!!.onPlaybackStateChanged(Player.STATE_ENDED)
    slot.unload()
    idle()

    assertEquals(0, store.writes)
    assertTrue(store.read(AVC) == null)
  }
}
