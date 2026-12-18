package com.codiby.code.assist

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.service.voice.VoiceInteractionSession
import android.service.voice.VoiceInteractionSessionService
import com.codiby.code.MainActivity

/**
 * The assist gesture (long-press home or power, "Hey…" hardware buttons)
 * opens Codiby on its direct chat with the hub's agent: `codiby://assist`
 * reaches JavaScript as a Linking URL (App.tsx).
 */
class CodibyVoiceSessionService : VoiceInteractionSessionService() {
  override fun onNewSession(args: Bundle?): VoiceInteractionSession = AssistSession(this)

  private class AssistSession(context: Context) : VoiceInteractionSession(context) {
    override fun onShow(args: Bundle?, showFlags: Int) {
      super.onShow(args, showFlags)
      val intent = Intent(context, MainActivity::class.java).apply {
        action = Intent.ACTION_VIEW
        data = Uri.parse("codiby://assist")
        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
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
