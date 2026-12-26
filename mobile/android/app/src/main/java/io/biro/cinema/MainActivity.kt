package io.biro.cinema

import android.annotation.SuppressLint
import android.app.PictureInPictureParams
import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.res.Configuration
import android.graphics.Color
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Bundle
import android.provider.Settings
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
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.util.concurrent.Executors

class MainActivity : AppCompatActivity() {

    private lateinit var webView: WebView
    private lateinit var rootContainer: FrameLayout
    private val ioExecutor = Executors.newSingleThreadExecutor()
    private var lastBackTapMs: Long = 0
    private var isPlayerOpen: Boolean = false
    private var isDarkTheme: Boolean = true
    private var pipAspectW: Int = 16
    private var pipAspectH: Int = 9
    private var multicastLock: WifiManager.MulticastLock? = null

    companion object {
        private const val ASSET_VERSION = "1.0.12-r1"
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
                override fun onPageFinished(view: WebView?, url: String?) {
                    super.onPageFinished(view, url)
                    injectNativeBootstrap()
                    pushSafeAreaInsets()
                }

                override fun shouldOverrideUrlLoading(
                    view: WebView?,
                    request: WebResourceRequest?,
                ): Boolean {
                    val host = request?.url?.host ?: return false
                    return host != "127.0.0.1" && host != "localhost"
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

    override fun onDestroy() {
        try {
            multicastLock?.takeIf { it.isHeld }?.release()
        } catch (_: Throwable) {
        }
        super.onDestroy()
    }

    override fun onPictureInPictureModeChanged(
        isInPictureInPictureMode: Boolean,
        newConfig: Configuration,
    ) {
        super.onPictureInPictureModeChanged(isInPictureInPictureMode, newConfig)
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
            setPictureInPictureParams(buildPipParams(pipAspectW, pipAspectH, isPlayerOpen))
        } catch (_: Throwable) {
        }
    }

    override fun onUserLeaveHint() {
        super.onUserLeaveHint()
        if (isPlayerOpen && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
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
                if (port > 0) {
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
              window.__BIRO_NATIVE__ = {
                platform: 'android',
                isIpad: false,
                isTablet: ${if (isTablet) "true" else "false"},
                iosVersion: 0,
                liquidGlass: false,
                nativeTabBar: false,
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
                }
              };
              if (window.__biroRefreshPlatform) window.__biroRefreshPlatform();
            })();
        """.trimIndent()
        webView.evaluateJavascript(js, null)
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
            runOnUiThread {
                val code = if (style == "medium") {
                    HapticFeedbackConstants.LONG_PRESS
                } else {
                    HapticFeedbackConstants.CLOCK_TICK
                }
                webView.performHapticFeedback(code)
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
        fun updatePipState(active: Boolean, aspectW: Int, aspectH: Int) {
            runOnUiThread {
                isPlayerOpen = active
                if (aspectW > 0 && aspectH > 0) {
                    pipAspectW = aspectW
                    pipAspectH = aspectH
                }
                updatePipParams()
            }
        }

        @JavascriptInterface
        fun enterPip(aspectW: Int, aspectH: Int): Boolean {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return false
            if (aspectW > 0 && aspectH > 0) {
                pipAspectW = aspectW
                pipAspectH = aspectH
            }
            runOnUiThread {
                try {
                    enterPictureInPictureMode(buildPipParams(pipAspectW, pipAspectH, true))
                } catch (_: Throwable) {
                }
            }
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
