package com.codiby.code.assist

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.service.voice.VoiceInteractionSession
import android.service.voice.VoiceInteractionSessionService

/**
 * The assist gesture (side key, long-press home) opens Codiby's panel over
 * the current app (AssistActivity): listen, send to the hub's agent, answer.
 */
class CodibyVoiceSessionService : VoiceInteractionSessionService() {
  override fun onNewSession(args: Bundle?): VoiceInteractionSession = AssistSession(this)

  private class AssistSession(context: Context) : VoiceInteractionSession(context) {
    override fun onShow(args: Bundle?, showFlags: Int) {
      super.onShow(args, showFlags)
      // The panel over the current app (AssistActivity), not the full app.
      val intent = Intent(context, AssistActivity::class.java).apply {
        action = Intent.ACTION_VIEW
        data = Uri.parse("codiby://assist")
        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)
      }
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
        startAssistantActivity(intent)
      } else {
        context.startActivity(intent)
      }
      hide()
    }
  }
}
