package io.biro.cinema

import android.webkit.WebView
import android.util.Log
import org.json.JSONObject

/** Synthetic local smoke diagnostics. Compiled into debug builds only. */
internal object BiroStartupGestureProbe {
    fun domFields(enabled: Boolean): String = if (enabled) """
        const ai=document.querySelector('[data-mtab="ai_short_drama"]');
        const rect=visible(ai)?ai.getBoundingClientRect():null;
        if(rect){status.aiX=rect.x+rect.width/2;status.aiY=rect.y+rect.height/2;status.dpr=window.devicePixelRatio||1;}
    """.trimIndent() else ""

    fun nativeJavascript(enabled: Boolean): String = if (enabled) """
        window.addEventListener('error', () => console.warn('BIRO_STARTUP_JS_ERROR'));
        window.addEventListener('unhandledrejection', () => console.warn('BIRO_STARTUP_JS_REJECTION'));
        document.addEventListener('click', e => {
          if (!e.isTrusted) return;
          const mig=e.target && e.target.closest && e.target.closest('[data-migration]');
          if (mig && mig.dataset.migration==='pick') console.warn('BIRO_MIGRATION_JS_PICK_TAP');
          if (mig && mig.dataset.migration==='preview') console.warn('BIRO_MIGRATION_JS_PREVIEW_TAP');
          if (mig && mig.dataset.migration==='apply') console.warn('BIRO_MIGRATION_JS_APPLY_TAP');
          const target=e.target && e.target.closest && e.target.closest('[data-mtab="ai_short_drama"]');
          if (!target) return;
          console.warn('BIRO_STARTUP_JS_AI_TAP');
          [500,1500,3000].forEach(ms => setTimeout(() => {
            const current=document.querySelector('[data-mtab="ai_short_drama"]');
            const main=document.getElementById('appMain');
            if (current && current.classList.contains('active') && main && main.childElementCount>0) console.warn('BIRO_STARTUP_JS_AI_VIEW');
          },ms));
        },true);
    """.trimIndent() else ""

    fun touchTargetMarker(enabled: Boolean, result: JSONObject?, webView: WebView): String? {
        if (!enabled || result == null || result.isNull("aiX") || result.isNull("aiY")) return null
        val cssX=result.optDouble("aiX")
        val cssY=result.optDouble("aiY")
        val dpr=result.optDouble("dpr",1.0)
        if (!cssX.isFinite() || !cssY.isFinite() || !dpr.isFinite() || dpr !in 0.5..8.0) return null
        val px=(cssX*dpr).toInt()
        val py=(cssY*dpr).toInt()
        if (px !in 0 until webView.width || py !in 0 until webView.height) return null
        val loc=IntArray(2)
        webView.getLocationOnScreen(loc)
        val x=loc[0]+px; val y=loc[1]+py
        return if (x >= 0 && y >= 0) "BIRO_STARTUP_AI_TAP_TARGET x=$x y=$y" else null
    }

    // No URI, filename, user contents, nonce, bytes or arbitrary values logged.
    fun migrationPickerLaunch(ok: Boolean) = Log.d("BiroStartup", if (ok) "BIRO_MIGRATION_PICKER_LAUNCHED" else "BIRO_MIGRATION_PICKER_LAUNCH_FAILED")
    fun migrationPickerResult(selected: Boolean) = Log.d("BiroStartup", if (selected) "BIRO_MIGRATION_URI_RETURNED" else "BIRO_MIGRATION_PICKER_CANCELLED")
    fun migrationRead(ok: Boolean) = Log.d("BiroStartup", if (ok) "BIRO_MIGRATION_READ_OK" else "BIRO_MIGRATION_READ_FAILED")
    fun migrationReply(status: String, delivered: Boolean) {
        val event = if (!delivered) "BIRO_MIGRATION_REPLY_FAILED" else when (status) {
            "ok" -> "BIRO_MIGRATION_REPLY_OK"
            "cancelled" -> "BIRO_MIGRATION_REPLY_CANCELLED"
            else -> "BIRO_MIGRATION_REPLY_ERROR"
        }
        Log.d("BiroStartup", event)
    }

    fun allowedConsoleMarker(enabled: Boolean, value: String): String? = if (enabled && value in setOf(
        "BIRO_STARTUP_JS_ERROR", "BIRO_STARTUP_JS_REJECTION",
        "BIRO_STARTUP_JS_AI_TAP", "BIRO_STARTUP_JS_AI_VIEW",
        "BIRO_MIGRATION_JS_PICK_TAP", "BIRO_MIGRATION_JS_PREVIEW_TAP", "BIRO_MIGRATION_JS_APPLY_TAP"
    )) value else null
}
