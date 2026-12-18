package com.codiby.code.assist

import com.facebook.react.ReactActivity
import com.facebook.react.ReactActivityDelegate
import com.facebook.react.defaults.DefaultNewArchitectureEntryPoint.fabricEnabled
import com.facebook.react.defaults.DefaultReactActivityDelegate

/**
 * The assistant panel over whatever app is open (side key / long-press home):
 * a translucent window whose content is the `CodibyAssist` component
 * (src/assist/AssistApp.tsx).
 */
class AssistActivity : ReactActivity() {
  override fun getMainComponentName() = "CodibyAssist"

  /**
   * Over the lock screen only when the owner turned it on (Settings → Phone
   * assistant). Locked, approvals ask for the fingerprint first
   * ([AssistModule.unlock]).
   */
  override fun onCreate(savedInstanceState: android.os.Bundle?) {
    super.onCreate(savedInstanceState)
    if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.O_MR1) {
      setShowWhenLocked(AssistModule.whenLocked(this))
    }
  }
  override fun createReactActivityDelegate(): ReactActivityDelegate =
      com.codiby.code.SharedHostDelegate(this, mainComponentName, fabricEnabled)
}
