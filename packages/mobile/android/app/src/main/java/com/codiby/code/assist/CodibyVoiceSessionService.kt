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
    private val main = android.os.Handler(android.os.Looper.getMainLooper())
    private val hideLater = Runnable { hide() }

    override fun onCreate() {
      super.onCreate()
      // The session's own window stays up (empty) until the screen arrives:
      // it must not take the panel's touches or keyboard.
      window?.window?.addFlags(
          android.view.WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE or
              android.view.WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE,
      )
    }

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
      // The screen under the panel (text, screenshot) arrives after onShow and
      // only while the session is shown: hide once it is in, or in 3 s.
      if (showFlags and (SHOW_WITH_ASSIST or SHOW_WITH_SCREENSHOT) != 0) {
        main.postDelayed(hideLater, 3_000)
      } else {
        hide()
      }
    }

    @Deprecated("Replaced by onHandleAssist(AssistState) on API 29+, which calls this for the main window")
    override fun onHandleAssist(data: Bundle?, structure: android.app.assist.AssistStructure?, content: android.app.assist.AssistContent?) {
      if (structure != null) {
        AssistContext.capture(structure) { pkg ->
          runCatching { context.packageManager.getApplicationLabel(context.packageManager.getApplicationInfo(pkg, 0)).toString() }
              .getOrDefault(pkg)
        }
      }
      main.removeCallbacks(hideLater)
      main.postDelayed(hideLater, 600) // the screenshot usually follows right after
    }

    override fun onHandleScreenshot(screenshot: android.graphics.Bitmap?) {
      if (screenshot != null) AssistContext.screenshot(screenshot)
      main.removeCallbacks(hideLater)
      hide()
    }
  }
}
