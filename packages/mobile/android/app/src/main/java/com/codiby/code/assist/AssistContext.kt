package com.codiby.code.assist

import android.app.assist.AssistStructure
import android.graphics.Bitmap
import android.util.Base64
import java.io.ByteArrayOutputStream

/**
 * The screen the user was on when they opened the assistant, as Android
 * hands it to the digital assistant (CodibyVoiceSessionService): the app, its
 * text, and a screenshot when "Use screenshot" is on. The panel covers that
 * screen afterwards, so this is the only way an agent can see "this".
 * In memory only, and only the last one.
 */
object AssistContext {
  class Captured(
      val packageName: String,
      val appLabel: String,
      val text: String,
      val at: Long,
      @Volatile var screenshot: String? = null,
  )

  @Volatile var latest: Captured? = null
    private set

  private const val MAX_CHARS = 20_000

  fun capture(structure: AssistStructure, label: (String) -> String) {
    val pkg = structure.activityComponent?.packageName ?: ""
    val lines = mutableListOf<String>()
    var size = 0
    fun walk(node: AssistStructure.ViewNode) {
      if (size > MAX_CHARS) return
      if (node.visibility == android.view.View.VISIBLE) {
        val parts = listOfNotNull(
            node.text?.toString()?.trim()?.takeIf { it.isNotEmpty() },
            node.contentDescription?.toString()?.trim()?.takeIf { it.isNotEmpty() && it != node.text?.toString()?.trim() },
            node.hint?.trim()?.takeIf { it.isNotEmpty() && node.text.isNullOrBlank() }?.let { "[$it]" },
            node.webDomain?.let { "<$it>" },
        )
        if (parts.isNotEmpty()) {
          val line = parts.joinToString(" · ")
          if (lines.lastOrNull() != line) {
            lines += line
            size += line.length
          }
        }
      }
      for (i in 0 until node.childCount) walk(node.getChildAt(i))
    }
    for (i in 0 until structure.windowNodeCount) walk(structure.getWindowNodeAt(i).rootViewNode)
    latest = Captured(pkg, if (pkg.isEmpty()) "unknown app" else label(pkg), lines.joinToString("\n").take(MAX_CHARS), System.currentTimeMillis())
  }

  /** The screenshot comes separately; it joins the capture it belongs to. */
  fun screenshot(bitmap: Bitmap) {
    val scale = minOf(1f, 1080f / maxOf(bitmap.width, bitmap.height))
    val scaled = if (scale < 1f) Bitmap.createScaledBitmap(bitmap, (bitmap.width * scale).toInt(), (bitmap.height * scale).toInt(), true) else bitmap
    val out = ByteArrayOutputStream()
    scaled.compress(Bitmap.CompressFormat.JPEG, 70, out)
    val data = Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP)
    val current = latest
    if (current != null && System.currentTimeMillis() - current.at < 10_000) current.screenshot = data
    else latest = Captured("", "unknown app", "", System.currentTimeMillis(), data)
  }
}
