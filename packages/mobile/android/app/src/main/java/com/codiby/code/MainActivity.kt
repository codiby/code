package com.codiby.code

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import com.facebook.react.ReactActivity
import com.facebook.react.ReactActivityDelegate
import com.facebook.react.defaults.DefaultNewArchitectureEntryPoint.fabricEnabled
import com.facebook.react.defaults.DefaultReactActivityDelegate

class MainActivity : ReactActivity() {
  private var wasPaused = false

  /**
   * Returns the name of the main component registered from JavaScript. This is used to schedule
   * rendering of the component.
   */
  override fun getMainComponentName(): String = "CodibyCode"

  /**
   * Returns the instance of the [ReactActivityDelegate]. We use [DefaultReactActivityDelegate]
   * which allows you to enable New Architecture with a single boolean flags [fabricEnabled]
   */
  override fun createReactActivityDelegate(): ReactActivityDelegate =
      com.codiby.code.SharedHostDelegate(this, mainComponentName, fabricEnabled)

  /**
   * The assist gesture can arrive as ACTION_ASSIST (no URL); JavaScript only
   * sees Linking URLs, so it becomes `codiby://assist` (App.tsx opens the
   * direct chat with the hub's agent).
   */
  private fun withAssistUrl(intent: Intent?): Intent? {
    if (intent?.action == Intent.ACTION_ASSIST && intent.data == null) {
      intent.data = Uri.parse("codiby://assist")
    }
    return intent
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    withAssistUrl(intent)
    super.onCreate(savedInstanceState)
  }

  override fun onNewIntent(intent: Intent) {
    withAssistUrl(intent)
    super.onNewIntent(intent)
  }

  override fun onPause() {
    wasPaused = true
    super.onPause()
  }

  /**
   * In the front is where Android always lets Phone access take the
   * foreground; after a reboot the service could not do it on its own.
   *
   * Also evicts idle pooled HTTP sockets after returning from background/Doze
   * so the first probe never reuses a NAT-dropped HTTP/2 connection.
   */
  override fun onResume() {
    super.onResume()
    if (wasPaused) {
      wasPaused = false
      MobileHttpClient.evictIdle()
    }
    com.codiby.code.agent.PhoneAgentService.instance?.ensureKeepAlive()
  }
}
