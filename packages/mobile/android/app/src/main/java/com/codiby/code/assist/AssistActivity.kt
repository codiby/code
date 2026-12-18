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
  override fun createReactActivityDelegate(): ReactActivityDelegate =
      com.codiby.code.SharedHostDelegate(this, mainComponentName, fabricEnabled)
}
