package io.biro.cinema

import android.webkit.WebView
import org.json.JSONObject

/** Release source set deliberately contains no gesture or console probe. */
@Suppress("UNUSED_PARAMETER")
internal object BiroStartupGestureProbe {
    fun domFields(enabled: Boolean): String = ""
    fun nativeJavascript(enabled: Boolean): String = ""
    fun touchTargetMarker(enabled: Boolean, result: JSONObject?, webView: WebView): String? = null
    fun allowedConsoleMarker(enabled: Boolean, value: String): String? = null
}
