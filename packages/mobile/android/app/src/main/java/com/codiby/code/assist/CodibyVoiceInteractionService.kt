package com.codiby.code.assist

import android.content.Intent
import android.net.Uri
import android.service.voice.VoiceInteractionService

/**
 * Makes Codiby eligible as the phone's digital assistant (Settings → Apps →
 * Default apps → Digital assistant app). The system binds it while Codiby
 * holds the role; the work happens in [CodibyVoiceSessionService].
 */
class CodibyVoiceInteractionService : VoiceInteractionService() {
  /**
   * The assistant asked for from the lock screen. The panel shows over it only
   * with Settings → Use while locked on (AssistActivity reads the switch).
   */
  override fun onLaunchVoiceAssistFromKeyguard() {
    startActivity(Intent(this, AssistActivity::class.java).apply {
      action = Intent.ACTION_VIEW
      data = Uri.parse("codiby://assist")
      addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)
    })
  }
}
