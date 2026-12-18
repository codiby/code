package com.codiby.code

import com.facebook.react.ReactActivity
import com.facebook.react.defaults.DefaultReactActivityDelegate

/**
 * MainActivity and the assistant panel (assist/AssistActivity.kt) share one
 * React host, and the panel lives in its own task: the system can resume the
 * app before it pauses the panel. React Native asserts that only the current
 * activity pauses the host, so an activity that no longer owns it leaves the
 * pause to the one that does (destroy already ignores it the same way).
 */
class SharedHostDelegate(activity: ReactActivity, component: String, fabric: Boolean) :
    DefaultReactActivityDelegate(activity, component, fabric) {
  override fun onPause() {
    val owner = reactHost?.currentReactContext?.currentActivity
    if (owner == null || owner === plainActivity) super.onPause()
  }
}
