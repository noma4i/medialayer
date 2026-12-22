package com.noma4i.medialayer

import com.sun.jna.CallbackReference

/** Called by the generated UniffiLib initialiser, which the JVM runs once under its own lock before any native call. */
internal object ForeignResults {
  private val completeRustBuffer = object : UniffiForeignFutureCompleteRustBuffer {
    override fun callback(`callbackData`: Long, `result`: UniffiForeignFutureResultRustBuffer.UniffiByValue) = Unit
  }

  private val completeVoid = object : UniffiForeignFutureCompleteVoid {
    override fun callback(`callbackData`: Long, `result`: UniffiForeignFutureResultVoid.UniffiByValue) = Unit
  }

  fun layOut() {
    // Lays out each by-value result struct on one thread: libffi sizes JNA's shared ffi_type without a lock (JNA issue 1752).
    CallbackReference.getFunctionPointer(completeRustBuffer)
    CallbackReference.getFunctionPointer(completeVoid)
  }
}
