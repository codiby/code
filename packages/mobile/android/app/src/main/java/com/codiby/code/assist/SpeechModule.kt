package com.codiby.code.assist

import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import com.facebook.react.bridge.Arguments
import com.facebook.react.bridge.Promise
import com.facebook.react.bridge.ReactApplicationContext
import com.facebook.react.bridge.ReactContextBaseJavaModule
import com.facebook.react.bridge.ReactMethod
import com.facebook.react.modules.core.DeviceEventManagerModule

/**
 * Android speech recognition for the app (src/voice/): partial and final
 * text, the sound level for the listening animation, and errors, as
 * `codibySpeech` events. Uses a real recognizer, never Codiby's own.
 */
class SpeechModule(private val context: ReactApplicationContext) : ReactContextBaseJavaModule(context) {
  private val main = Handler(Looper.getMainLooper())
  private var recognizer: SpeechRecognizer? = null

  override fun getName() = "CodibySpeech"

  private fun emit(type: String, fill: (com.facebook.react.bridge.WritableMap) -> Unit = {}) {
    if (!context.hasActiveReactInstance()) return
    val map = Arguments.createMap().apply { putString("type", type); fill(this) }
    context.getJSModule(DeviceEventManagerModule.RCTDeviceEventEmitter::class.java).emit("codibySpeech", map)
  }

  private fun firstText(bundle: Bundle?): String =
      bundle?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull().orEmpty()

  @ReactMethod
  fun isAvailable(promise: Promise) {
    main.post { promise.resolve(Recognizers.create(context)?.also { it.destroy() } != null) }
  }

  /** The language of the session in progress, for the one retry. */
  private var language: String? = null
  private var retried = false

  private fun listener(r: SpeechRecognizer) = object : RecognitionListener {
    override fun onReadyForSpeech(params: Bundle?) = emit("ready")
    override fun onBeginningOfSpeech() = emit("speech")
    override fun onRmsChanged(rmsdB: Float) = emit("level") { it.putDouble("level", rmsdB.toDouble()) }
    override fun onBufferReceived(buffer: ByteArray?) {}
    override fun onEndOfSpeech() = emit("end")
    override fun onError(error: Int) {
      if (recognizer !== r) return
      // The recognition service can still be unbinding from the last
      // session: the new one is cut off (11) or refused (5, 8). One fresh
      // recognizer a moment later almost always gets through.
      if (!retried && (error == SpeechRecognizer.ERROR_SERVER_DISCONNECTED ||
              error == SpeechRecognizer.ERROR_CLIENT ||
              error == SpeechRecognizer.ERROR_RECOGNIZER_BUSY)) {
        retried = true
        r.destroy()
        recognizer = null
        main.postDelayed({ listen() }, 300)
        return
      }
      emit("error") { it.putInt("code", error) }
    }
    override fun onResults(results: Bundle?) = emit("final") { it.putString("text", firstText(results)) }
    override fun onPartialResults(partial: Bundle?) = emit("partial") { it.putString("text", firstText(partial)) }
    override fun onEvent(eventType: Int, params: Bundle?) {}
  }

  /** Starts listening on the recognizer that is already bound, or a new one. */
  private fun listen(): Boolean {
    val r = recognizer ?: Recognizers.create(context)?.also {
      recognizer = it
      it.setRecognitionListener(listener(it))
    } ?: return false
    val intent = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
      putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
      putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
      language?.let { putExtra(RecognizerIntent.EXTRA_LANGUAGE, it) }
    }
    r.startListening(intent)
    return true
  }

  /**
   * Reuses one recognizer across sessions: destroying it and binding a new
   * one right away met the service still unbinding, and the new session died
   * with error 11.
   */
  @ReactMethod
  fun start(language: String?, promise: Promise) {
    main.post {
      this.language = language?.takeIf { it.isNotBlank() }
      retried = false
      recognizer?.cancel()
      if (listen()) promise.resolve(null)
      else promise.reject("unavailable", "No speech recognizer on this phone")
    }
  }

  @ReactMethod
  fun stop() {
    main.post { recognizer?.stopListening() }
  }

  @ReactMethod
  fun cancel() {
    main.post { recognizer?.cancel() }
  }

  @ReactMethod fun addListener(eventName: String) {}
  @ReactMethod fun removeListeners(count: Int) {}

  override fun invalidate() {
    main.post { recognizer?.destroy(); recognizer = null }
    super.invalidate()
  }
}
