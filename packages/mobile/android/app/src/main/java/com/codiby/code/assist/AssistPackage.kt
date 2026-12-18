package com.codiby.code.assist

import com.facebook.react.ReactPackage
import com.facebook.react.bridge.NativeModule
import com.facebook.react.bridge.ReactApplicationContext
import com.facebook.react.bridge.ReactContextBaseJavaModule
import com.facebook.react.bridge.ReactMethod
import com.facebook.react.uimanager.ViewManager

/** Lets the assistant panel (AssistActivity) close itself from JavaScript. */
class AssistModule(private val context: ReactApplicationContext) : ReactContextBaseJavaModule(context) {
  override fun getName() = "CodibyAssist"

  @ReactMethod
  fun close() {
    val activity = context.currentActivity
    if (activity is AssistActivity) activity.runOnUiThread { activity.finishAndRemoveTask() }
  }

  /** Leaves the panel for the full app, on a session (codiby://open?...). */
  @ReactMethod
  fun openInApp(url: String) {
    val activity = context.currentActivity ?: return
    val intent = android.content.Intent(android.content.Intent.ACTION_VIEW, android.net.Uri.parse(url)).apply {
      setClass(context, com.codiby.code.MainActivity::class.java)
      addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)
    }
    activity.startActivity(intent)
    if (activity is AssistActivity) activity.runOnUiThread { activity.finishAndRemoveTask() }
  }
}

class AssistPackage : ReactPackage {
  override fun createNativeModules(context: ReactApplicationContext): List<NativeModule> =
      listOf(SpeechModule(context), MicModule(context), AssistModule(context))

  override fun createViewManagers(context: ReactApplicationContext): List<ViewManager<*, *>> = emptyList()
}
