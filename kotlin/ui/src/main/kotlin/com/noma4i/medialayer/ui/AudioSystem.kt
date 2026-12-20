package com.noma4i.medialayer.ui

import android.Manifest
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.AudioRecordingConfiguration
import android.os.Build
import android.os.Handler
import android.telephony.PhoneStateListener
import android.telephony.TelephonyCallback
import android.telephony.TelephonyManager
import androidx.core.content.ContextCompat
import com.noma4i.medialayer.FocusAnswer
import com.noma4i.medialayer.FocusChange

internal class AudioSystem(private val context: Context) : AudioFocusPort, AutoCloseable {
  lateinit var handler: Handler
  private val audio = context.getSystemService(AudioManager::class.java)
  private val phone = context.getSystemService(TelephonyManager::class.java)
  private var sink: (FocusSignal) -> Unit = {}
  private var phoneRegistered = false
  @Volatile private var ownRecordings = 0
  private val executor = java.util.concurrent.Executor { handler.post(it) }
  private val modern = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S
  private fun communicationMode(value: Int) { sink(FocusSignal.CommunicationMode(value == AudioManager.MODE_IN_COMMUNICATION || value == AudioManager.MODE_IN_CALL)) }
  private val mode: AudioManager.OnModeChangedListener? = if (modern) AudioManager.OnModeChangedListener { value -> communicationMode(value) } else null
  private val recording = object : AudioManager.AudioRecordingCallback() {
    override fun onRecordingConfigChanged(configs: MutableList<AudioRecordingConfiguration>) {
      onRecordingConfigs(configs.size)
    }
  }
  private val phoneListener: TelephonyCallback? = if (modern) object : TelephonyCallback(), TelephonyCallback.CallStateListener {
    override fun onCallStateChanged(state: Int) { sink(FocusSignal.PhoneCall(state != TelephonyManager.CALL_STATE_IDLE)) }
  } else null
  /** API 30 has no TelephonyCallback: the same call state reaches the handler through a PhoneStateListener. */
  @Suppress("DEPRECATION")
  private var legacyPhoneListener: PhoneStateListener? = null
  private val noisy = object : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) { sink(FocusSignal.Noisy) }
  }
  override fun listen(sink: (FocusSignal) -> Unit) {
    this.sink = sink
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) mode?.let { audio.addOnModeChangedListener(executor, it) }
    audio.registerAudioRecordingCallback(recording, handler)
    ContextCompat.registerReceiver(context, noisy, IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY), ContextCompat.RECEIVER_NOT_EXPORTED)
    refreshPhone()
    communicationMode(audio.mode)
    onRecordingConfigs(audio.activeRecordingConfigurations.size)
  }
  /** Every own input is one system recording: the recordings beyond their number belong to other apps. */
  internal fun onRecordingConfigs(count: Int) { sink(FocusSignal.OtherRecording(count > ownRecordings)) }
  fun ownRecordings(count: Int) {
    val fewer = count < ownRecordings
    ownRecordings = count
    if (fewer) onRecordingConfigs(audio.activeRecordingConfigurations.size)
  }
  fun refreshPhone() {
    val allowed = context.checkSelfPermission(Manifest.permission.READ_PHONE_STATE) == PackageManager.PERMISSION_GRANTED
    if (phone != null && allowed && !phoneRegistered) { registerPhone(phone); phoneRegistered = true }
    if (phone != null && !allowed && phoneRegistered) { unregisterPhone(phone); phoneRegistered = false; sink(FocusSignal.PhoneCall(false)) }
  }
  @Suppress("DEPRECATION")
  private fun registerPhone(phone: TelephonyManager) {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && phoneListener != null) { phone.registerTelephonyCallback(executor, phoneListener); return }
    if (android.os.Looper.myLooper() == null) { handler.post { if (phoneRegistered && legacyPhoneListener == null) registerPhone(phone) }; return }
    val legacy = object : PhoneStateListener() {
      override fun onCallStateChanged(state: Int, phoneNumber: String?) { handler.post { sink(FocusSignal.PhoneCall(state != TelephonyManager.CALL_STATE_IDLE)) } }
    }
    legacyPhoneListener = legacy
    phone.listen(legacy, PhoneStateListener.LISTEN_CALL_STATE)
  }
  @Suppress("DEPRECATION")
  private fun unregisterPhone(phone: TelephonyManager) {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && phoneListener != null) { phone.unregisterTelephonyCallback(phoneListener); return }
    legacyPhoneListener?.let { phone.listen(it, PhoneStateListener.LISTEN_NONE) }
    legacyPhoneListener = null
  }
  fun refresh() { refreshPhone(); communicationMode(audio.mode) }
  override fun request(plan: FocusPlan): FocusAnswer = focusOperation {
    val previous = active
    previous?.let {
      try { it.owner.abandonActive(it) } catch (failure: Exception) {
        if (failure is FocusAbandonFailure) Media.recordNativeFailure(com.noma4i.medialayer.NativeFailure(com.noma4i.medialayer.FailureSource.FOCUS, "android.media.AudioManager", failure.code.toLong(), failure.message ?: "Audio focus abandon refused"))
        else Media.recordNativeFailure(com.noma4i.medialayer.FailureSource.FOCUS, failure)
      }
    }
    active = null
    val gain = when (plan.gain) {
      FocusGain.GAIN -> AudioManager.AUDIOFOCUS_GAIN
      FocusGain.GAIN_TRANSIENT -> AudioManager.AUDIOFOCUS_GAIN_TRANSIENT
      FocusGain.GAIN_TRANSIENT_EXCLUSIVE -> AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_EXCLUSIVE
    }
    val usage = if (plan.usage == FocusUsage.MEDIA) AudioAttributes.USAGE_MEDIA else AudioAttributes.USAGE_VOICE_COMMUNICATION
    val attributes = AudioAttributes.Builder().setUsage(usage).build()
    val identity = Any()
    val request = AudioFocusRequest.Builder(gain).setAudioAttributes(attributes).setAcceptsDelayedFocusGain(true)
      .setOnAudioFocusChangeListener({ value ->
        val current = focusOperation {
          active?.let { it.owner === this && it.identity === identity } == true
        }
        if (!current) return@setOnAudioFocusChangeListener
        val change = when (value) {
          AudioManager.AUDIOFOCUS_GAIN -> FocusChange.GAIN
          AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> FocusChange.LOSS_TRANSIENT
          AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK -> FocusChange.LOSS_TRANSIENT_DUCK
          else -> FocusChange.LOSS
        }
        if (!modern) communicationMode(audio.mode)
        sink(FocusSignal.Change(change))
      }, handler).build()
    val answer = when (audio.requestAudioFocus(request)) {
      AudioManager.AUDIOFOCUS_REQUEST_GRANTED -> FocusAnswer.GRANTED
      AudioManager.AUDIOFOCUS_REQUEST_DELAYED -> FocusAnswer.DELAYED
      else -> FocusAnswer.FAILED
    }
    if (answer != FocusAnswer.FAILED) active = ActiveFocus(this, request, identity)
    answer
  }
  override fun abandon() = focusOperation {
    active?.takeIf { it.owner === this }?.let { abandonActive(it) }
    Unit
  }
  private fun abandonActive(focus: ActiveFocus) {
    val result = audio.abandonAudioFocusRequest(focus.request)
    if (result != AudioManager.AUDIOFOCUS_REQUEST_GRANTED) throw FocusAbandonFailure(result)
    active = null
  }
  override fun enterCommunication(speaker: Boolean) = focusOperation {
    communicationOwner = this
    audio.mode = AudioManager.MODE_IN_COMMUNICATION
    if (!modern) {
      @Suppress("DEPRECATION") run { audio.isSpeakerphoneOn = speaker; check(audio.isSpeakerphoneOn == speaker) { "Speaker device was refused" } }
      return@focusOperation
    }
    val device = audio.availableCommunicationDevices.firstOrNull { it.type == AudioDeviceInfo.TYPE_BUILTIN_SPEAKER }
    if (speaker) {
      check(device != null && audio.setCommunicationDevice(device)) { "Speaker device was refused" }
    } else audio.clearCommunicationDevice()
  }
  override fun leaveCommunication() = focusOperation {
    if (communicationOwner !== this) return@focusOperation
    communicationOwner = null
    var failure: Exception? = null
    try { audio.mode = AudioManager.MODE_NORMAL } catch (error: Exception) { failure = error }
    try {
      if (modern) audio.clearCommunicationDevice() else @Suppress("DEPRECATION") run {
        audio.isSpeakerphoneOn = false
        check(!audio.isSpeakerphoneOn) { "Speaker device was refused" }
      }
    } catch (error: Exception) {
      if (failure == null) failure = error else failure.addSuppressed(error)
    }
    failure?.let { throw it }
    Unit
  }
  override fun close() {
    listOf<() -> Unit>(
      { if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) mode?.let { audio.removeOnModeChangedListener(it) } },
      { audio.unregisterAudioRecordingCallback(recording) },
      { if (phoneRegistered) phone?.let { unregisterPhone(it) } },
      { context.unregisterReceiver(noisy) }
    ).forEach { step -> try { step() } catch (failure: Exception) { Media.recordNativeFailure(com.noma4i.medialayer.FailureSource.SESSION, failure) } }
  }
  private data class ActiveFocus(val owner: AudioSystem, val request: AudioFocusRequest, val identity: Any)
  private companion object {
    val focusTail = java.util.concurrent.atomic.AtomicReference(java.util.concurrent.CompletableFuture.completedFuture(Unit))
    var active: ActiveFocus? = null
    var communicationOwner: AudioSystem? = null
    fun <T> focusOperation(work: () -> T): T {
      val done = java.util.concurrent.CompletableFuture<Unit>()
      val previous = focusTail.getAndSet(done)
      try { previous.join(); return work() } finally { done.complete(Unit) }
    }
  }
}

internal class FocusAbandonFailure(val code: Int) : Exception("Audio focus abandon refused")
