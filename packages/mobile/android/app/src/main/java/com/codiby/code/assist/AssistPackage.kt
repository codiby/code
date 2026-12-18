package com.codiby.code.assist

import com.facebook.react.ReactPackage
import com.facebook.react.bridge.NativeModule
import com.facebook.react.bridge.Promise
import com.facebook.react.bridge.ReactApplicationContext
import com.facebook.react.bridge.ReactContextBaseJavaModule
import com.facebook.react.bridge.ReactMethod
import com.facebook.react.uimanager.ViewManager

/** Lets the assistant panel (AssistActivity) close itself, leave for the app and unlock. */
class AssistModule(private val context: ReactApplicationContext) : ReactContextBaseJavaModule(context) {
  override fun getName() = "CodibyAssist"

  companion object {
    private const val PREFS = "codiby_assist"
    private const val WHEN_LOCKED = "when_locked"

    /** Whether the panel may open over the lock screen. */
    fun whenLocked(context: android.content.Context): Boolean =
        context.getSharedPreferences(PREFS, android.content.Context.MODE_PRIVATE).getBoolean(WHEN_LOCKED, false)
  }

  @ReactMethod
  fun getWhenLocked(promise: Promise) {
    promise.resolve(whenLocked(context))
  }

  @ReactMethod
  fun setWhenLocked(enabled: Boolean, promise: Promise) {
    context.getSharedPreferences(PREFS, android.content.Context.MODE_PRIVATE).edit().putBoolean(WHEN_LOCKED, enabled).apply()
    promise.resolve(null)
  }

  /** The app under the panel when the assistant opened (AssistContext), if it was captured just now. */
  @ReactMethod
  fun screenApp(promise: Promise) {
    val latest = AssistContext.latest
    promise.resolve(
        if (latest != null && latest.packageName.isNotEmpty() && System.currentTimeMillis() - latest.at < 15_000) latest.appLabel else null,
    )
  }

  /** Whether Codiby may change Do Not Disturb (Settings → Phone tools). */
  @ReactMethod
  fun dndAllowed(promise: Promise) {
    val notifications = context.getSystemService(android.content.Context.NOTIFICATION_SERVICE) as android.app.NotificationManager
    promise.resolve(notifications.isNotificationPolicyAccessGranted)
  }

  @ReactMethod
  fun isLocked(promise: Promise) {
    val keyguard = context.getSystemService(android.content.Context.KEYGUARD_SERVICE) as android.app.KeyguardManager
    promise.resolve(keyguard.isKeyguardLocked)
  }

  /**
   * Asks for the fingerprint (or PIN) over the panel and resolves whether the
   * phone was unlocked. Already unlocked resolves true at once.
   */
  @ReactMethod
  fun unlock(promise: Promise) {
    val activity = context.currentActivity
    val keyguard = context.getSystemService(android.content.Context.KEYGUARD_SERVICE) as android.app.KeyguardManager
    if (!keyguard.isKeyguardLocked) return promise.resolve(true)
    if (activity == null || android.os.Build.VERSION.SDK_INT < android.os.Build.VERSION_CODES.O) {
      return promise.resolve(false)
    }
    activity.runOnUiThread {
      keyguard.requestDismissKeyguard(activity, object : android.app.KeyguardManager.KeyguardDismissCallback() {
        override fun onDismissSucceeded() { promise.resolve(true) }
        override fun onDismissCancelled() { promise.resolve(false) }
        override fun onDismissError() { promise.resolve(false) }
      })
    }
  }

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
      listOf(SpeechModule(context), MicModule(context), AssistModule(context), TtsModule(context))

  override fun createViewManagers(context: ReactApplicationContext): List<ViewManager<*, *>> = emptyList()
}
