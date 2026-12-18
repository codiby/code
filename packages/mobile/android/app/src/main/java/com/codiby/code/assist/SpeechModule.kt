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

  @ReactMethod
  fun start(language: String?, promise: Promise) {
    main.post {
      recognizer?.destroy()
      val r = Recognizers.create(context)
      if (r == null) {
        promise.reject("unavailable", "No speech recognizer on this phone")
        return@post
      }
      recognizer = r
      r.setRecognitionListener(object : RecognitionListener {
        override fun onReadyForSpeech(params: Bundle?) = emit("ready")
        override fun onBeginningOfSpeech() = emit("speech")
        override fun onRmsChanged(rmsdB: Float) = emit("level") { it.putDouble("level", rmsdB.toDouble()) }
        override fun onBufferReceived(buffer: ByteArray?) {}
        override fun onEndOfSpeech() = emit("end")
        override fun onError(error: Int) = emit("error") { it.putInt("code", error) }
        override fun onResults(results: Bundle?) = emit("final") { it.putString("text", firstText(results)) }
        override fun onPartialResults(partial: Bundle?) = emit("partial") { it.putString("text", firstText(partial)) }
        override fun onEvent(eventType: Int, params: Bundle?) {}
      })
      val intent = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
        putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
        putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
        if (!language.isNullOrBlank()) putExtra(RecognizerIntent.EXTRA_LANGUAGE, language)
      }
      r.startListening(intent)
      promise.resolve(null)
    }
  }

  @ReactMethod
  fun stop() {
    main.post { recognizer?.stopListening() }
  }

  @ReactMethod
  fun cancel() {
    main.post { recognizer?.destroy(); recognizer = null }
  }

  @ReactMethod fun addListener(eventName: String) {}
  @ReactMethod fun removeListeners(count: Int) {}

  override fun invalidate() {
    main.post { recognizer?.destroy(); recognizer = null }
    super.invalidate()
  }
}
