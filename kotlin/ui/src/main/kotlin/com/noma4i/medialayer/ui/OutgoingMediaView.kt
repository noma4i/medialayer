package com.noma4i.medialayer.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.blur
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.noma4i.medialayer.Kind
import com.noma4i.medialayer.MediaSource
import com.noma4i.medialayer.MediaState
import com.noma4i.medialayer.OutgoingFailure
import com.noma4i.medialayer.OutgoingPhase
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.withContext

/** What is drawn before the remote copy is ready. Local, then the blur hash, then the app's custom cover, in that order of preference. */
sealed interface OutgoingCover {
  /** The local original, sharp. */
  data object Local : OutgoingCover
  /** The local original blurred, only before `ready`. */
  data class BlurredLocal(val radius: Dp = 12.dp) : OutgoingCover
  /** The app's own cover. */
  data class Custom(val content: @Composable () -> Unit) : OutgoingCover
}

private data class OutgoingRemoteSource(override val url: String) : MediaSource {
  override val kind: Kind get() = Kind.IMAGE
  override val headers: Map<String, String> get() = emptyMap()
}

/**
 * Draws an outgoing item: the cover of the local original (or the blur hash) while it is sent and fetched, then the remote copy swapped in
 * once, in one frame, no crossfade. The phase is in the semantics: `stateDescription` and `testTag("outgoing-<key>")`.
 */
@Composable
fun OutgoingMediaView(
  item: OutgoingMedia,
  modifier: Modifier = Modifier,
  contentScale: ContentScale = ContentScale.Crop,
  cover: OutgoingCover = OutgoingCover.Local,
  loader: @Composable (phase: OutgoingPhase, hasLocal: Boolean) -> Unit = { _, _ -> },
  failure: @Composable (reason: OutgoingFailure) -> Unit = {}
) {
  val phase by item.phases.collectAsState()
  val screen = rememberScreenVisibility(item.key)
  LaunchedEffect(item, screen) {
    var seen = false
    try {
      snapshotFlow { screen.visible }.collect { visible -> if (visible != seen) { seen = visible; item.onScreen(visible) } }
    } finally {
      if (seen) item.onScreen(false)
    }
  }
  val url = item.remote
  // A video draws its cover only: its remote is never fetched or decoded as a picture.
  val readyUrl = url?.takeIf { phase == OutgoingPhase.Ready && item.kind == Kind.IMAGE }
  // Drawn for this item and url: a new remote url, or a return to an earlier one, has drawn nothing yet, so its cover stays until it does.
  var remoteShown by remember(item, url) { mutableStateOf(false) }
  Box(
    modifier.then(screen.modifier).clipToBounds().testTag("outgoing-${item.key}").semantics { stateDescription = phase.name }
  ) {
    if (readyUrl == null || !remoteShown) Cover(item, cover, contentScale)
    if (readyUrl != null) {
      key(readyUrl) {
        MediaImage(OutgoingRemoteSource(readyUrl), Modifier.fillMaxSize(), contentScale) { state -> if (state == MediaState.Ready) remoteShown = true }
      }
    }
    if (phase.isBusy) loader(phase, item.hasLocal)
    (phase as? OutgoingPhase.Failed)?.let { failure(it.reason) }
  }
}

@Composable
private fun Cover(item: OutgoingMedia, cover: OutgoingCover, contentScale: ContentScale) {
  if (cover is OutgoingCover.Custom) { cover.content(); return }
  // Scoped by the item behind the handle: handles of one key share the flow.
  key(item.cover) {
    // `ready` clears the cover of the item; this view keeps drawing its last picture until it leaves (the remote copy is on screen).
    val flow = item.cover
    val picture by remember(flow) { flow.filterNotNull() }.collectAsState(initial = flow.value)
    val decoder = LocalBlurDecoder.current
    val declared by item.blurHashes.collectAsState()
    val hash = declared
    val blurred by produceState<ImageBitmap?>(null, hash, picture == null) {
      value = if (picture == null && hash != null) decodeBlur(hash, decoder) else null
    }
    val radius = (cover as? OutgoingCover.BlurredLocal)?.radius
    val shown = picture ?: blurred
    if (shown != null) {
      val blurs = radius != null && picture != null
      val blur = if (blurs) Modifier.blur(radius!!) else Modifier
      Image(shown, if (blurs) "cover-blurred" else "cover", Modifier.fillMaxSize().then(blur), contentScale = contentScale)
    }
  }
}
