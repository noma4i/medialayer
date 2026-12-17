package com.noma4i.medialayer.ui

import androidx.camera.core.MirrorMode
import com.noma4i.medialayer.CameraLens
import com.noma4i.medialayer.CaptureKind
import com.noma4i.medialayer.captureProfile
import org.junit.Assert.assertEquals
import org.junit.Test

class CameraPreviewMirrorTest {
  @Test fun previewMirrorFollowsLensAndFlag() {
    val cases = listOf(
      Triple(CameraLens.FRONT, false, false),
      Triple(CameraLens.FRONT, true, true),
      Triple(CameraLens.BACK, false, false),
      Triple(CameraLens.BACK, true, false)
    )
    for ((lens, mirror, expected) in cases) {
      assertEquals(expected, previewMirrored(lens, mirror))
    }
  }

  @Test fun previewAndMovieModesAreIndependentAndFollowTheCoreRule() {
    val on = MirrorMode.MIRROR_MODE_ON_FRONT_ONLY
    val off = MirrorMode.MIRROR_MODE_OFF
    for (kind in listOf(CaptureKind.PHOTO, CaptureKind.MOMENT, CaptureKind.CIRCLE)) {
      val base = captureProfile(kind)
      for ((video, photo) in listOf(false to true, true to false)) {
        val file = base.copy(mirrorFrontVideo = video, mirrorFrontPhoto = photo)
        val followed = if (file.mode == com.noma4i.medialayer.CaptureMode.PHOTO) photo else video
        assertEquals(if (followed) on else off, previewMirrorMode(file.copy(mirrorFrontPreview = null).mirrorsFrontPreview()))
        assertEquals(on, previewMirrorMode(file.copy(mirrorFrontPreview = true).mirrorsFrontPreview()))
        assertEquals(off, previewMirrorMode(file.copy(mirrorFrontPreview = false).mirrorsFrontPreview()))
        for (override in listOf(null, true, false)) {
          assertEquals(if (video) on else off, file.copy(mirrorFrontPreview = override).videoMirrorMode())
        }
      }
    }
  }
}
