package io.biro.cinema

import android.webkit.WebView
import org.json.JSONObject

/** Release source set deliberately contains no gesture or console probe. */
@Suppress("UNUSED_PARAMETER")
internal object BiroStartupGestureProbe {
    fun domFields(enabled: Boolean): String = ""
    fun nativeJavascript(enabled: Boolean): String = ""
    fun touchTargetMarker(enabled: Boolean, result: JSONObject?, webView: WebView): String? = null
    fun migrationPickerLaunch(ok: Boolean) { }
    fun migrationPickerResult(selected: Boolean) { }
    fun migrationRead(ok: Boolean) { }
    fun migrationReply(status: String, delivered: Boolean) { }
    fun allowedConsoleMarker(enabled: Boolean, value: String): String? = null
}
