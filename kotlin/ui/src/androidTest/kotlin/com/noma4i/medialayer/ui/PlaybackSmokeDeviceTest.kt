package com.noma4i.medialayer.ui

import androidx.compose.foundation.layout.size
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.unit.dp
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.noma4i.medialayer.Kind
import com.noma4i.medialayer.MediaLayer
import com.noma4i.medialayer.MediaSourceValue
import java.io.File
import java.io.InputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** A real H.264 clip reaches its first frame and its end from a local file and through the library proxy, on a real phone. */
@RunWith(AndroidJUnit4::class)
class PlaybackSmokeDeviceTest {
  @get:Rule val rule = createComposeRule()

  private val instrumentation = InstrumentationRegistry.getInstrumentation()
  private val context = instrumentation.targetContext

  private fun copyAsset(asset: String): File =
    File(context.cacheDir, asset).also { file -> instrumentation.context.assets.open(asset).use { input -> file.outputStream().use { input.copyTo(it) } } }

  @Test
  fun localFileShowsFirstFrame() {
    val file = copyAsset(CLIP)
    val firstFrame = AtomicBoolean(false)
    val ended = AtomicBoolean(false)
    val opened = MediaLayer.open(context)
    rule.setContent {
      MediaLayerProvider(opened) {
        MediaVideo(MediaSourceValue.file(file, Kind.VIDEO), muted = true, loop = false, onFirstFrame = { firstFrame.set(true) }, onEnd = { ended.set(true) }, modifier = Modifier.size(180.dp, 320.dp))
      }
    }
    rule.waitUntil(WAIT_MS) { firstFrame.get() }
    rule.waitUntil(WAIT_MS) { ended.get() }
  }

  @Test
  fun remoteThroughProxyShowsFirstFrame() {
    val bytes = instrumentation.context.assets.open(CLIP).use(InputStream::readBytes)
    val server = ClipServer(bytes)
    val firstFrame = AtomicBoolean(false)
    val opened = MediaLayer.open(context)
    try {
      rule.setContent {
        MediaLayerProvider(opened) {
          MediaVideo(MediaSourceValue.remote("http://127.0.0.1:${server.port}/clip.mp4", Kind.VIDEO), muted = true, loop = false, onFirstFrame = { firstFrame.set(true) }, modifier = Modifier.size(180.dp, 320.dp))
        }
      }
      rule.waitUntil(WAIT_MS) { firstFrame.get() }
      assertTrue("the server saw no request", server.requests.get() > 0)
    } finally {
      server.close()
      runBlocking { withTimeout(WAIT_MS) { opened.await() }.close() }
    }
  }

  /** An HTTP/1.1 server on a loopback port: 200 without Range, 206 with Content-Range for `bytes=a-b` and `bytes=a-`. */
  private class ClipServer(private val bytes: ByteArray) {
    private val socket = ServerSocket(0, 16, InetAddress.getByName("127.0.0.1"))
    val port: Int = socket.localPort
    val requests = AtomicInteger(0)
    private val thread = Thread({
      while (!socket.isClosed) {
        val client = try { socket.accept() } catch (_: Exception) { break }
        Thread { client.use { serve(it) } }.apply { isDaemon = true }.start()
      }
    }, "clip-server").apply { isDaemon = true; start() }

    fun close() {
      socket.close()
      thread.join(1_000)
    }

    private fun serve(client: Socket) {
      val input = client.getInputStream().bufferedReader(Charsets.ISO_8859_1)
      val output = client.getOutputStream()
      while (true) {
        val request = input.readLine() ?: return
        var range: String? = null
        while (true) {
          val line = input.readLine() ?: return
          if (line.isEmpty()) break
          if (line.startsWith("Range:", ignoreCase = true)) range = line.substringAfter(':').trim()
        }
        requests.incrementAndGet()
        val head = request.startsWith("HEAD")
        val match = range?.let { Regex("bytes=(\\d+)-(\\d*)").matchEntire(it) }
        val start = match?.groupValues?.get(1)?.toInt() ?: 0
        val end = match?.groupValues?.get(2)?.takeIf { it.isNotEmpty() }?.toInt()?.coerceAtMost(bytes.size - 1) ?: (bytes.size - 1)
        if (match != null && start >= bytes.size) {
          output.write("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */${bytes.size}\r\nContent-Length: 0\r\n\r\n".toByteArray())
          output.flush()
          continue
        }
        val status = if (match != null) "206 Partial Content" else "200 OK"
        val length = end - start + 1
        val header = buildString {
          append("HTTP/1.1 ").append(status).append("\r\n")
          append("Content-Type: video/mp4\r\nAccept-Ranges: bytes\r\n")
          if (match != null) append("Content-Range: bytes ").append(start).append('-').append(end).append('/').append(bytes.size).append("\r\n")
          append("Content-Length: ").append(length).append("\r\n\r\n")
        }
        try {
          output.write(header.toByteArray(Charsets.ISO_8859_1))
          if (!head) output.write(bytes, start, length)
          output.flush()
        } catch (_: Exception) {
          return
        }
      }
    }
  }

  private companion object {
    const val CLIP = "h264-fit-location.mp4"
    const val WAIT_MS = 30_000L
  }
}
