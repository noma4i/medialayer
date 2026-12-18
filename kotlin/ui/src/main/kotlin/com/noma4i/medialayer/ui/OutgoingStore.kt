package com.noma4i.medialayer.ui

import com.noma4i.medialayer.outgoingStale
import java.io.File
import java.nio.file.Files
import java.security.MessageDigest
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

/**
 * The custody of the local originals of outgoing items under the MediaLayer cache root, keyed by a hash of the item key.
 * The original is hard-linked (copied when the link fails), so it survives a recycled row and a relaunch, and costs no bytes with a link.
 * An item releases its original at `ready`, one pass at layer open deletes what the core calls stale.
 */
internal class OutgoingStore(root: File, private val now: () -> Long = System::currentTimeMillis) {
  private val root = root.absoluteFile

  private fun directory(key: String) = File(root, MessageDigest.getInstance("SHA-256").digest(key.toByteArray()).joinToString("") { "%02x".format(it) })

  /** Shared by every store: [files] guards the folders, [pending] the declaration times not yet written, by absolute folder. */
  private class Custody {
    val files = Any()
    val pending = LinkedHashMap<File, Long>()
    var draining = false
  }

  /**
   * The kept original of [key]: the one already held (it wins over any [source]), or a link/copy of [source] when that is a regular file.
   * A source that is not a regular file leaves nothing on disk and gives `null`.
   */
  fun adopt(key: String, source: File): File? {
    return synchronized(custody.files) {
      recover(key) ?: if (!source.isFile) null else {
        val directory = directory(key).apply { mkdirs() }
        val kept = File(directory, ORIGINAL)
        kept.delete()
        try { Files.createLink(kept.toPath(), source.toPath()) } catch (error: Exception) { source.copyTo(kept, overwrite = true) }
        val created = now()
        File(directory, META).writeText("$created\n${now()}")
        kept
      }
    }
  }

  /** The original already held for [key], declared again now (its creation time stays), or `null`. */
  fun recover(key: String): File? = synchronized(custody.files) {
    val directory = directory(key)
    if (stamp(directory, now())) File(directory, ORIGINAL) else null
  }

  /** A repeated declaration of a held original: no file work on the caller, the latest time per folder is written by one drain. */
  fun renew(directory: File) {
    val at = now()
    synchronized(custody.pending) {
      custody.pending[directory] = maxOf(at, custody.pending[directory] ?: at)
      if (custody.draining) return
      custody.draining = true
    }
    renewals.launch(renewalDispatcher) { drain() }
  }

  private fun drain() {
    while (true) synchronized(custody.files) {
      val (directory, at) = synchronized(custody.pending) {
        val next = custody.pending.entries.firstOrNull()?.let { it.key to it.value }
        if (next == null) custody.draining = false else custody.pending.remove(next.first)
        next
      } ?: return
      runCatching { stamp(directory, at) }
    }
  }

  /** Writes a declaration time into a held folder, never an older one; creates nothing. Call under [Custody.files]. */
  private fun stamp(directory: File, at: Long): Boolean {
    val meta = File(directory, META)
    if (!File(directory, ORIGINAL).isFile || !meta.isFile) return false
    val times = meta.readText().lines().map { it.trim().toLongOrNull() }
    meta.writeText("${times.getOrNull(0) ?: at}\n${maxOf(at, times.getOrNull(1) ?: at)}")
    return true
  }

  fun release(key: String) {
    synchronized(custody.files) {
      val directory = directory(key)
      synchronized(custody.pending) { custody.pending.remove(directory) }
      directory.deleteRecursively()
    }
  }

  fun held(key: String): Boolean = File(directory(key), ORIGINAL).exists()

  /** The one garbage pass: entries the core calls stale (never ready for 7 days, or not declared again for 24 hours) are deleted. */
  fun sweep() {
    val entries = root.listFiles() ?: return
    for (entry in entries) synchronized(custody.files) {
      synchronized(custody.pending) { custody.pending.remove(entry) }?.let { runCatching { stamp(entry, it) } }
      val meta = File(entry, META)
      val times = runCatching { meta.readText().lines().map { it.trim().toLong() } }.getOrNull()
      if (times == null || times.size < 2 || outgoingStale(times[0].toULong(), times[1].toULong(), now().toULong(), false)) entry.deleteRecursively()
    }
  }

  companion object {
    private const val ORIGINAL = "original"
    private const val META = "meta"
    private val custody = Custody()
    private val renewals = CoroutineScope(SupervisorJob())
    @Volatile internal var renewalDispatcher: CoroutineDispatcher = Dispatchers.IO
    /** No declaration time waits for the drain and none is being written. */
    internal val renewalsIdle: Boolean get() = synchronized(custody.pending) { !custody.draining && custody.pending.isEmpty() }
    fun sweep(root: File) = OutgoingStore(root).sweep()
  }
}
