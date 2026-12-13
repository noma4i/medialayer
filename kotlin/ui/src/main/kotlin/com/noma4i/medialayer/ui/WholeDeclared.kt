package com.noma4i.medialayer.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.remember
import com.noma4i.medialayer.MediaException
import com.noma4i.medialayer.MediaItem
import com.noma4i.medialayer.MediaLayer
import com.noma4i.medialayer.MediaWholeDeclaration

class MediaWholeHold {
  private var declaration: MediaWholeDeclaration? = null
  private var layer: MediaLayer? = null
  private var held = mutableSetOf<MediaItem>()

  fun declare(media: MediaLayer?, items: List<MediaItem>) {
    if (media == null) return release()
    if (layer !== media) release()
    try {
      val open = declaration ?: media.openWholeDeclaration()
      declaration = open
      layer = media
      val next = items.toSet()
      val fresh = items.filter { it !in held }
      val gone = held - next
      if (gone.isNotEmpty()) {
        open.remove(gone.toList())
        held.removeAll(gone)
      }
      if (fresh.isNotEmpty()) open.add(fresh)
      held = next.toMutableSet()
      Media.failure = null
    } catch (error: MediaException) {
      Media.recordFailure(error)
    }
  }

  fun add(media: MediaLayer?, items: List<MediaItem>) {
    if (media == null) return release()
    val open = declaration
    if (layer !== media || open == null) return declare(media, held.toList() + items)
    val fresh = items.filter { held.add(it) }
    if (fresh.isEmpty()) return
    try {
      open.add(fresh)
      Media.failure = null
    } catch (error: MediaException) {
      held.removeAll(fresh.toSet())
      Media.recordFailure(error)
    }
  }

  fun release() {
    declaration?.let { opened ->
      try { opened.release() } finally { opened.close() }
    }
    declaration = null
    layer = null
    held.clear()
  }
}

@Composable
fun DeclareMediaWhole(items: List<MediaItem>) {
  val media = currentMediaLayer()
  val hold = remember { MediaWholeHold() }
  DisposableEffect(hold, media, items) {
    hold.declare(media, items)
    onDispose { }
  }
  DisposableEffect(hold) { onDispose { hold.release() } }
}
