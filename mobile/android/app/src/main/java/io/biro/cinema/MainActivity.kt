package io.biro.cinema

import android.annotation.SuppressLint
import android.app.PictureInPictureParams
import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.util.Base64
import android.util.Rational
import android.view.HapticFeedbackConstants
import android.view.View
import android.webkit.JavascriptInterface
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import androidx.activity.OnBackPressedCallback
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.FileProvider
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.text.TextRecognition
import com.google.mlkit.vision.text.chinese.ChineseTextRecognizerOptions
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.util.concurrent.Executors

class MainActivity : AppCompatActivity() {

    private lateinit var webView: WebView
    private lateinit var rootContainer: FrameLayout
    private val ioExecutor = Executors.newSingleThreadExecutor()
    private val ocrExecutor = Executors.newSingleThreadExecutor()
    private var textRecognizerInitialized = false
    private val textRecognizer by lazy {
        textRecognizerInitialized = true
        TextRecognition.getClient(ChineseTextRecognizerOptions.Builder().build())
    }
    private var lastBackTapMs: Long = 0
    private var isPlayerOpen: Boolean = false
    private var playbackRunning = false
    private lateinit var platformMonitor: BiroPlatformMonitor
    private var backendPort = 0
    private fun isBackendPage(url: String?): Boolean {
        val u = url?.let { Uri.parse(it) } ?: return false
        return backendPort > 0 && u.scheme == "http" && u.host == "127.0.0.1" && u.port == backendPort
    }
    private var isDarkTheme: Boolean = true
    private var pipAspectW: Int = 16
    private var pipAspectH: Int = 9
    private var multicastLock: WifiManager.MulticastLock? = null

