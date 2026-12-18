package com.codiby.code.assist

import android.os.Bundle
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import com.facebook.react.bridge.Promise
import com.facebook.react.bridge.ReactApplicationContext
import com.facebook.react.bridge.ReactContextBaseJavaModule
import com.facebook.react.bridge.ReactMethod
import java.util.Locale
import java.util.UUID

/**
 * Reads the agent's reply aloud in the voice panel (src/assist/AssistApp.tsx),
 * with the phone's text-to-speech. `speak` resolves when it finishes or is
 * stopped, so the panel knows when to listen again.
 */
class TtsModule(context: ReactApplicationContext) : ReactContextBaseJavaModule(context) {
  private var tts: TextToSpeech? = null
  private var ready = false
  private val waiting = mutableListOf<() -> Unit>()
  private val pending = mutableMapOf<String, Promise>()

  override fun getName() = "CodibyTts"

  private fun engine(then: (TextToSpeech) -> Unit) {
    val current = tts
    if (current != null && ready) return then(current)
    waiting += { tts?.let(then) }
    if (current != null) return
    tts = TextToSpeech(reactApplicationContext) { status ->
      ready = status == TextToSpeech.SUCCESS
      val queued = waiting.toList()
      waiting.clear()
      if (ready) queued.forEach { it() } else synchronized(pending) { pending.values.forEach { it.resolve(false) }; pending.clear() }
    }.apply {
      setOnUtteranceProgressListener(object : UtteranceProgressListener() {
        override fun onStart(utteranceId: String?) {}
        override fun onDone(utteranceId: String?) = finish(utteranceId, true)
        override fun onStop(utteranceId: String?, interrupted: Boolean) = finish(utteranceId, false)
        @Deprecated("Deprecated in Java")
        override fun onError(utteranceId: String?) = finish(utteranceId, false)
      })
    }
  }

  private fun finish(id: String?, done: Boolean) {
    val promise = synchronized(pending) { pending.remove(id ?: return) }
    promise?.resolve(done)
  }

  /** Resolves true when it was read to the end, false when stopped or impossible. */
  @ReactMethod
  fun speak(text: String, language: String?, promise: Promise) {
    val id = UUID.randomUUID().toString()
    synchronized(pending) { pending[id] = promise }
    engine { engine ->
      if (!language.isNullOrBlank()) {
        val locale = Locale.forLanguageTag(language)
        if (engine.isLanguageAvailable(locale) >= TextToSpeech.LANG_AVAILABLE) engine.language = locale
      }
      engine.speak(text, TextToSpeech.QUEUE_FLUSH, Bundle(), id)
    }
  }

  @ReactMethod
  fun stop() {
    tts?.stop()
    synchronized(pending) { pending.values.forEach { it.resolve(false) }; pending.clear() }
  }

  override fun invalidate() {
    tts?.shutdown()
    tts = null
    ready = false
    super.invalidate()
  }
}
