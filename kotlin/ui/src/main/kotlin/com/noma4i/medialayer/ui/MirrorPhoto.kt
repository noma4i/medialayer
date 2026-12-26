package com.noma4i.medialayer.ui

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** The horizontal mirror of an upright JPEG file, written in place after the EXIF turn is applied. */
internal suspend fun mirrorJpeg(file: File, quality: Int) = withContext(Dispatchers.Default) {
  DecodeGrant(ProcessMediaEnvironment.current?.media?.decodeAdmit()).use { grant ->
    // The mirror is always a second raster.
    val still = decodeStill(FileImage(file), null, 1, grant = grant, rasterUse = RasterUse(turns = true)) { BitmapFactory.decodeFile(file.path) }
      ?: throw java.io.IOException("The photo cannot be decoded")
    val source = still.bitmap
    // The software decoder leaves the stored pixels unturned: the turn comes before the mirror.
    val flipped = Bitmap.createBitmap(source, 0, 0, source.width, source.height, turnMatrix(still.orientation).apply { postScale(-1f, 1f) }, false)
    try {
      file.outputStream().use { check(flipped.compress(Bitmap.CompressFormat.JPEG, quality, it)) { "The photo cannot be encoded" } }
    } finally {
      if (flipped !== source) flipped.recycle()
      source.recycle()
    }
  }
}
