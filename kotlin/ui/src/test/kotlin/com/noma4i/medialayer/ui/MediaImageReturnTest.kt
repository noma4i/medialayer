package com.noma4i.medialayer.ui

import android.content.Context
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.test.core.app.ApplicationProvider
import coil3.request.allowHardware
import com.noma4i.medialayer.Kind
import com.noma4i.medialayer.MediaException
import com.noma4i.medialayer.MediaSource
import com.noma4i.medialayer.MediaState
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf

private data class ReturningPhoto(override val url: String) : MediaSource {
  override val kind: Kind get() = Kind.IMAGE
  override val headers: Map<String, String> get() = emptyMap()
}

@RunWith(MediaLayerTestRunner::class)
class MediaImageReturnTest {
  @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

  private val context = ApplicationProvider.getApplicationContext<Context>()
  private val layer = RecordingLayer()
  private val slots = ExoPlayerSlotFactory(context, startMuted = true).onMainLooper()
  private val looper = shadowOf(android.os.Looper.getMainLooper())
  private val photo = ReturningPhoto("file:///cache/returning.png")
  private val fetches = AtomicInteger()
  private var failures = 1
  private var offset by mutableIntStateOf(0)
  private var shown: MediaState = MediaState.Idle

  private val loader by lazy {
    mediaImageLoader(context, ImageBytes { _, _ ->
      if (fetches.incrementAndGet() <= failures) throw MediaException.Fetch("no network")
      com.noma4i.medialayer.ImageFetchResult(pngBytes(), com.noma4i.medialayer.ImageOrigin.CACHE)
    }, stats = layer.imageStats()).newBuilder().allowHardware(false).build()
  }

  private fun show() = rule.setContent {
    MediaLayerProvider(CompletableDeferred(layer), loader, slots.players) {
      MediaImage(photo, Modifier.offset(y = offset.dp).size(50.dp)) { state -> shown = state }
    }
  }

  private fun await(condition: () -> Boolean) = rule.waitUntil(COMPOSE_WAIT_MS) { looper.idle(); condition() }

  private fun visibleCalls(visible: Boolean) = layer.calls.count { it == "visible:${photo.url}:$visible" }

  private fun leaveAndReturnByViewport() {
    rule.runOnIdle { offset = 10000 }
    await { visibleCalls(false) == 1 }
    rule.runOnIdle { offset = 0 }
    await { visibleCalls(true) == 2 }
  }

  private fun leaveAndReturnByForeground() {
    rule.activityRule.scenario.moveToState(Lifecycle.State.CREATED)
    await { visibleCalls(false) == 1 }
    rule.activityRule.scenario.moveToState(Lifecycle.State.RESUMED)
    await { visibleCalls(true) == 2 }
  }

  private fun assertOneRequestUntilTheCoreAttempt(leaveAndReturn: () -> Unit) {
    show()
    await { shown is MediaState.Failed }

    leaveAndReturn()
    rule.waitForIdle()
    assertEquals(1, fetches.get())

    layer.coreAttempt(photo.url, 1uL)
    await { shown == MediaState.Ready }

    assertEquals(2, fetches.get())
  }

  @Test
  fun inv_image_122_a_failed_image_back_in_the_viewport_loads_only_on_a_core_attempt() =
    assertOneRequestUntilTheCoreAttempt(::leaveAndReturnByViewport)

  @Test
  fun inv_image_122_a_failed_image_back_in_the_foreground_loads_only_on_a_core_attempt() =
    assertOneRequestUntilTheCoreAttempt(::leaveAndReturnByForeground)

  @Test
  fun inv_image_122_a_ready_image_that_returns_is_not_loaded_again() {
    failures = 0
    show()
    await { shown == MediaState.Ready }

    leaveAndReturnByViewport()
    rule.waitForIdle()

    assertEquals(1, fetches.get())
  }

  @Test
  fun inv_image_122_a_failed_image_that_stays_waits_for_a_retry() {
    show()
    await { shown is MediaState.Failed }
    rule.waitForIdle()
    assertEquals(1, fetches.get())

    runBlocking { Media.retry(photo) }
    await { shown == MediaState.Ready }

    assertEquals(2, fetches.get())
  }
}
