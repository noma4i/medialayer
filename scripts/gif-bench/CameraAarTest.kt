package com.noma4i.medialayer.ui

import android.Manifest
import android.app.Instrumentation
import android.content.pm.PackageManager
import android.media.MediaMetadataRetriever
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.ComposeView
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.noma4i.medialayer.CameraLens
import com.noma4i.medialayer.CameraPhase
import com.noma4i.medialayer.CaptureKind
import com.noma4i.medialayer.MediaLayer
import com.noma4i.medialayer.captureProfile
import java.io.File
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The upright gate of `docs/releasing.md` on the minified UI AAR through its public API only: one silent portrait clip per lens,
 * and the first displayed frame of each is taller than wide.
 *
 * Args: `camera=upright`. The CAMERA permission is granted before the run (`adb install -g` or `pm grant`).
 * Output: the instrumentation stream, one line `lens=<lens> width=<px> height=<px> status=<upright|sideways|error>` per lens.
 * The clips stay in the private sandbox of the app and are deleted before the test ends.
 */
@RunWith(AndroidJUnit4::class)
class CameraAarTest {
  private val instrumentation = InstrumentationRegistry.getInstrumentation()
  private val context = instrumentation.targetContext

  private fun report(lens: CameraLens, width: Int, height: Int, status: String) {
    val line = "lens=$lens width=$width height=$height status=$status\n"
    instrumentation.sendStatus(0, Bundle().apply { putString(Instrumentation.REPORT_KEY_STREAMRESULT, line) })
  }

  @Test
  fun acceptUprightClipsThroughThePublicApi() {
    require(InstrumentationRegistry.getArguments().getString("camera") == "upright") { "pass -e camera upright" }
    check(context.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) { "grant CAMERA before the run" }

    var layer: MediaLayer? = null
    try {
      val opened = MediaLayer.open(context)
      layer = runBlocking { withTimeout(TIMEOUT_MS) { opened.await() } }
      val sideways = listOf(CameraLens.FRONT, CameraLens.BACK).filterNot { upright(opened, it) }
      assertTrue("the first frame is not taller than wide: $sideways", sideways.isEmpty())
    } finally {
      layer?.close()
    }
  }

  /** Records one clip with [lens] and reports the frame as the player shows it. */
  private fun upright(opened: Deferred<MediaLayer>, lens: CameraLens): Boolean {
    var width = 0
    var height = 0
    var status = "error"
    var scenario: ActivityScenario<ComponentActivity>? = null
    var camera: MediaCamera? = null
    var file: File? = null
    try {
      val profile = captureProfile(CaptureKind.MOMENT).copy(audio = false)
      val composed = CompletableDeferred<MediaCamera>()
      val launched = ActivityScenario.launch(ComponentActivity::class.java).also { scenario = it }
      launched.onActivity { activity ->
        activity.setContentView(ComposeView(activity).apply {
          setContent {
            MediaLayerProvider(opened) {
              val made = remember { MediaCamera(context, profile, lens).also { camera = it } }
              DisposableEffect(made) { onDispose { made.close() } }
              LaunchedEffect(made) { composed.complete(made) }
              MediaCameraPreview(made, Modifier.fillMaxSize())
            }
          }
        })
      }
      val clip = runBlocking {
        withTimeout(TIMEOUT_MS) {
          val made = composed.await()
          val ready = made.state.first { it.isReady || it.phase == CameraPhase.FAILED }
          check(ready.isReady) { "the $lens camera is not ready: ${ready.phase} ${ready.fault}" }
          made.startRecording()
          made.state.first { it.isRecording && it.recordedMs >= profile.minTakeMs }
          made.stopRecording()
        }
      }
      file = clip.file
      val retriever = MediaMetadataRetriever()
      try {
        retriever.setDataSource(clip.file.absolutePath)
        // The frame comes with the rotation of the file applied, so its size is not turned again.
        val frame = checkNotNull(retriever.getFrameAtTime(0L, MediaMetadataRetriever.OPTION_CLOSEST_SYNC)) { "no first frame for $lens" }
        width = frame.width
        height = frame.height
        frame.recycle()
      } finally {
        retriever.release()
      }
      status = if (height > width) "upright" else "sideways"
      return height > width
    } finally {
      // Closing the camera also throws away a take that did not end.
      camera?.close()
      scenario?.close()
      file?.delete()
      report(lens, width, height, status)
    }
  }

  private companion object {
    const val TIMEOUT_MS = 30_000L
  }
}
