package com.noma4i.medialayer.ui

import android.app.ActivityManager
import android.app.Application
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.LifecycleRegistry
import androidx.test.core.app.ApplicationProvider
import com.noma4i.medialayer.Kind
import com.noma4i.medialayer.MediaLayer
import com.noma4i.medialayer.MediaSourceValue
import com.noma4i.medialayer.testing.TestFetcher
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertArrayEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf

@RunWith(MediaLayerTestRunner::class)
class RemoteFileTest {
  private val context = ApplicationProvider.getApplicationContext<Application>()

  private val owner = object : LifecycleOwner {
    override val lifecycle = LifecycleRegistry.createUnsafe(this)
  }

  private fun open(fetcher: TestFetcher): MediaLayer {
    val manager = context.getSystemService(ActivityManager::class.java)
    shadowOf(manager).setMemoryInfo(ActivityManager.MemoryInfo().apply { totalMem = 8L shl 30; availMem = 4L shl 30 })
    shadowOf(manager).setMemoryClass(256)
    return openMediaLayer(context, fetcher = fetcher, settings = SharedPreferencesSettings(context), lifecycle = owner.lifecycle) { MediaLayer.open(it) }.blocking()
  }

  @Test
  fun inv_file_03_remote_file_returns_the_core_bytes() {
    val url = "https://o.test/anim.json"
    val payload = """{"v":"5.7.0","layers":[]}""".toByteArray()
    val fetcher = TestFetcher().also { it.serve(url, payload) }
    val media = open(fetcher)

    val bytes = runBlocking { media.remoteFile(MediaSourceValue.remote(url, Kind.IMAGE)) }

    assertArrayEquals(payload, bytes)
    media.close()
  }
}
