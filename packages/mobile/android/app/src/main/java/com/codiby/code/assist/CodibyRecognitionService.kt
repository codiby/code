package com.codiby.code.assist

import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.speech.RecognitionListener
import android.speech.RecognitionService
import android.speech.SpeechRecognizer

/**
 * Android only lists an assistant that also names a speech recognizer, and
 * may make it the phone's default when Codiby becomes the assistant. So it
 * must work for every app's voice typing: it forwards each request to a real
 * recognizer ([Recognizers]) and relays the results.
 */
class CodibyRecognitionService : RecognitionService() {
  private val main = Handler(Looper.getMainLooper())
  private var delegate: SpeechRecognizer? = null

  override fun onStartListening(recognizerIntent: Intent?, listener: Callback?) {
    if (listener == null) return
    main.post {
      delegate?.destroy()
      val recognizer = Recognizers.create(this)
      if (recognizer == null) {
        listener.error(SpeechRecognizer.ERROR_CLIENT)
        return@post
      }
      delegate = recognizer
      recognizer.setRecognitionListener(object : RecognitionListener {
        override fun onReadyForSpeech(params: Bundle?) = listener.readyForSpeech(params ?: Bundle())
        override fun onBeginningOfSpeech() = listener.beginningOfSpeech()
        override fun onRmsChanged(rmsdB: Float) = listener.rmsChanged(rmsdB)
        override fun onBufferReceived(buffer: ByteArray?) { if (buffer != null) listener.bufferReceived(buffer) }
        override fun onEndOfSpeech() = listener.endOfSpeech()
        override fun onError(error: Int) = listener.error(error)
        override fun onResults(results: Bundle?) = listener.results(results ?: Bundle())
        override fun onPartialResults(partialResults: Bundle?) = listener.partialResults(partialResults ?: Bundle())
        override fun onEvent(eventType: Int, params: Bundle?) {}
      })
      recognizer.startListening(recognizerIntent ?: Intent())
    }
  }

  override fun onCancel(listener: Callback?) {
    main.post { delegate?.cancel() }
  }

  override fun onStopListening(listener: Callback?) {
    main.post { delegate?.stopListening() }
  }

  override fun onDestroy() {
    main.post { delegate?.destroy(); delegate = null }
    super.onDestroy()
  }
}
