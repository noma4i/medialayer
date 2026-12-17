package com.noma4i.medialayer.ui

import com.noma4i.medialayer.MediaLayer
import com.noma4i.medialayer.MediaSource
import com.noma4i.medialayer.normalizeItem
import com.noma4i.medialayer.toItem

/**
 * The bytes of a remote file, such as a Lottie animation JSON, read through the core with its disk cache. A second read of the same url comes from the disk.
 * A local source is read from its file. A file over the response limit or a failed request throws `MediaException.Fetch`.
 */
suspend fun MediaLayer.remoteFile(source: MediaSource): ByteArray {
  val item = normalizeItem(source.toItem())
  return fetchFile(item.url, item.headers)
}
