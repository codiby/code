package com.codiby.code.assist

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Build
import android.speech.RecognitionService
import android.speech.SpeechRecognizer

/**
 * A real speech recognizer that is never Codiby's own: being the digital
 * assistant can make [CodibyRecognitionService] the system default, and it
 * only forwards here. On-device recognition when the phone has it, else
 * Google's service, else whatever else is installed.
 */
object Recognizers {
  private const val GOOGLE_PACKAGE = "com.google.android.googlequicksearchbox"

  fun create(context: Context): SpeechRecognizer? {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
        SpeechRecognizer.isOnDeviceRecognitionAvailable(context)) {
      return SpeechRecognizer.createOnDeviceSpeechRecognizer(context)
    }
    val other = context.packageManager
        .queryIntentServices(Intent(RecognitionService.SERVICE_INTERFACE), 0)
        .map { ComponentName(it.serviceInfo.packageName, it.serviceInfo.name) }
        .filter { it.packageName != context.packageName }
    val chosen = other.firstOrNull { it.packageName == GOOGLE_PACKAGE } ?: other.firstOrNull()
    return chosen?.let { SpeechRecognizer.createSpeechRecognizer(context, it) }
  }
}
