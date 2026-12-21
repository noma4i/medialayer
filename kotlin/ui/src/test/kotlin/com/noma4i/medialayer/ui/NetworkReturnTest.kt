package com.noma4i.medialayer.ui

import android.content.Context
import android.net.ConnectivityManager
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.LifecycleRegistry
import androidx.test.core.app.ApplicationProvider
import com.noma4i.medialayer.FailureSource
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadows.ShadowConnectivityManager
import org.robolectric.shadows.ShadowNetwork

@Implements(ConnectivityManager::class)
class RefusingConnectivityManager : ShadowConnectivityManager() {
  @Implementation
  override fun registerDefaultNetworkCallback(networkCallback: ConnectivityManager.NetworkCallback) {
    throw SecurityException("network state refused")
  }
}

@RunWith(MediaLayerTestRunner::class)
class NetworkReturnTest {
  private val context = ApplicationProvider.getApplicationContext<Context>()
  private val manager = context.getSystemService(ConnectivityManager::class.java)
  private val owner = object : LifecycleOwner { override val lifecycle = LifecycleRegistry(this) }
  private val events = RecordingEvents()

  @Test
  fun inv_image_122_the_rule_tells_a_return_and_a_change() {
    val rule = NetworkReturn<String>()
    val steps = listOf(true to "wifi", false to null, true to "wifi", true to "cellular", true to "cellular")
    assertEquals(listOf(false, false, true, true, false), steps.map { rule.tells(it.first, it.second) })

    val offline = NetworkReturn<String>()
    assertEquals(listOf(false, true), listOf(false to null, true to "wifi").map { offline.tells(it.first, it.second) })
  }

  @Test
  fun inv_image_122_the_signals_tell_the_core_until_unregister() = runBlocking {
    val signals = SystemSignals(context, events, owner.lifecycle)
    val before = shadowOf(manager).networkCallbacks.toSet()
    signals.register()
    val callback = (shadowOf(manager).networkCallbacks - before).single()
    val first = checkNotNull(manager.activeNetwork)
    val other = ShadowNetwork.newInstance(501)

    callback.onAvailable(first)
    callback.onLost(first)
    callback.onAvailable(first)
    callback.onAvailable(other)
    callback.onAvailable(other)
    assertEquals(2, events.calls.count { it == "network" })

    signals.unregister()
    callback.onLost(other)
    callback.onAvailable(first)
    assertEquals(2, events.calls.count { it == "network" })
    assertEquals(before, shadowOf(manager).networkCallbacks.toSet())
  }

  private fun unregisteredCallback(): Pair<ConnectivityManager.NetworkCallback, CollectionWatch> = runBlocking {
    val held = RecordingEvents()
    val watched = CollectionWatch(held)
    val signals = SystemSignals(context, held, owner.lifecycle)
    val before = shadowOf(manager).networkCallbacks.toSet()
    signals.register()
    val callback = (shadowOf(manager).networkCallbacks - before).single()
    signals.unregister()
    callback to watched
  }

  @Test
  fun inv_image_122_a_stopped_watch_holds_no_events() {
    val (callback, stopped) = unregisteredCallback()
    stopped.assertCollected()
    callback.onAvailable(checkNotNull(manager.activeNetwork))
  }

  @Test
  @Config(shadows = [RefusingConnectivityManager::class])
  fun inv_image_122_a_refused_registration_leaves_the_other_signals() = runBlocking {
    val failures = CopyOnWriteArrayList<FailureSource>()
    val watch = launch(Dispatchers.Unconfined, CoroutineStart.UNDISPATCHED) { Media.failures.collect { failures.add(it.source) } }
    val signals = SystemSignals(context, events, owner.lifecycle)

    signals.register()
    signals.onStart(owner)
    signals.onStop(owner)
    signals.onLowMemory()

    assertEquals(listOf("foreground", "background", "memory:CRITICAL"), events.calls.toList())
    assertEquals(listOf(FailureSource.DEVICE), failures.toList())
    signals.unregister()
    watch.cancel()
    Media.failure = null
  }
}
