package com.noma4i.medialayer.ui

import android.Manifest
import android.app.Application
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.os.Handler
import android.os.Looper
import android.telephony.TelephonyManager
import androidx.test.core.app.ApplicationProvider
import com.noma4i.medialayer.FocusChange
import java.util.concurrent.CopyOnWriteArrayList
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.AudioDeviceInfoBuilder

@RunWith(MediaLayerTestRunner::class)
@Config(sdk = [30, 31])
class AudioSystemLevelTest {
  private val app: Application = ApplicationProvider.getApplicationContext()
  private val audio = app.getSystemService(AudioManager::class.java)
  private val phone = app.getSystemService(TelephonyManager::class.java)
  private val signals = CopyOnWriteArrayList<FocusSignal>()
  private lateinit var system: AudioSystem

  @Before
  fun open() {
    // The app manifest merger adds this permission; the unit test manifest does not.
    shadowOf(app).grantPermissions("${app.packageName}.DYNAMIC_RECEIVER_NOT_EXPORTED_PERMISSION")
    system = AudioSystem(app).also { it.handler = Handler(Looper.getMainLooper()) }
  }

  @After
  fun close() { system.close() }

  private fun idle() = shadowOf(Looper.getMainLooper()).idle()

  private fun listen() { system.listen { signals.add(it) }; idle() }

  @Test
  fun the_speaker_follows_enter_and_leave_communication_on_each_level() {
    val speaker = AudioDeviceInfoBuilder.newBuilder().setType(AudioDeviceInfo.TYPE_BUILTIN_SPEAKER).build()
    if (android.os.Build.VERSION.SDK_INT >= 31) shadowOf(audio).setAvailableCommunicationDevices(listOf(speaker))

    system.enterCommunication(true)
    assertEquals(AudioManager.MODE_IN_COMMUNICATION, audio.mode)
    if (android.os.Build.VERSION.SDK_INT >= 31) assertEquals(AudioDeviceInfo.TYPE_BUILTIN_SPEAKER, audio.communicationDevice?.type)
    else assertTrue(audio.isSpeakerphoneOn)

    system.leaveCommunication()
    assertEquals(AudioManager.MODE_NORMAL, audio.mode)
    if (android.os.Build.VERSION.SDK_INT >= 31) assertEquals(null, audio.communicationDevice)
    else assertFalse(audio.isSpeakerphoneOn)

    system.enterCommunication(false)
    if (android.os.Build.VERSION.SDK_INT < 31) assertFalse(audio.isSpeakerphoneOn)
    system.leaveCommunication()
  }

  @Test
  fun a_phone_call_reaches_the_sink_with_the_permission_on_each_level() {
    shadowOf(app).grantPermissions(Manifest.permission.READ_PHONE_STATE)
    listen()
    signals.clear()

    shadowOf(phone).setCallState(TelephonyManager.CALL_STATE_RINGING)
    idle()
    assertEquals(listOf<FocusSignal>(FocusSignal.PhoneCall(true)), signals.toList())

    signals.clear()
    shadowOf(phone).setCallState(TelephonyManager.CALL_STATE_IDLE)
    idle()
    assertEquals(listOf<FocusSignal>(FocusSignal.PhoneCall(false)), signals.toList())
  }

  @Test
  fun a_focus_loss_in_communication_mode_reports_the_mode_first_on_api_30() {
    listen()
    signals.clear()
    system.request(FocusPlan(FocusGain.GAIN, FocusUsage.MEDIA, communication = false))
    audio.mode = AudioManager.MODE_IN_COMMUNICATION
    val listener = shadowOf(audio).lastAudioFocusRequest.listener
    signals.clear()

    listener.onAudioFocusChange(AudioManager.AUDIOFOCUS_LOSS)
    idle()

    val loss = FocusSignal.Change(FocusChange.LOSS)
    assertTrue("the loss arrives: $signals", loss in signals)
    if (android.os.Build.VERSION.SDK_INT < 31) {
      assertEquals(listOf(FocusSignal.CommunicationMode(true), loss), signals.toList())
    }
  }
}
