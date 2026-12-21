package com.noma4i.medialayer.ui

import android.content.Context
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import coil3.request.allowHardware
import com.noma4i.medialayer.ImageFetchResult
import com.noma4i.medialayer.ImageOrigin
import com.noma4i.medialayer.Kind
import com.noma4i.medialayer.MediaSource
import com.noma4i.medialayer.MediaState
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CompletableDeferred
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf

@RunWith(MediaLayerTestRunner::class)
class MediaImageInterimTest {
  @get:Rule val rule = createComposeRule()

  @Test
  fun inv_image_88_evictedLargestUsesSmallerCachedDecode() = checkInterim(evictLargest = true)

  @Test
  fun inv_image_88_interimMakesContentReady() = checkInterim(evictLargest = false)

  private fun checkInterim(evictLargest: Boolean) {
    val context = ApplicationProvider.getApplicationContext<Context>()
    val layer = RecordingLayer()
    val slots = ExoPlayerSlotFactory(context, startMuted = true).onMainLooper()
    val source = object : MediaSource {
      override val url = "https://example.test/image.png"
      override val kind = Kind.IMAGE
      override val headers = emptyMap<String, String>()
    }
    val gate = CompletableDeferred<Unit>()
    val requests = AtomicInteger()
    val loader = mediaImageLoader(context, ImageBytes { _, _ ->
      if (requests.incrementAndGet() > if (evictLargest) 2 else 1) gate.await()
      ImageFetchResult(pngBytes(100, 100), ImageOrigin.NETWORK)
    }, stats = layer.imageStats()).newBuilder().allowHardware(false).build()
    val looper = shadowOf(android.os.Looper.getMainLooper())
    var side by mutableStateOf(20)
    rule.setContent {
      MediaLayerProvider(CompletableDeferred(layer), loader, slots.players) {
        key(side) {
          Box(Modifier.size(1.dp).testTag("probe$side"))
          MediaImage(source, Modifier.size(side.dp)) { state ->
            if (state != MediaState.Ready) Box(Modifier.testTag("skeleton"))
          }
        }
      }
    }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); layer.calls.count { it == "itemState:${source.url}:Ready" } == 1 }
    if (evictLargest) {
      val smallKeys = loader.memoryCache!!.keys.toSet()
      rule.runOnIdle { side = 80 }
      rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); layer.calls.count { it == "itemState:${source.url}:Ready" } == 2 }
      val largeKey = (loader.memoryCache!!.keys - smallKeys).single()
      loader.memoryCache!!.remove(largeKey)
    }
    rule.mainClock.autoAdvance = false
    rule.runOnIdle { side = 50 }
    firstFrameOfNewImage()
    rule.onAllNodesWithTag(INTERIM_TAG, useUnmergedTree = true).assertCountEquals(1)
    if (!evictLargest) rule.onAllNodesWithTag("skeleton", useUnmergedTree = true).assertCountEquals(0)
    gate.complete(Unit)
    rule.mainClock.autoAdvance = true
  }

  @Test
  fun inv_image_88_cachedPixelsShowUntilTheNewSizeIsDecoded() {
    val context = ApplicationProvider.getApplicationContext<Context>()
    val layer = RecordingLayer()
    val slots = ExoPlayerSlotFactory(context, startMuted = true).onMainLooper()
    val source = object : MediaSource {
      override val url = "https://example.test/image.png"
      override val kind = Kind.IMAGE
      override val headers = emptyMap<String, String>()
    }
    val gate = CompletableDeferred<Unit>()
    val requests = AtomicInteger()
    val loader = mediaImageLoader(context, ImageBytes { _, _ ->
      if (requests.incrementAndGet() > 1) gate.await()
      ImageFetchResult(pngBytes(100, 100), ImageOrigin.NETWORK)
    }, stats = layer.imageStats()).newBuilder().allowHardware(false).build()
    val looper = shadowOf(android.os.Looper.getMainLooper())
    var side by mutableStateOf(20)

    rule.setContent {
      MediaLayerProvider(CompletableDeferred(layer), loader, slots.players) {
        key(side) { Box(Modifier.size(1.dp).testTag("probe$side")); MediaImage(source, Modifier.size(side.dp)) }
      }
    }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); layer.calls.count { it == "itemState:${source.url}:Ready" } == 1 }
    drainFfi()
    val decodes = layer.imageStats().snapshot().decodes
    assertEquals(1uL, decodes)

    rule.mainClock.autoAdvance = false
    rule.runOnIdle { side = 50 }
    firstFrameOfNewImage()
    rule.onAllNodesWithTag(INTERIM_TAG, useUnmergedTree = true).assertCountEquals(1)
    assertEquals(decodes, layer.imageStats().snapshot().decodes)

    gate.complete(Unit)
    rule.mainClock.autoAdvance = true
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); layer.calls.count { it == "itemState:${source.url}:Ready" } == 2 }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); rule.onAllNodesWithTag(INTERIM_TAG, useUnmergedTree = true).fetchSemanticsNodes().isEmpty() }
    rule.onAllNodesWithTag(INTERIM_TAG, useUnmergedTree = true).assertCountEquals(0)
    drainFfi()
    assertEquals(decodes + 1uL, layer.imageStats().snapshot().decodes)
  }

  private data class Cached(override val url: String, override val kind: Kind, override val cover: String? = null) : MediaSource {
    override val headers = emptyMap<String, String>()
  }

  @Test
  fun inv_image_88_aCachedPreviewDrawsInTheFirstFrameBeforeThePlaceIsVisible() = firstFrameDraws(video = false)

  @Test
  fun inv_image_88_aCachedVideoCoverDrawsInTheFirstFrame() = firstFrameDraws(video = true)

  private fun firstFrameDraws(video: Boolean) {
    val context = ApplicationProvider.getApplicationContext<Context>()
    val layer = RecordingLayer()
    val slots = ExoPlayerSlotFactory(context, startMuted = true).onMainLooper()
    val cached = Cached("https://example.test/cached.png", Kind.IMAGE)
    val gate = CompletableDeferred<Unit>()
    val loader = mediaImageLoader(context, ImageBytes { url, _ ->
      if (!url.endsWith("cached.png")) gate.await()
      ImageFetchResult(pngBytes(100, 100), ImageOrigin.NETWORK)
    }, stats = layer.imageStats()).newBuilder().allowHardware(false).build()
    val looper = shadowOf(android.os.Looper.getMainLooper())
    var page by mutableStateOf(0)
    rule.setContent {
      MediaLayerProvider(CompletableDeferred(layer), loader, slots.players) {
        if (page == 0) {
          MediaImage(cached, Modifier.size(20.dp))
        } else {
          Box(Modifier.size(1.dp).testTag("probe50"))
          if (video) MediaVideo(Cached("https://example.test/v.mp4", Kind.VIDEO, cached.url), modifier = Modifier.size(50.dp))
          else MediaImage(Cached("https://example.test/full.png", Kind.IMAGE), Modifier.size(50.dp), preview = cached)
        }
      }
    }
    rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); layer.calls.count { it == "itemState:${cached.url}:Ready" } == 1 }
    rule.mainClock.autoAdvance = false
    rule.runOnIdle { page = 1 }
    firstFrameOfNewImage()
    rule.onAllNodesWithTag(INTERIM_TAG, useUnmergedTree = true).assertCountEquals(1)
    gate.complete(Unit)
    rule.mainClock.autoAdvance = true
  }

  /** Steps frames one by one until the frame that first composes the new MediaImage (the probe next to it appears in that frame), so the check reads that exact frame. */
  private fun firstFrameOfNewImage() {
    repeat(20) {
      rule.mainClock.advanceTimeByFrame()
      if (rule.onAllNodesWithTag("probe50", useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()) return
    }
    throw AssertionError("the new MediaImage never composed")
  }
}
