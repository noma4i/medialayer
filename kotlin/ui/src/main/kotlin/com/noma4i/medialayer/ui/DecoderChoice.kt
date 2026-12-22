package com.noma4i.medialayer.ui

import android.media.MediaCodec
import android.os.Build
import androidx.media3.common.MimeTypes
import androidx.media3.common.PlaybackException
import androidx.media3.exoplayer.mediacodec.MediaCodecDecoderException
import androidx.media3.exoplayer.mediacodec.MediaCodecInfo
import androidx.media3.exoplayer.mediacodec.MediaCodecSelector
import androidx.media3.exoplayer.video.MediaCodecVideoDecoderException
import com.noma4i.medialayer.FailureSource
import com.noma4i.medialayer.NativeFailure
import com.noma4i.medialayer.SettingsStore

/**
 * INV-DECODER-01..03: which video decoder goes first. A decoder with 2 faults on a video goes last for that
 * video. A decoder that 2 videos were rescued from goes last for its MIME type, and storage keeps that record.
 * The lock guards the memory state only: [store], [base] and [report] are called outside it.
 */
internal class DecoderChoice(
  private val store: SettingsStore,
  private val fingerprint: String = Build.FINGERPRINT,
  private val now: () -> Long = System::currentTimeMillis,
  private val base: MediaCodecSelector = MediaCodecSelector.DEFAULT,
  private val report: (NativeFailure) -> Unit = Media::publishNativeFailure
) {
  private data class Learned(val bad: String, val good: String, val at: Long)
  private data class Rescue(val mime: String, val bad: String, val good: String)
  private class Tally(val mime: String, var faults: Int = 0)
  private class Video {
    val tallies = HashMap<String, Tally>()
    var shownBy: String? = null
  }

  private val lock = Any()
  private val videos = object : LinkedHashMap<String, Video>(16, 0.75f, true) {
    override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Video>) = size > REMEMBERED_VIDEOS
  }
  /** A present key means that storage was read for this MIME type, a null value that there is no record. */
  private val records = HashMap<String, Learned?>()
  private val rescued = HashMap<Rescue, MutableSet<String>>()

  fun selectorFor(key: () -> String?): MediaCodecSelector = MediaCodecSelector { mime, secure, tunneling ->
    val system = base.getDecoderInfos(mime, secure, tunneling)
    if (system.size < 2 || !MimeTypes.isVideo(mime)) return@MediaCodecSelector system
    load(mime)
    val video = key()
    val ordered = synchronized(lock) { order(mime, system, video?.let { videos[it] }) }
    if (ordered == system) return@MediaCodecSelector system
    MediaTrace.emit("decoder") { "$mime order=${ordered.joinToString { it.name }} key=${video.orEmpty().takeLast(24)}" }
    ordered
  }

  fun fault(key: String, error: PlaybackException) {
    val decoder = faultyDecoder(error) ?: return
    val mime = decoder.mimeType
    load(mime)
    val forgotten = synchronized(lock) {
      val video = videos.getOrPut(key) { Video() }
      video.shownBy = null
      val tally = video.tallies.getOrPut(decoder.name) { Tally(mime) }
      tally.faults++
      val refuted = tally.faults >= FAULTS && records[mime]?.good == decoder.name
      if (refuted) {
        records[mime] = null
        rescued.keys.removeAll { it.mime == mime }
      }
      refuted
    }
    if (forgotten) persist(mime)
  }

  fun rendered(key: String, decoder: String) {
    synchronized(lock) { videos[key]?.shownBy = decoder }
  }

  /** The video left its slot or ended a pass. */
  fun finished(key: String) {
    val learned = mutableListOf<String>()
    val events = mutableListOf<NativeFailure>()
    synchronized(lock) {
      val video = videos[key] ?: return
      val good = video.shownBy ?: return
      if ((video.tallies[good]?.faults ?: 0) > 0) return
      video.tallies.forEach { (bad, tally) ->
        if (tally.faults < FAULTS || records[tally.mime]?.bad == bad) return@forEach
        val keys = rescued.getOrPut(Rescue(tally.mime, bad, good)) { mutableSetOf() }
        if (keys.size >= RESCUES || !keys.add(key)) return@forEach
        if (keys.size == 1) events.add(event("${tally.mime}: $good played a video that $bad failed"))
        if (keys.size == RESCUES) {
          records[tally.mime] = Learned(bad, good, now())
          learned.add(tally.mime)
          events.add(event("${tally.mime}: $good goes before $bad from now on"))
        }
      }
    }
    learned.forEach(::persist)
    events.forEach(report)
  }

  private fun order(mime: String, system: List<MediaCodecInfo>, video: Video?): List<MediaCodecInfo> {
    fun faults(decoder: MediaCodecInfo) = video?.tallies?.get(decoder.name)?.faults ?: 0
    if (system.all { faults(it) >= FAULTS }) return system.sortedBy(::faults)
    val bad = records[mime]?.bad
    return system.sortedWith(compareBy({ if (faults(it) >= FAULTS) faults(it) else 0 }, { it.name == bad }))
  }

  private fun faultyDecoder(error: PlaybackException): MediaCodecInfo? {
    if (error.errorCode != PlaybackException.ERROR_CODE_DECODING_FAILED) return null
    val causes = generateSequence(error.cause) { it.cause }.toList()
    val decoding = causes.filterIsInstance<MediaCodecDecoderException>().firstOrNull() ?: return null
    if ((decoding as? MediaCodecVideoDecoderException)?.isSurfaceValid == false) return null
    val codec = causes.filterIsInstance<MediaCodec.CodecException>().firstOrNull()
    if (codec != null && (codec.isTransient || codec.errorCode == MediaCodec.CodecException.ERROR_INSUFFICIENT_RESOURCE)) return null
    return decoding.codecInfo?.takeIf { MimeTypes.isVideo(it.mimeType) }
  }

  /** Reads the record of [mime] once per process. A record of another firmware or an old one is removed. */
  private fun load(mime: String) {
    if (synchronized(lock) { records.containsKey(mime) }) return
    val stored = store.read(mime)
    val record = stored?.let(::parse)
    val stale = synchronized(lock) {
      if (records.containsKey(mime)) return
      records[mime] = record
      stored != null && record == null
    }
    if (stale) persist(mime)
  }

  /** Writes what memory holds now. A change during the write is written again, so storage ends with the last one. */
  private fun persist(mime: String) {
    do {
      val record = synchronized(lock) { records[mime] }
      if (record == null) store.remove(mime)
      else store.write(mime, listOf(fingerprint, record.at, record.bad, record.good).joinToString("\n"))
    } while (synchronized(lock) { records[mime] } !== record)
  }

  private fun parse(stored: String): Learned? {
    val fields = stored.split('\n')
    if (fields.size != 4 || fields[0] != fingerprint) return null
    val at = fields[1].toLongOrNull()?.takeIf { now() - it < KEPT_MS } ?: return null
    return Learned(fields[2], fields[3], at)
  }

  private fun event(message: String) = NativeFailure(FailureSource.DEVICE, "MediaCodec", 0L, message)

  private companion object {
    const val FAULTS = 2
    const val RESCUES = 2
    const val REMEMBERED_VIDEOS = 64
    const val KEPT_MS = 30L * 24 * 60 * 60 * 1000
  }
}