    companion object {
        private const val ASSET_VERSION = "1.0.16-r1"
    }

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        WindowCompat.setDecorFitsSystemWindows(window, false)
        window.statusBarColor = Color.TRANSPARENT
        window.navigationBarColor = Color.TRANSPARENT
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            window.isNavigationBarContrastEnforced = false
        }
        applySystemBars(dark = true, immersive = false)

        rootContainer = FrameLayout(this).apply {
            setBackgroundColor(Color.parseColor("#050608"))
        }

        webView = WebView(this).apply {
            setBackgroundColor(Color.parseColor("#050608"))
            overScrollMode = View.OVER_SCROLL_NEVER
            isVerticalScrollBarEnabled = false
            isHorizontalScrollBarEnabled = false
            isLongClickable = false
            isHapticFeedbackEnabled = true
            setOnLongClickListener { true }
            settings.apply {
                javaScriptEnabled = true
                domStorageEnabled = true
                databaseEnabled = true
                mediaPlaybackRequiresUserGesture = false
                allowFileAccess = true
                allowContentAccess = true
                mixedContentMode = WebSettings.MIXED_CONTENT_COMPATIBILITY_MODE
                useWideViewPort = true
                loadWithOverviewMode = true
                setSupportZoom(false)
                builtInZoomControls = false
                displayZoomControls = false
                cacheMode = WebSettings.LOAD_DEFAULT
            }
            addJavascriptInterface(AndroidBridge(), "BiroAndroidBridge")
            webViewClient = object : WebViewClient() {
                override fun onPageStarted(view: WebView?, url: String?, favicon: Bitmap?) {
                    super.onPageStarted(view, url, favicon)
                    // A new page cannot inherit the previous HTML player's PiP intent.
                    isPlayerOpen = false
                    playbackRunning = false
                    updatePipParams()
                }

                override fun onPageFinished(view: WebView?, url: String?) {
                    super.onPageFinished(view, url)
                    if (!isBackendPage(url)) return
                    injectNativeBootstrap()
                    platformMonitor.publish(force = true)
                    pushSafeAreaInsets()
                }

                override fun shouldOverrideUrlLoading(
                    view: WebView?,
                    request: WebResourceRequest?,
                ): Boolean {
                    return !isBackendPage(request?.url?.toString())
                }
            }
            webChromeClient = WebChromeClient()
        }

        rootContainer.addView(
            webView,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT,
            ),
        )
        setContentView(rootContainer)

        ViewCompat.setOnApplyWindowInsetsListener(rootContainer) { _, insets ->
            pushSafeAreaInsets(insets)
            insets
        }

        onBackPressedDispatcher.addCallback(
            this,
            object : OnBackPressedCallback(true) {
                override fun handleOnBackPressed() {
                    webView.evaluateJavascript(
                        "(function(){return Boolean(window.__biroHandleBack && window.__biroHandleBack());})()",
                    ) { result ->
                        if (result != "true") {
                            val now = System.currentTimeMillis()
                            if (now - lastBackTapMs < 1800) {
                                finish()
                            } else {
                                lastBackTapMs = now
                                webView.evaluateJavascript(
                                    "window.dispatchEvent(new CustomEvent('biro-toast',{detail:'再按一次退出 Biro'}));",
                                    null,
                                )
                            }
                        }
                    }
                }
            },
        )

        platformMonitor = BiroPlatformMonitor(this) { payload ->
            if (isBackendPage(webView.url)) {
                webView.evaluateJavascript("window.__BIRO_PLATFORM_SNAPSHOT__=$payload;window.dispatchEvent(new CustomEvent('biro-platform-snapshot',{detail:window.__BIRO_PLATFORM_SNAPSHOT__}));", null)
            }
        }
        platformMonitor.start()
        bootRustServer()
        acquireMulticastLock()
    }

    private fun acquireMulticastLock() {
        try {
            val wm = applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager ?: return
            val lock = wm.createMulticastLock("BiroDLNALock").apply {
                setReferenceCounted(false)
                acquire()
            }
            multicastLock = lock
        } catch (_: Throwable) {
        }
    }

    override fun onResume() {
        super.onResume()
        if (::platformMonitor.isInitialized) platformMonitor.phase("active")
    }

    override fun onPause() {
        if (::platformMonitor.isInitialized) platformMonitor.phase("inactive")
        super.onPause()
    }

    override fun onStop() {
        if (::platformMonitor.isInitialized) platformMonitor.phase("background")
        super.onStop()
    }

    override fun onDestroy() {
        if (::platformMonitor.isInitialized) platformMonitor.close()
        ioExecutor.shutdown()
        try {
            multicastLock?.takeIf { it.isHeld }?.release()
        } catch (_: Throwable) {
        }
        try {
            if (textRecognizerInitialized) {
                textRecognizer.close()
            }
        } catch (_: Throwable) {
        }
        try {
            ocrExecutor.shutdownNow()
        } catch (_: Throwable) {
        }
        super.onDestroy()
    }

    override fun onPictureInPictureModeChanged(
        isInPictureInPictureMode: Boolean,
        newConfig: Configuration,
    ) {
        super.onPictureInPictureModeChanged(isInPictureInPictureMode, newConfig)
        if (::platformMonitor.isInitialized) platformMonitor.publish()
        if (::webView.isInitialized) {
            webView.evaluateJavascript(
                "window.__biroNativePipChanged && window.__biroNativePipChanged(${if (isInPictureInPictureMode) "true" else "false"});",
                null,
            )
            if (!isInPictureInPictureMode) {
                rootContainer.postDelayed({
                    if (!isFinishing && !isDestroyed) {
                        pushSafeAreaInsets()
                        webView.evaluateJavascript(
                            "if(window.__biroRefreshPlatform)window.__biroRefreshPlatform();",
                            null,
                        )
                    }
                }, 80)
            }
        }
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        if (::platformMonitor.isInitialized) platformMonitor.publish()
        if (::rootContainer.isInitialized && ::webView.isInitialized) {
            rootContainer.postDelayed({
                if (!isFinishing && !isDestroyed) {
                    pushSafeAreaInsets()
                    webView.evaluateJavascript(
                        "if(window.__biroRefreshPlatform)window.__biroRefreshPlatform();",
                        null,
                    )
                }
            }, 80)
        }
    }

    private fun buildPipParams(aspectW: Int, aspectH: Int, autoEnter: Boolean): PictureInPictureParams {
        val safeW = if (aspectW > 0) aspectW else 16
        val safeH = if (aspectH > 0) aspectH else 9
        // Android PictureInPictureParams requires aspect ratio between 1:2.39 and 2.39:1
        val ratio = safeW.toFloat() / safeH.toFloat()
        val clamped = when {
            ratio > 2.35f -> Rational(235, 100)
            ratio < 0.43f -> Rational(43, 100)
            else -> Rational(safeW, safeH)
        }
        val builder = PictureInPictureParams.Builder()
            .setAspectRatio(clamped)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            builder.setAutoEnterEnabled(autoEnter)
            builder.setSeamlessResizeEnabled(true)
        }
        return builder.build()
    }

    private fun updatePipParams() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        try {
            setPictureInPictureParams(buildPipParams(pipAspectW, pipAspectH, isPlayerOpen && playbackRunning))
        } catch (_: Throwable) {
        }
    }

    override fun onUserLeaveHint() {
        super.onUserLeaveHint()
        if (isPlayerOpen && playbackRunning && platformMonitor.supportsPip && Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
            try {
                enterPictureInPictureMode(buildPipParams(pipAspectW, pipAspectH, true))
            } catch (_: Throwable) {
            }
        }
    }

    private fun bootRustServer() {
        ioExecutor.execute {
            val dataDir = File(filesDir, "biro_data").apply { mkdirs() }
            val webDir = File(filesDir, "biro_web")
            val shadersDir = File(dataDir, "shaders")
            val versionMarker = File(webDir, ".biro_ver")
            val currentMarker = if (versionMarker.exists()) versionMarker.readText().trim() else ""

            if (currentMarker != ASSET_VERSION) {
                webDir.deleteRecursively()
                copyAssetDir("web", webDir)
                copyAssetDir("shaders", shadersDir)
                versionMarker.writeText(ASSET_VERSION)
            }

            val port = BiroNative.nativeStartServer(
                dataDir.absolutePath,
                webDir.absolutePath,
                18789,
                "Biro-Android-${Build.MODEL}",
            )

            runOnUiThread {
                if (isFinishing || isDestroyed) return@runOnUiThread
                if (port > 0) {
                    backendPort = port
                    webView.loadUrl("http://127.0.0.1:$port/")
                } else {
                    webView.loadDataWithBaseURL(
                        null,
                        "<html><body style='background:#050608;color:#fff;font-family:sans-serif;padding:48px 24px;text-align:center'><h2>Biro 核心启动失败</h2><p>请重启应用重试</p></body></html>",
                        "text/html",
                        "utf-8",
                        null,
                    )
                }
            }
        }
    }

    private fun copyAssetDir(assetPath: String, destDir: File) {
        val entries = assets.list(assetPath) ?: return
        if (entries.isEmpty()) return
        destDir.mkdirs()
        for (entry in entries) {
            val childAsset = "$assetPath/$entry"
            val subEntries = assets.list(childAsset)
            val destChild = File(destDir, entry)
            if (subEntries != null && subEntries.isNotEmpty()) {
                copyAssetDir(childAsset, destChild)
            } else {
                assets.open(childAsset).use { input ->
                    FileOutputStream(destChild).use { output ->
                        input.copyTo(output)
                    }
                }
            }
        }
    }

    private fun injectNativeBootstrap() {
        val isTablet = resources.configuration.smallestScreenWidthDp >= 600
        val js = """
            (function(){
              const pendingOcr = new Map();
              let ocrSeq = 1;
              window.__biroNativeOcrResolve = function(id, lines) {
                const cb = pendingOcr.get(id);
                if (cb) {
                  pendingOcr.delete(id);
                  cb(Array.isArray(lines) ? lines : []);
                }
              };
              window.__BIRO_NATIVE__ = {
                platform: 'android',
                isIpad: false,
                isTablet: ${if (isTablet) "true" else "false"},
                iosVersion: 0,
                liquidGlass: false,
                nativeTabBar: false,
                ocrEngine: 'android-mlkit-zh',
                syncState: function(p) {
                  try { BiroAndroidBridge.syncState(JSON.stringify(p || {})); } catch (e) {}
                },
                haptic: function(style) {
                  try { BiroAndroidBridge.haptic(style || 'light'); } catch (e) {}
                },
                setOrientation: function(mode) {
                  try { BiroAndroidBridge.setOrientation(mode || 'auto'); } catch (e) {}
                },
                enterPip: function(w, h) {
                  const v = document.getElementById('cinemaVideo');
                  if (!v || v.readyState < 2 || !v.videoWidth || v.ended) return false;
                  try { return Boolean(BiroAndroidBridge.enterPip(Number(w || 16), Number(h || 9))); } catch (e) { return false; }
                },
                updatePipState: function(active, w, h) {
                  try { BiroAndroidBridge.updatePipState(Boolean(active), Number(w || 16), Number(h || 9)); } catch (e) {}
                },
                openSystemCast: function() {
                  try { return Boolean(BiroAndroidBridge.openSystemCast()); } catch (e) { return false; }
                },
                installApk: function(localPath) {
                  try { return Boolean(BiroAndroidBridge.installApk(String(localPath || ''))); } catch (e) { return false; }
                },
                openExternalUrl: function(url) {
                  try { BiroAndroidBridge.openExternalUrl(String(url || '')); } catch (e) {}
                },
                ocrProbe: function(imageB64, crop) {
                  return new Promise(function(resolve) {
                    const id = ocrSeq++;
                    pendingOcr.set(id, resolve);
                    setTimeout(function() {
                      if (pendingOcr.has(id)) {
                        pendingOcr.delete(id);
                        resolve([]);
                      }
                    }, 4000);
                    try {
                      BiroAndroidBridge.ocrProbe(id, String(imageB64 || ''), crop ? JSON.stringify(crop) : '');
                    } catch (e) {
                      pendingOcr.delete(id);
                      resolve([]);
                    }
                  });
                }
              };
              // Keep OS auto-PiP off for paused/ended and auxiliary/off-screen media.
              if (!window.__biroPipPlaybackObserver) {
                function syncPlaying(e) {
                  const v = document.getElementById('cinemaVideo');
                  if (!e || !v || e.target === v) {
                    try { BiroAndroidBridge.setPlaybackRunning(Boolean(v && v.readyState >= 2 && v.videoWidth && !v.paused && !v.ended)); } catch (error) {}
                  }
                }
                ['playing','play','pause','ended','emptied','loadeddata'].forEach(t => document.addEventListener(t,syncPlaying,true));
                window.addEventListener('pagehide', () => { try { BiroAndroidBridge.setPlaybackRunning(false); } catch (e) {} });
                window.addEventListener('pageshow', () => syncPlaying());
                window.__biroPipPlaybackObserver = true;
                syncPlaying();
              }
              if (window.__biroRefreshPlatform) window.__biroRefreshPlatform();
            })();
        """.trimIndent()
        webView.evaluateJavascript(js, null)
    }

    private fun resolveOcr(reqId: Int, jsonArrayStr: String) {
        runOnUiThread {
            if (!isFinishing && !isDestroyed && ::webView.isInitialized) {
                webView.evaluateJavascript(
                    "window.__biroNativeOcrResolve && window.__biroNativeOcrResolve($reqId, $jsonArrayStr);",
                    null,
                )
            }
        }
    }

    private fun pushSafeAreaInsets(insetsOpt: WindowInsetsCompat? = null) {
        val insets = insetsOpt ?: ViewCompat.getRootWindowInsets(rootContainer) ?: return
        val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
        val density = resources.displayMetrics.density.coerceAtLeast(1f)
        val topDp = (bars.top / density).toInt()
        val botDp = (bars.bottom / density).toInt()
        val leftDp = (bars.left / density).toInt()
        val rightDp = (bars.right / density).toInt()
        val js = """
            document.documentElement.style.setProperty('--safe-top','${topDp}px');
            document.documentElement.style.setProperty('--safe-bottom','${botDp}px');
            document.documentElement.style.setProperty('--safe-left','${leftDp}px');
            document.documentElement.style.setProperty('--safe-right','${rightDp}px');
        """.trimIndent()
        webView.evaluateJavascript(js, null)
    }

    private fun applySystemBars(dark: Boolean, immersive: Boolean) {
        val controller = WindowInsetsControllerCompat(window, window.decorView)
        controller.isAppearanceLightStatusBars = !dark
        controller.isAppearanceLightNavigationBars = !dark
        if (immersive) {
            controller.systemBarsBehavior =
                WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            controller.hide(WindowInsetsCompat.Type.systemBars())
        } else {
            controller.show(WindowInsetsCompat.Type.systemBars())
        }
    }

    inner class AndroidBridge {
        @JavascriptInterface
        fun syncState(jsonStr: String) {
            runOnUiThread {
                try {
                    val obj = JSONObject(jsonStr)
                    val theme = obj.optString("theme", "dark")
                    val playerOpen = obj.optBoolean("playerOpen", false)
                    val nextDark = theme != "light"
                    if (nextDark != isDarkTheme || playerOpen != isPlayerOpen) {
                        isDarkTheme = nextDark
                        isPlayerOpen = playerOpen
                        if (!isPlayerOpen) playbackRunning = false
                        val bgColor = if (isDarkTheme) Color.parseColor("#050608") else Color.parseColor("#F5F5F7")
                        rootContainer.setBackgroundColor(bgColor)
                        webView.setBackgroundColor(bgColor)
                        applySystemBars(dark = isDarkTheme || isPlayerOpen, immersive = isPlayerOpen)
                        updatePipParams()
                    }
                } catch (_: Throwable) {
                }
            }
        }

        @JavascriptInterface
        fun haptic(style: String) {
            if (style != "speed" && style != "lock" && style != "medium") return
            runOnUiThread {
                webView.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
            }
        }

        @JavascriptInterface
        fun ocrProbe(reqId: Int, imageB64: String, cropJson: String) {
            try {
                ocrExecutor.execute {
                    var fullBmp: Bitmap? = null
                    var croppedBmp: Bitmap? = null
                    val cleanupBitmaps = {
                        try {
                            val cb = croppedBmp
                            if (cb != null && cb !== fullBmp && !cb.isRecycled) {
                                cb.recycle()
                            }
                        } catch (_: Throwable) {
                        }
                        try {
                            val fb = fullBmp
                            if (fb != null && !fb.isRecycled) {
                                fb.recycle()
                            }
                        } catch (_: Throwable) {
                        }
                    }
                    try {
                        val rawB64 = imageB64.indexOf("base64,").let { idx ->
                            if (idx >= 0) imageB64.substring(idx + 7) else imageB64
                        }.trim()
                        if (rawB64.isEmpty()) {
                            resolveOcr(reqId, "[]")
                            return@execute
                        }
                        val bytes = Base64.decode(rawB64, Base64.DEFAULT)
                        fullBmp = BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
                        val decoded = fullBmp
                        if (decoded == null || decoded.width <= 0 || decoded.height <= 0) {
                            cleanupBitmaps()
                            resolveOcr(reqId, "[]")
                            return@execute
                        }

                        val fullW = decoded.width
                        val fullH = decoded.height
                        var offsetX = 0
                        var offsetY = 0
                        var targetBmp: Bitmap = decoded

                        if (cropJson.isNotBlank()) {
                            try {
                                val arr = JSONArray(cropJson)
                                if (arr.length() == 4) {
                                    val cx0 = arr.optDouble(0, 0.0).coerceIn(0.0, 1.0)
                                    val cy0 = arr.optDouble(1, 0.0).coerceIn(0.0, 1.0)
                                    val cx1 = arr.optDouble(2, 1.0).coerceIn(0.0, 1.0)
                                    val cy1 = arr.optDouble(3, 1.0).coerceIn(0.0, 1.0)
                                    if (cx1 > cx0 && cy1 > cy0) {
                                        val px0 = (cx0 * fullW).toInt().coerceIn(0, fullW - 1)
                                        val py0 = (cy0 * fullH).toInt().coerceIn(0, fullH - 1)
                                        val px1 = (cx1 * fullW).toInt().coerceIn(px0 + 1, fullW)
                                        val py1 = (cy1 * fullH).toInt().coerceIn(py0 + 1, fullH)
                                        val pw = px1 - px0
                                        val ph = py1 - py0
                                        if (pw > 0 && ph > 0 && (pw < fullW || ph < fullH)) {
                                            val sub = Bitmap.createBitmap(decoded, px0, py0, pw, ph)
                                            croppedBmp = sub
                                            targetBmp = sub
                                            offsetX = px0
                                            offsetY = py0
                                        }
                                    }
                                }
                            } catch (_: Throwable) {
                            }
                        }

                        textRecognizer.process(InputImage.fromBitmap(targetBmp, 0))
                            .addOnSuccessListener { visionText ->
                                try {
                                    val out = JSONArray()
                                    for (block in visionText.textBlocks) {
                                        for (line in block.lines) {
                                            val text = line.text.trim()
                                            val box = line.boundingBox ?: continue
                                            if (text.isEmpty()) continue
                                            val x0 = ((offsetX + box.left).toDouble() / fullW).coerceIn(0.0, 1.0)
                                            val y0 = ((offsetY + box.top).toDouble() / fullH).coerceIn(0.0, 1.0)
                                            val x1 = ((offsetX + box.right).toDouble() / fullW).coerceIn(0.0, 1.0)
                                            val y1 = ((offsetY + box.bottom).toDouble() / fullH).coerceIn(0.0, 1.0)
                                            if (x1 > x0 && y1 > y0) {
                                                out.put(
                                                    JSONObject().apply {
                                                        put("text", text)
                                                        put("x0", x0)
                                                        put("y0", y0)
                                                        put("x1", x1)
                                                        put("y1", y1)
                                                    },
                                                )
                                            }
                                        }
                                    }
                                    resolveOcr(reqId, out.toString())
                                } catch (_: Throwable) {
                                    resolveOcr(reqId, "[]")
                                } finally {
                                    cleanupBitmaps()
                                }
                            }
                            .addOnFailureListener {
                                cleanupBitmaps()
                                resolveOcr(reqId, "[]")
                            }
                            .addOnCanceledListener {
                                cleanupBitmaps()
                                resolveOcr(reqId, "[]")
                            }
                    } catch (_: Throwable) {
                        cleanupBitmaps()
                        resolveOcr(reqId, "[]")
                    }
                }
            } catch (_: Throwable) {
                resolveOcr(reqId, "[]")
            }
        }

        @JavascriptInterface
        fun setOrientation(mode: String) {
            runOnUiThread {
                requestedOrientation = when (mode) {
                    "landscape" -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
                    "portrait" -> ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
                    "lock" -> ActivityInfo.SCREEN_ORIENTATION_LOCKED
                    "auto" -> ActivityInfo.SCREEN_ORIENTATION_FULL_SENSOR
                    else -> ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
                }
            }
        }

        @JavascriptInterface
        fun setPlaybackRunning(running: Boolean) {
            runOnUiThread {
                if (!isFinishing && !isDestroyed && isBackendPage(webView.url) && playbackRunning != running) {
                    playbackRunning = running
                    updatePipParams()
                }
            }
        }

        @JavascriptInterface
        fun updatePipState(active: Boolean, aspectW: Int, aspectH: Int) {
            runOnUiThread {
                if (isFinishing || isDestroyed || !isBackendPage(webView.url)) return@runOnUiThread
                isPlayerOpen = active
                if (!active) playbackRunning = false
                if (aspectW > 0 && aspectH > 0) {
                    pipAspectW = aspectW
                    pipAspectH = aspectH
                }
                updatePipParams()
            }
        }

        @JavascriptInterface
        fun enterPip(aspectW: Int, aspectH: Int): Boolean {
            if (!platformMonitor.supportsPip) return false
            runOnUiThread {
                if (!isFinishing && !isDestroyed) {
                    val accepted = if (!isPlayerOpen || !isBackendPage(webView.url)) false else try {
                        enterPictureInPictureMode(buildPipParams(aspectW, aspectH, playbackRunning))
                    } catch (_: RuntimeException) { false }
                    webView.evaluateJavascript("window.dispatchEvent(new CustomEvent('biro-pip-request-result',{detail:{accepted:$accepted}}));", null)
                }
            }
            // Enqueued, not proof of activation. onPictureInPictureModeChanged is authoritative.
            return true
        }

        @JavascriptInterface
        fun openSystemCast(): Boolean {
            runOnUiThread {
                try {
                    val intent = Intent(Settings.ACTION_CAST_SETTINGS).apply {
                        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    }
                    startActivity(intent)
                } catch (_: Throwable) {
                    try {
                        val fallback = Intent(Settings.ACTION_WIRELESS_SETTINGS).apply {
                            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                        }
                        startActivity(fallback)
                    } catch (_: Throwable) {
                    }
                }
            }
            return true
        }

        @JavascriptInterface
        fun installApk(localPath: String): Boolean {
            val apkFile = File(localPath)
            if (!apkFile.exists() || !apkFile.isFile) {
                runOnUiThread {
                    webView.evaluateJavascript(
                        "window.dispatchEvent(new CustomEvent('biro-toast',{detail:'未找到已下载的 APK 安装包'}));",
                        null,
                    )
                }
                return false
            }
            runOnUiThread {
                try {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !packageManager.canRequestPackageInstalls()) {
                        val permIntent = Intent(
                            Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                            Uri.parse("package:$packageName"),
                        ).apply {
                            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                        }
                        startActivity(permIntent)
                        webView.evaluateJavascript(
                            "window.dispatchEvent(new CustomEvent('biro-toast',{detail:'请允许安装未知应用后返回再次点击安装'}));",
                            null,
                        )
                        return@runOnUiThread
                    }
                    val uri = FileProvider.getUriForFile(
                        this@MainActivity,
                        "${packageName}.fileprovider",
                        apkFile,
                    )
                    val intent = Intent(Intent.ACTION_VIEW).apply {
                        setDataAndType(uri, "application/vnd.android.package-archive")
                        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
                    }
                    startActivity(intent)
                } catch (_: Throwable) {
                    webView.evaluateJavascript(
                        "window.dispatchEvent(new CustomEvent('biro-toast',{detail:'唤起系统安装器失败，请稍后重试'}));",
                        null,
                    )
                }
            }
            return true
        }

        @JavascriptInterface
        fun openExternalUrl(url: String) {
            val trimmed = url.trim()
            if (trimmed.isEmpty()) return
            runOnUiThread {
                try {
                    val intent = Intent(Intent.ACTION_VIEW, Uri.parse(trimmed)).apply {
                        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    }
                    startActivity(intent)
                } catch (_: Throwable) {
                }
            }
        }
    }
}
