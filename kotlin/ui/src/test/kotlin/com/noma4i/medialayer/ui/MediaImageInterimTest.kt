package com.noma4i.medialayer.ui

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Color
import android.view.View
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.Canvas
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import coil3.BitmapImage
import coil3.request.allowHardware
import com.noma4i.medialayer.ImageFetchResult
import com.noma4i.medialayer.ImageOrigin
import com.noma4i.medialayer.Kind
import com.noma4i.medialayer.MediaSource
import com.noma4i.medialayer.MediaState
import com.noma4i.medialayer.decodeBlurhash
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CompletableDeferred
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.GraphicsMode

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

  private data class Cached(override val url: String, override val kind: Kind, override val cover: String? = null, override val blurHash: String? = null) : MediaSource {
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

  @Test
  @GraphicsMode(GraphicsMode.Mode.NATIVE)
  fun inv_image_88_sameSizeRemountFirstDraw() {
    val context = ApplicationProvider.getApplicationContext<Context>()
    val layer = RecordingLayer()
    val slots = ExoPlayerSlotFactory(context, startMuted = true).onMainLooper()
    val first = Cached("https://example.test/a.png", Kind.IMAGE, blurHash = "00TI:j")
    val other = Cached("https://example.test/b.png", Kind.IMAGE)
    val requests = AtomicInteger()
    val blurDecodes = AtomicInteger()
    val blurDecoded = CompletableDeferred<Unit>()
    val decodeBlurHash: (String) -> ByteArray = { hash ->
      blurDecodes.incrementAndGet()
      blurDecoded.complete(Unit)
      decodeBlurhash(hash, 32u, 32u, 1f)
    }
    val loader = mediaImageLoader(context, ImageBytes { url, _ ->
      requests.incrementAndGet()
      if (url == first.url) blurDecoded.await()
      ImageFetchResult(solidPng(if (url == first.url) Color.RED else Color.BLUE, size = 100), ImageOrigin.NETWORK)
    }, stats = layer.imageStats()).newBuilder().allowHardware(false).build()
    val looper = shadowOf(android.os.Looper.getMainLooper())
    var page by mutableStateOf(0)
    val draws = mutableListOf<Pair<Int, Int>>()
    val remountStates = mutableListOf<MediaState>()
    var host: View? = null

    rule.setContent {
      val view = LocalView.current
      SideEffect { host = view }
      CompositionLocalProvider(LocalBlurDecoder provides decodeBlurHash) {
        MediaLayerProvider(CompletableDeferred(layer), loader, slots.players) {
          key(page) {
            val mounted = page
            Box(Modifier.size(50.dp).drawWithContent {
              val recording = Bitmap.createBitmap(size.width.toInt(), size.height.toInt(), Bitmap.Config.ARGB_8888)
              val screen = drawContext.canvas
              drawContext.canvas = Canvas(recording.asImageBitmap())
              drawContent()
              drawContext.canvas = screen
              draws += mounted to recording.getPixel(recording.width / 2, recording.height / 2)
              drawContent()
            }) { MediaImage(if (mounted == 1) other else first, Modifier.size(50.dp)) { state -> if (mounted == 2) remountStates += state } }
          }
        }
      }
    }
    fun drawHost() = rule.runOnUiThread {
      val view = host!!
      view.draw(android.graphics.Canvas(Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)))
    }
    fun colorsOf(mounted: Int) = draws.filter { it.first == mounted }.map { it.second }
    fun hex(color: Int?) = color?.let { "#%08X".format(it) } ?: "no draw"
    fun settle(source: MediaSource, readyCount: Int) {
      rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); layer.calls.count { it == "itemState:${source.url}:Ready" } == readyCount }
      rule.waitForIdle()
      drainFfi()
    }

    settle(first, 1)
    drawHost()
    assertEquals("recorder control for settled A", hex(Color.RED), hex(colorsOf(0).last()))
    assertEquals("BlurHash control on the cold mount", 1, blurDecodes.get())
    val keyA = loader.memoryCache!!.keys.single()
    val bitmapA = (loader.memoryCache!![keyA]!!.image as BitmapImage).bitmap
    rule.runOnIdle { page = 1 }
    settle(other, 1)

    assertSame("exact A bitmap resident before remount", bitmapA, (loader.memoryCache!![keyA]?.image as BitmapImage?)?.bitmap)
    val requestsBefore = requests.get()
    val decodesBefore = layer.imageStats().snapshot().decodes

    rule.mainClock.autoAdvance = false
    rule.runOnIdle { page = 2 }
    var frames = 0
    while (colorsOf(2).isEmpty() && frames < 20) {
      rule.mainClock.advanceTimeByFrame()
      frames++
      if (colorsOf(2).isEmpty()) drawHost()
    }
    val firstDraw = colorsOf(2).firstOrNull()
    rule.mainClock.autoAdvance = true
    settle(first, 2)
    drawHost()

    assertEquals("first draw of remounted A", hex(Color.RED), hex(firstDraw))
    assertEquals("settled A", hex(Color.RED), hex(colorsOf(2).last()))
    assertEquals("content never gets the skeleton state", setOf(MediaState.Ready), remountStates.toSet())
    assertEquals("BlurHash is not composed for the resident still", 1, blurDecodes.get())
    assertEquals(requestsBefore, requests.get())
    assertEquals(decodesBefore, layer.imageStats().snapshot().decodes)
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
