package com.codiby.code.assist

import android.content.Intent
import android.speech.RecognitionService
import android.speech.SpeechRecognizer

/**
 * Android only lists an assistant that also names a speech recognizer. Codiby
 * does its voice work in the app (and on the host), so this one declines,
 * and apps asking it for dictation fall back to their usual error handling.
 */
class CodibyRecognitionService : RecognitionService() {
  override fun onStartListening(recognizerIntent: Intent?, listener: Callback?) {
    listener?.error(SpeechRecognizer.ERROR_CLIENT)
  }

  override fun onCancel(listener: Callback?) {}

  override fun onStopListening(listener: Callback?) {}
}
