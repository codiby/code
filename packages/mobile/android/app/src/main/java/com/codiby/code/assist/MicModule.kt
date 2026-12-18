package com.codiby.code.assist

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.util.Base64
import com.facebook.react.bridge.Arguments
import com.facebook.react.bridge.Promise
import com.facebook.react.bridge.ReactApplicationContext
import com.facebook.react.bridge.ReactContextBaseJavaModule
import com.facebook.react.bridge.ReactMethod
import com.facebook.react.modules.core.DeviceEventManagerModule
import kotlin.math.sqrt

/**
 * Raw microphone audio for the host's dictation (Deepgram, the desktop's
 * engine): little-endian PCM16 mono in 100 ms chunks, base64, with the RMS
 * level, as `codibyMic` events. The caller sends them to `/dictation/ws`.
 */
class MicModule(private val context: ReactApplicationContext) : ReactContextBaseJavaModule(context) {
  @Volatile private var running = false
  private var thread: Thread? = null

  override fun getName() = "CodibyMic"

  private fun emit(type: String, fill: (com.facebook.react.bridge.WritableMap) -> Unit = {}) {
    if (!context.hasActiveReactInstance()) return
    val map = Arguments.createMap().apply { putString("type", type); fill(this) }
    context.getJSModule(DeviceEventManagerModule.RCTDeviceEventEmitter::class.java).emit("codibyMic", map)
  }

  @SuppressLint("MissingPermission") // JS asks for RECORD_AUDIO first.
  @ReactMethod
  fun start(sampleRate: Int, promise: Promise) {
    if (running) { promise.resolve(null); return }
    val minBuffer = AudioRecord.getMinBufferSize(sampleRate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
    val chunk = sampleRate / 10 * 2 // 100 ms of PCM16
    val record = try {
      AudioRecord(MediaRecorder.AudioSource.VOICE_RECOGNITION, sampleRate, AudioFormat.CHANNEL_IN_MONO,
          AudioFormat.ENCODING_PCM_16BIT, maxOf(minBuffer, chunk * 4))
    } catch (e: Exception) {
      promise.reject("mic", e.message); return
    }
    if (record.state != AudioRecord.STATE_INITIALIZED) {
      record.release(); promise.reject("mic", "The microphone is not available"); return
    }
    running = true
    record.startRecording()
    thread = Thread {
      val buffer = ByteArray(chunk)
      while (running) {
        val n = record.read(buffer, 0, buffer.size)
        if (n <= 0) continue
        var sum = 0.0
        var i = 0
        while (i + 1 < n) {
          val s = ((buffer[i + 1].toInt() shl 8) or (buffer[i].toInt() and 0xff)).toShort().toDouble()
          sum += s * s
          i += 2
        }
        val rms = sqrt(sum / (n / 2).coerceAtLeast(1)) / 32768.0
        val data = Base64.encodeToString(buffer, 0, n, Base64.NO_WRAP)
        emit("data") { it.putString("data", data); it.putDouble("level", rms) }
      }
      record.stop()
      record.release()
      emit("stopped")
    }.also { it.start() }
    promise.resolve(null)
  }

  @ReactMethod
  fun stop() {
    running = false
  }

  @ReactMethod fun addListener(eventName: String) {}
  @ReactMethod fun removeListeners(count: Int) {}

  override fun invalidate() {
    running = false
    super.invalidate()
  }
}
