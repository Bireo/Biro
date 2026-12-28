package io.biro.cinema

import android.net.Uri
import android.util.Base64
import android.webkit.WebView
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContracts
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import androidx.webkit.JavaScriptReplyProxy
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.util.concurrent.Executors

/**
 * ISOLATED CANDIDATE, not installed. Register in onCreate before STARTED.
 * Only user-selected SAF documents, never a path supplied by a webpage, never
 * the other application's private files, and no storage permissions required.
 */
class MigrationDocuments(private val activity: ComponentActivity) {
    companion object {
        private const val MAX_BYTES = 4 * 1024 * 1024
        private const val ORIGIN = "http://127.0.0.1:18790"
        private const val NAME = "BiroMigrationDocs"
    }

    private val executor = Executors.newSingleThreadExecutor()
    private data class Pending(val id: String, val reply: JavaScriptReplyProxy, val bytes: ByteArray? = null)
    private var opening: Pending? = null
    private var saving: Pending? = null

    private fun emit(p: Pending, status: String, fields: JSONObject = JSONObject()) {
        activity.runOnUiThread {
            try {
                fields.put("id", p.id).put("status", status)
                p.reply.postMessage(fields.toString())
                if (p.bytes == null) BiroStartupGestureProbe.migrationReply(status, true)
            } catch (_: Exception) {
                if (p.bytes == null) BiroStartupGestureProbe.migrationReply(status, false)
                /* page navigated or closed; no retry */
            }
        }
    }

    private fun readBounded(uri: Uri): ByteArray {
        require(uri.scheme == "content")
        return activity.contentResolver.openInputStream(uri)?.use { input ->
            val out = ByteArrayOutputStream()
            val buffer = ByteArray(8192)
            var total = 0
            while (true) {
                val n = input.read(buffer)
                if (n == -1) break
                if (n == 0) continue
                total += n
                require(total <= MAX_BYTES) { "document_too_large" }
                out.write(buffer, 0, n)
            }
            out.toByteArray()
        } ?: error("document_unavailable")
    }

    private val openDocument = activity.registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        val p = opening ?: return@registerForActivityResult
        opening = null
        BiroStartupGestureProbe.migrationPickerResult(uri != null)
        if (uri == null) { emit(p, "cancelled"); return@registerForActivityResult }
        executor.execute {
            try {
                val bytes = readBounded(uri)
                BiroStartupGestureProbe.migrationRead(true)
                emit(p, "ok", JSONObject().put("bytes", Base64.encodeToString(bytes, Base64.NO_WRAP)))
            } catch (_: Exception) {
                // No file name, URI or raw legacy content in logs/errors.
                BiroStartupGestureProbe.migrationRead(false)
                emit(p, "error", JSONObject().put("code", "document_read_failed_or_too_large"))
            }
        }
    }

    private val createDocument = activity.registerForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { uri ->
        val p = saving ?: return@registerForActivityResult
        saving = null
        if (uri == null) { emit(p, "cancelled"); return@registerForActivityResult }
        executor.execute {
            try {
                require(uri.scheme == "content")
                activity.contentResolver.openOutputStream(uri, "wt")?.use { stream ->
                    stream.write(p.bytes ?: error("missing_package"))
                    stream.flush()
                } ?: error("document_unavailable")
                emit(p, "ok")
            } catch (_: Exception) {
                emit(p, "error", JSONObject().put("code", "document_write_failed"))
            }
        }
    }

    private fun isOwnOrigin(uri: Uri): Boolean =
        uri.scheme == "http" && uri.host == "127.0.0.1" && uri.port == 18790 && uri.userInfo == null

    private fun isOwnMainPage(view: WebView, origin: Uri, mainFrame: Boolean): Boolean =
        mainFrame && isOwnOrigin(origin) && view.url?.let { isOwnOrigin(Uri.parse(it)) } == true

    private fun checkSanitized(bytes: ByteArray): Boolean {
        if (bytes.size > MAX_BYTES) return false
        val doc = JSONObject(bytes.toString(Charsets.UTF_8))
        if (doc.keys().asSequence().toSet() != setOf("format","version","source","payload","sha256")) return false
        if (doc.optString("format") != "biro.parallel.migration" || doc.optInt("version") != 1 ||
            !Regex("[0-9a-f]{64}").matches(doc.optString("sha256"))) return false
        val payload = doc.optJSONObject("payload") ?: return false
        if (!setOf("favorites","continueWatching","settings","taste").containsAll(payload.keys().asSequence().toList())) return false
        // Defense-in-depth only. The local backend must still run verify_package:
        // a checksum is not authorization, and the UI sees a sanitized preview.
        fun clean(v: Any?): Boolean = when (v) {
            is JSONObject -> v.keys().asSequence().all { key ->
                !Regex("(?i)(password|token|secret|cookie|credential|replay|url|path|sync_config|^__proto__$)").containsMatchIn(key) &&
                    clean(v.opt(key))
            }
            is JSONArray -> (0 until v.length()).all { clean(v.opt(it)) }
            else -> true
        }
        return clean(payload)
    }

    fun install(view: WebView): Boolean {
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) return false
        // AndroidX origin-restricted WebMessageListener, not a global
        // addJavascriptInterface exposed to arbitrary frames.
        WebViewCompat.addWebMessageListener(view, NAME, setOf(ORIGIN)) { w, message, origin, isMainFrame, reply ->
            if (!isOwnMainPage(w, origin, isMainFrame)) return@addWebMessageListener
            val raw = runCatching { message.data }.getOrNull() ?: return@addWebMessageListener
            if (raw.length > MAX_BYTES * 2) return@addWebMessageListener
            val obj = try { JSONObject(raw) } catch (_: Exception) { return@addWebMessageListener }
            val id = obj.optString("id")
            if (!Regex("[a-zA-Z0-9_-]{1,64}").matches(id)) return@addWebMessageListener
            val p = Pending(id, reply)
            if (opening != null || saving != null) { emit(p, "error", JSONObject().put("code","picker_busy")); return@addWebMessageListener }
            when (obj.optString("action")) {
                "pick_legacy" -> {
                    opening = p
                    try {
                        openDocument.launch(arrayOf("application/json", "text/plain"))
                        BiroStartupGestureProbe.migrationPickerLaunch(true)
                    } catch (_: Exception) {
                        BiroStartupGestureProbe.migrationPickerLaunch(false)
                        opening = null
                        emit(p, "error", JSONObject().put("code","picker_unavailable"))
                    }
                }
                "save_sanitized" -> {
                    val bytes = try { Base64.decode(obj.getString("bytes"), Base64.DEFAULT) } catch (_: Exception) { ByteArray(0) }
                    if (!(try { checkSanitized(bytes) } catch (_: Exception) { false })) {
                        emit(p, "error", JSONObject().put("code","invalid_sanitized_package")); return@addWebMessageListener
                    }
                    saving = p.copy(bytes = bytes)
                    try { createDocument.launch("biro-parallel-migration.json") }
                    catch (_: Exception) { saving = null; emit(p, "error", JSONObject().put("code","picker_unavailable")) }
                }
                else -> emit(p, "error", JSONObject().put("code","invalid_action"))
            }
        }
        return true
    }

    fun close(view: WebView) {
        opening?.let { emit(it, "cancelled") }
        saving?.let { emit(it, "cancelled") }
        opening = null; saving = null
        if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) {
            runCatching { WebViewCompat.removeWebMessageListener(view, NAME) }
        }
        executor.shutdownNow()
    }
}
