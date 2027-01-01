package io.biro.cinema

import android.annotation.SuppressLint
import android.app.Dialog
import android.app.PictureInPictureParams
import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.pm.ApplicationInfo
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.media.AudioManager
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import android.provider.Settings
import android.util.Base64
import android.util.Rational
import android.util.Log
import android.view.HapticFeedbackConstants
import android.view.Gravity
import android.view.View
import android.webkit.CookieManager
import android.webkit.JavascriptInterface
import android.webkit.ConsoleMessage
import android.webkit.WebResourceError
import android.webkit.WebResourceResponse
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Button
import android.widget.ProgressBar
import androidx.activity.OnBackPressedCallback
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.FileProvider
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.text.TextRecognition
import com.google.mlkit.vision.text.chinese.ChineseTextRecognizerOptions
import org.json.JSONArray
import org.json.JSONObject
import org.json.JSONTokener
import java.io.File
import java.io.FileOutputStream
import java.net.HttpURLConnection
import java.net.Proxy
import java.net.URL
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

class MainActivity : AppCompatActivity() {

    private lateinit var webView: WebView
    private lateinit var rootContainer: FrameLayout
    private lateinit var startupOverlay: LinearLayout
    private lateinit var startupText: TextView
    private lateinit var startupProgress: ProgressBar
    private lateinit var startupRetry: Button
    private var startupGeneration: Long = 0
    private var startupReady = false
    private var startupFailed = false
    private var rendererTerminated = false
    private lateinit var migrationDocuments: MigrationDocuments
    private val debugApp: Boolean get() =
        (applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE) != 0
    private val ioExecutor = Executors.newSingleThreadExecutor()
    private val ocrExecutor = Executors.newSingleThreadExecutor()
    private val ocrInFlight = AtomicBoolean(false)
    private val ocrActivityClosed = AtomicBoolean(false)
    @Volatile private var ocrPageGeneration: Long = 0
    private var ocrDocumentToken: String? = null
    @Volatile private var textRecognizerInitialized = false
    private val textRecognizer by lazy {
        textRecognizerInitialized = true
        TextRecognition.getClient(ChineseTextRecognizerOptions.Builder().build())
    }
    private var lastBackTapMs: Long = 0
    private var nativeBackSerial: Long = 0
    private var activeNativeBack: Long? = null
    private var isPlayerOpen: Boolean = false
    private var isSearchOpen: Boolean = false
    private var isDetailOpen: Boolean = false
    private var isModalOpen: Boolean = false
    private var isImeOpen: Boolean = false
    private var currentTabKey: String = "home"
    private var liquidDock: BiroAndroidLiquidDock? = null
    private var playbackRunning = false
    private lateinit var platformMonitor: BiroPlatformMonitor
    private var backendPort = 0
    private fun isBackendPage(url: String?): Boolean {
        val u = url?.let { Uri.parse(it) } ?: return false
        return backendPort == MIGRATION_BACKEND_PORT && u.scheme == "http" && u.host == "127.0.0.1" && u.userInfo == null && u.port == MIGRATION_BACKEND_PORT
    }
    private fun isTabletDevice(): Boolean = resources.configuration.smallestScreenWidthDp >= 600
    private var isDarkTheme: Boolean = true
    private var pipAspectW: Int = 16
    private var pipAspectH: Int = 9
    private var multicastLock: WifiManager.MulticastLock? = null

    companion object {
        private const val ASSET_VERSION = "1.0.20-migration-r1"
        private const val MIGRATION_BACKEND_PORT = 18790
        private val ALLOWED_DOCK_TABS = setOf("home", "all", "ai_short_drama", "library", "profile")
        // Normal Web OCR frames are <=1280x720. Bound native inputs before
        // bitmap allocation; only one ML Kit task at once.
        private const val MAX_OCR_BYTES = 2 * 1024 * 1024
        private const val MAX_OCR_ENCODED = 2_800_000
        private const val MAX_OCR_AXIS = 2048
        private const val MAX_OCR_PIXELS = 2_097_152L
        // Unpredictable per app process/backend lifetime. Not logged, persisted,
        // returned by public GET, or injected into non-owned-origin frames.
        private val migrationNonce: String by lazy {
            val bytes = ByteArray(32)
            SecureRandom().nextBytes(bytes)
            Base64.encodeToString(bytes, Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING)
        }
    }

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        migrationDocuments = MigrationDocuments(this) // Register SAF callbacks before STARTED.

        WindowCompat.setDecorFitsSystemWindows(window, false)
        window.statusBarColor = Color.TRANSPARENT
        window.navigationBarColor = Color.TRANSPARENT
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            window.isNavigationBarContrastEnforced = false
        }
        applySystemBars(dark = true, immersive = false)

        rootContainer = FrameLayout(this).apply {
            setBackgroundColor(Color.parseColor("#000000"))
        }

        WebView.setWebContentsDebuggingEnabled(debugApp)
        webView = WebView(this).apply {
            setBackgroundColor(Color.parseColor("#000000"))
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
                    ocrPageGeneration++
                    ocrDocumentToken = null
                    invalidateNativeBack()
                    if (isBackendPage(url)) beginStartupAttempt()
                    // A new page cannot inherit the previous HTML player's PiP intent.
                    isPlayerOpen = false
                    isSearchOpen = false
                    isDetailOpen = false
                    isModalOpen = false
                    playbackRunning = false
                    updatePipParams()
                    updateLiquidDockVisibility(animated = false)
                }

                override fun onPageFinished(view: WebView?, url: String?) {
                    super.onPageFinished(view, url)
                    if (!isBackendPage(url)) return
                    startupLog("page-finished")
                    injectNativeBootstrap()
                    platformMonitor.publish(force = true)
                    pushSafeAreaInsets()
                    verifyStartupDom(startupGeneration, SystemClock.elapsedRealtime() + 12000)
                }

                override fun onPageCommitVisible(view: WebView, url: String) {
                    super.onPageCommitVisible(view, url)
                    if (isBackendPage(url)) startupLog("page-commit-visible")
                }

                override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
                    if (request.isForMainFrame && isBackendPage(request.url.toString())) {
                        startupLog("main-frame-network-error code=${error.errorCode}")
                        showStartupFailure("本机界面加载失败，请重试。")
                    }
                }

                override fun onReceivedHttpError(view: WebView, request: WebResourceRequest, response: WebResourceResponse) {
                    if (request.isForMainFrame && isBackendPage(request.url.toString())) {
                        startupLog("main-frame-http-error code=${response.statusCode}")
                        showStartupFailure("本机界面资源不可用，请重试。")
                    }
                }

                override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
                    rendererTerminated = true
                    ocrPageGeneration++
                    ocrDocumentToken = null
                    invalidateNativeBack()
                    startupLog("renderer-gone")
                    liquidDock?.setDockVisible(false, animated = false)
                    if (::migrationDocuments.isInitialized) runCatching { migrationDocuments.close(view) }
                    rootContainer.removeView(view)
                    view.destroy()
                    showStartupFailure("界面渲染进程已停止，请重新打开界面。")
                    return true
                }

                override fun shouldOverrideUrlLoading(
                    view: WebView?,
                    request: WebResourceRequest?,
                ): Boolean {
                    val uri = request?.url ?: return false
                    if (isBackendPage(uri.toString())) return false
                    val scheme = uri.scheme?.lowercase()
                    if (request.hasGesture() && (scheme == "http" || scheme == "https")) {
                        try {
                            val intent = Intent(Intent.ACTION_VIEW, uri).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                            startActivity(intent)
                        } catch (_: Exception) {
                        }
                    }
                    return true
                }
            }
            webChromeClient = object : WebChromeClient() {
                override fun onConsoleMessage(message: ConsoleMessage?): Boolean {
                    if (debugApp && message != null && (message.messageLevel() == ConsoleMessage.MessageLevel.ERROR ||
                        message.messageLevel() == ConsoleMessage.MessageLevel.WARNING)) {
                        // Debug only: log level/line and controlled marker, not arbitrary
                        // URLs, accounts, titles, console payloads or nonce values.
                        val marker = BiroStartupGestureProbe.allowedConsoleMarker(debugApp, message.message()) ?: "js-console"
                        startupLog("$marker level=${message.messageLevel()} line=${message.lineNumber()}")
                    }
                    // Never let the default WebView logger echo arbitrary JS payloads.
                    return message != null
                }
            }
        }

        rootContainer.addView(
            webView,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT,
            ),
        )
        if (!isTabletDevice()) {
            attachLiquidDock()
        }
        attachStartupOverlay()
        setContentView(rootContainer)
        if (::migrationDocuments.isInitialized && packageName == "io.biro.cinema.mobile") {
            val migrationBridgeReady = runCatching { migrationDocuments.install(webView) }.getOrDefault(false)
            startupLog(if (migrationBridgeReady) "migration-documents-installed" else "migration-documents-unsupported")
        }
        // Official document-start API (AndroidX WebKit 1.9+, runtime feature guard).
        // Bootstrap only the exact new app origin and the top-level frame.
        if (WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
            try {
                WebViewCompat.addDocumentStartJavaScript(
                    webView, nativeBootstrapScript(), setOf("http://127.0.0.1:$MIGRATION_BACKEND_PORT"),
                )
                startupLog("document-start-bridge-installed")
            } catch (_: Throwable) {
                startupLog("document-start-fallback")
            }
        } else startupLog("document-start-unsupported")

        ViewCompat.setOnApplyWindowInsetsListener(rootContainer) { _, insets ->
            pushSafeAreaInsets(insets)
            insets
        }

        onBackPressedDispatcher.addCallback(
            this,
            object : OnBackPressedCallback(true) {
                override fun handleOnBackPressed() {
                    if (isFinishing || isDestroyed) return
                    if (rendererTerminated || !startupReady) { finish(); return }
                    dispatchNativeBack()
                }
            },
        )

        platformMonitor = BiroPlatformMonitor(this) { payload ->
            if (!rendererTerminated && isBackendPage(webView.url)) {
                webView.evaluateJavascript("window.__BIRO_PLATFORM_SNAPSHOT__=$payload;window.dispatchEvent(new CustomEvent('biro-platform-snapshot',{detail:window.__BIRO_PLATFORM_SNAPSHOT__}));", null)
            }
        }
        platformMonitor.start()
        val coreStartupGeneration=++startupGeneration
        webView.postDelayed({
            if (startupGeneration==coreStartupGeneration && !startupReady && !startupFailed && backendPort==0) {
                startupLog("embedded-start-timeout")
                showStartupFailure("内置核心启动超过预期，请重新打开。")
            }
        },30000)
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
        startupGeneration++
        ocrPageGeneration++
        ocrDocumentToken = null
        invalidateNativeBack()
        ocrActivityClosed.set(true)
        liquidDock?.release()
        liquidDock = null
        if (::platformMonitor.isInitialized) platformMonitor.close()
        if (::webView.isInitialized && !rendererTerminated) {
            if (::migrationDocuments.isInitialized) runCatching { migrationDocuments.close(webView) }
            // Destroy only this finished Activity's WebView. Keep the
            // matching process-scoped strict backend; no global pauseTimers.
            runCatching { webView.stopLoading() }
            runCatching { webView.removeJavascriptInterface("BiroAndroidBridge") }
            if (::rootContainer.isInitialized) runCatching { rootContainer.removeView(webView) }
            runCatching { webView.destroy() }
        }
        rendererTerminated = true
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
        updateLiquidDockVisibility(animated = false)
        if (::platformMonitor.isInitialized) platformMonitor.publish()
        if (::webView.isInitialized && !rendererTerminated && !isFinishing && !isDestroyed && isBackendPage(webView.url)) {
            webView.evaluateJavascript(
                "window.__biroNativePipChanged && window.__biroNativePipChanged(${if (isInPictureInPictureMode) "true" else "false"});",
                null,
            )
            if (!isInPictureInPictureMode) {
                rootContainer.postDelayed({
                    if (!rendererTerminated && !isFinishing && !isDestroyed && isBackendPage(webView.url)) {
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
        if (::rootContainer.isInitialized && ::webView.isInitialized && !rendererTerminated) {
            rootContainer.postDelayed({
                if (!rendererTerminated && !isFinishing && !isDestroyed && isBackendPage(webView.url)) {
                    pushSafeAreaInsets()
                    val tablet = isTabletDevice()
                    if (!tablet && liquidDock == null) {
                        attachLiquidDock()
                        if (::startupOverlay.isInitialized) startupOverlay.bringToFront()
                    }
                    liquidDock?.requestLayout()
                    updateLiquidDockVisibility(animated = false)
                    webView.evaluateJavascript(
                        "if(window.__BIRO_NATIVE__){window.__BIRO_NATIVE__.isTablet=$tablet;window.__BIRO_NATIVE__.nativeTabBar=${!tablet};window.__BIRO_NATIVE__.liquidGlass=${!tablet};}if(window.__biroRefreshPlatform)window.__biroRefreshPlatform();",
                        null,
                    )
                }
            }, 80)
        }
    }

    private fun attachLiquidDock() {
        if (liquidDock != null || !::rootContainer.isInitialized || !::webView.isInitialized) return
        val dock = BiroAndroidLiquidDock(this, webView).apply {
            setDarkTheme(isDarkTheme)
            setActiveTab(currentTabKey, animate = false)
            onTabSelected = { tabKey ->
                if (tabKey in ALLOWED_DOCK_TABS) {
                    currentTabKey = tabKey
                    runOnUiThread {
                        if (!rendererTerminated && !isFinishing && !isDestroyed &&
                            ::webView.isInitialized && isBackendPage(webView.url)
                        ) {
                            webView.evaluateJavascript(
                                "window.__biroNavigate && window.__biroNavigate('$tabKey');",
                                null,
                            )
                        }
                    }
                }
            }
        }
        liquidDock = dock
        rootContainer.addView(
            dock,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.WRAP_CONTENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
                Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL,
            ),
        )
        updateLiquidDockVisibility(animated = false)
    }

    private fun updateLiquidDockVisibility(animated: Boolean) {
        val dock = liquidDock ?: return
        val showDock = startupReady &&
            !startupFailed &&
            !isTabletDevice() &&
            !rendererTerminated &&
            !isPlayerOpen &&
            !isSearchOpen &&
            !isDetailOpen &&
            !isModalOpen &&
            !isImeOpen &&
            !isInPictureInPictureMode
        dock.setDockVisible(showDock, animated = animated)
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

    private fun startupLog(event: String) {
        if (debugApp) Log.d("BiroStartup", event)
    }

    private fun attachStartupOverlay() {
        startupOverlay = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            setBackgroundColor(Color.parseColor("#000000"))
            elevation = 24f * resources.displayMetrics.density
            val pad = (24 * resources.displayMetrics.density).toInt()
            setPadding(pad, pad, pad, pad)
        }
        startupProgress = ProgressBar(this)
        startupText = TextView(this).apply {
            setTextColor(Color.WHITE)
            textSize = 16f
            gravity = Gravity.CENTER
            text = "正在启动 Biro…"
        }
        startupRetry = Button(this).apply {
            text = "重新打开"
            visibility = View.GONE
            setOnClickListener { recreate() }
        }
        startupOverlay.addView(startupProgress)
        startupOverlay.addView(startupText)
        startupOverlay.addView(startupRetry)
        rootContainer.addView(startupOverlay, FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT))
    }

    private fun invalidateNativeBack() {
        nativeBackSerial++
        activeNativeBack = null
        lastBackTapMs = 0
    }

    private fun dispatchNativeBack() {
        if (rendererTerminated || !startupReady || isFinishing || isDestroyed ||
            !isBackendPage(webView.url) || activeNativeBack != null) return
        val document = ocrPageGeneration
        val request = ++nativeBackSerial
        activeNativeBack = request
        webView.evaluateJavascript(
            "(function(){if(typeof window.__biroHandleBack!=='function')return null;const handled=window.__biroHandleBack();return handled===true?true:handled===false?false:null;})()",
        ) { result ->
            // A queued or duplicate system Back must not affect a replacement
            // WebView/document or fall through after a handled popover.
            if (activeNativeBack != request) return@evaluateJavascript
            activeNativeBack = null
            if (document != ocrPageGeneration || rendererTerminated || !startupReady ||
                isFinishing || isDestroyed || !isBackendPage(webView.url)) return@evaluateJavascript
            if (result == "true") { lastBackTapMs = 0; return@evaluateJavascript }
            // Null/exception/unknown is NOT an unhandled root Back. Also
            // never finish the Activity merely because a player overlay is busy.
            if (result != "false" || isPlayerOpen || isInPictureInPictureMode) {
                lastBackTapMs = 0
                return@evaluateJavascript
            }
            val now = SystemClock.elapsedRealtime()
            if (lastBackTapMs > 0 && now - lastBackTapMs < 1800) {
                lastBackTapMs = 0
                finish()
            } else {
                lastBackTapMs = now
                webView.evaluateJavascript(
                    "window.dispatchEvent(new CustomEvent('biro-toast',{detail:'再按一次退出 Biro'}));",
                    null,
                )
            }
        }
        // A stuck renderer does not synthesize a successful/unhandled Back.
        // Its old callback is ignored after timeout or document invalidation.
        webView.postDelayed({
            if (activeNativeBack == request) {
                activeNativeBack = null
                lastBackTapMs = 0
            }
        }, 1500)
    }

    private fun beginStartupAttempt() {
        if (rendererTerminated || isFinishing || isDestroyed) return
        val generation = ++startupGeneration
        startupReady = false
        startupFailed = false
        updateLiquidDockVisibility(animated = false)
        startupOverlay.visibility = View.VISIBLE
        startupProgress.visibility = View.VISIBLE
        startupRetry.visibility = View.GONE
        startupText.text = "正在加载 Biro 界面…"
        startupLog("startup-attempt")
        webView.postDelayed({
            if (startupGeneration == generation && !startupReady && !startupFailed && !rendererTerminated) {
                startupLog("visible-shell-timeout")
                showStartupFailure("界面尚未成功绘制，请重新打开。")
            }
        }, 15000)
    }

    private fun showStartupFailure(message: String) {
        if (isFinishing || isDestroyed || !::startupOverlay.isInitialized) return
        startupGeneration++
        startupReady = false
        startupFailed = true
        updateLiquidDockVisibility(animated = false)
        startupOverlay.visibility = View.VISIBLE
        startupProgress.visibility = View.GONE
        startupText.text = message
        startupRetry.visibility = View.VISIBLE
    }

    private fun verifyStartupDom(generation: Long, deadlineMs: Long) {
        if (generation != startupGeneration || rendererTerminated || startupFailed ||
            isFinishing || isDestroyed || !isBackendPage(webView.url)) return
        // Only bounded booleans and shell child count in production. The
        // optional true-touch fixture probe exists in the debug source set.
        val gestureFields = BiroStartupGestureProbe.domFields(debugApp)
        val js = """
            (function(){
              const main=document.getElementById('appMain');
              const nav=document.getElementById('mobileTabBar');
              const visible=x=>!!x && getComputedStyle(x).display!=='none' && getComputedStyle(x).visibility!=='hidden' && x.getBoundingClientRect().width>0 && x.getBoundingClientRect().height>0;
              const bridge=window.__BIRO_NATIVE__ && window.__BIRO_NATIVE__.platform==='android';
              const nativeNav=!!(window.__BIRO_NATIVE__ && window.__BIRO_NATIVE__.nativeTabBar && document.body && document.body.classList.contains('has-native-tabbar'));
              const status={ready:document.readyState==='complete',body:!!document.body,main:!!main,children:main?main.childElementCount:0,nav:nativeNav||visible(nav),bridge:!!bridge,viewport:innerWidth>0&&innerHeight>0};
              $gestureFields
              return JSON.stringify(status);
            })()
        """.trimIndent()
        webView.evaluateJavascript(js) { raw ->
            if (generation != startupGeneration || rendererTerminated || startupFailed || isFinishing || isDestroyed) return@evaluateJavascript
            val result = try {
                (JSONTokener(raw ?: "null").nextValue() as? String)?.let { JSONObject(it) }
            } catch (_: Throwable) { null }
            val domReady = (isTabletDevice() || liquidDock != null) && (result?.let { it.optBoolean("ready") && it.optBoolean("body") &&
                it.optBoolean("main") && it.optInt("children") > 0 && it.optBoolean("nav") &&
                it.optBoolean("bridge") && it.optBoolean("viewport") } ?: false)
            if (domReady) {
                startupLog("BIRO_STARTUP_DOM_READY")
                BiroStartupGestureProbe.touchTargetMarker(debugApp, result, webView)?.let(::startupLog)
                webView.postVisualStateCallback(generation, object : WebView.VisualStateCallback() {
                    override fun onComplete(requestId: Long) {
                        if (requestId == startupGeneration && !rendererTerminated && !startupFailed && !isFinishing && !isDestroyed) {
                            startupReady = true
                            startupOverlay.visibility = View.GONE
                            updateLiquidDockVisibility(animated = true)
                            startupLog("BIRO_STARTUP_VISUAL_READY")
                        }
                    }
                })
            } else if (SystemClock.elapsedRealtime() < deadlineMs) {
                webView.postDelayed({ verifyStartupDom(generation, deadlineMs) }, 250)
            } else {
                startupLog("dom-ready-timeout")
                showStartupFailure("界面资源未成功初始化，请重新打开。")
            }
        }
    }

    private fun bootRustServer() {
        ioExecutor.execute {
            try {
                val dataDir = File(filesDir, "biro_data").apply { mkdirs() }
                val webDir = File(filesDir, "biro_web")
                val shadersDir = File(dataDir, "shaders")
                // Bind extracted web assets to this actual installed APK, even
                // when a development/test replacement keeps the same version.
                // PackageManager and all staged I/O run on ioExecutor.
                @Suppress("DEPRECATION")
                val updateTime = packageManager.getPackageInfo(packageName, 0).lastUpdateTime
                val expectedMarker = BiroPackagedWebCache.markerForApk(ASSET_VERSION, updateTime)
                val extracted = BiroPackagedWebCache.ensure(
                    filesDir,
                    expectedMarker,
                    { stagedWeb ->
                        copyAssetDir("web", stagedWeb)
                        // Keep the existing packaged shader-copy behavior; never
                        // delete the data directory, database or user shaders.
                        copyAssetDir("shaders", shadersDir)
                    },
                    { name -> assets.open("web/$name") },
                )
                if (extracted) startupLog("bundled-ui-cache-refreshed")
                startupLog("bundled-ui-validated")
                if (packageName != "io.biro.cinema.mobile") throw IllegalStateException("wrong migration application identity")
                val port = BiroNative.nativeStartServerWithMigrationNonce(
                    dataDir.absolutePath, webDir.absolutePath, MIGRATION_BACKEND_PORT,
                    "Biro-Android-Migration-${Build.MODEL}", migrationNonce,
                )
                if (port > 0 && port != MIGRATION_BACKEND_PORT) BiroNative.nativeStopServer()
                runOnUiThread {
                    if (isFinishing || isDestroyed) return@runOnUiThread
                    if (port == MIGRATION_BACKEND_PORT) {
                        backendPort = MIGRATION_BACKEND_PORT
                        startupLog("embedded-bound-fixed-origin")
                        beginStartupAttempt()
                        webView.loadUrl("http://127.0.0.1:$MIGRATION_BACKEND_PORT/")
                    } else {
                        backendPort = 0
                        startupLog("embedded-start-failed")
                        showStartupFailure("新版固定本机服务端口不可用；不会连接旧版。请重试。")
                    }
                }
            } catch (error: Throwable) {
                startupLog("asset-or-core-start-failure type=${error.javaClass.simpleName}")
                runOnUiThread { showStartupFailure("内置界面或核心启动失败，请重新打开。") }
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

    private fun nativeBootstrapScript(): String {
        val isTablet = resources.configuration.smallestScreenWidthDp >= 600
        val startupJsHooks = BiroStartupGestureProbe.nativeJavascript(debugApp)
        return """
            (function(){
              if (window.top !== window) return;
              if (window.__BIRO_ANDROID_BOOTSTRAPPED__) {
                try { BiroAndroidBridge.setOcrSession(window.__biroOcrPageToken || ''); } catch (e) {}
                if (window.__biroRefreshPlatform) window.__biroRefreshPlatform();
                return;
              }
              $startupJsHooks
              const pendingOcr = new Map();
              let ocrSeq = 1;
              const ocrPageToken = Array.from(crypto.getRandomValues(new Uint32Array(4))).map(x=>x.toString(16).padStart(8,'0')).join('');
              window.__biroOcrPageToken = ocrPageToken;
              try { BiroAndroidBridge.setOcrSession(ocrPageToken); } catch (e) {}
              window.__biroNativeOcrResolve = function(token, id, lines) {
                if (token !== ocrPageToken) return;
                const cb = pendingOcr.get(id);
                if (cb) {
                  pendingOcr.delete(id);
                  cb(Array.isArray(lines) ? lines : null);
                }
              };
              window.addEventListener('pagehide', () => {
                pendingOcr.forEach(cb => cb(null));
                pendingOcr.clear();
              });
              window.__BIRO_NATIVE__ = {
                platform: 'android',
                applicationId: ${JSONObject.quote(packageName)},
                updateChannel: 'main',
                legacyApplicationId: 'io.biro.cinema',
                migrationNonce: ${JSONObject.quote(migrationNonce)},
                isIpad: false,
                isTablet: ${if (isTablet) "true" else "false"},
                iosVersion: 0,
                liquidGlass: !${if (isTablet) "true" else "false"},
                nativeTabBar: !${if (isTablet) "true" else "false"},
                ocrEngine: 'android-mlkit-zh',
                syncState: function(p) {
                  try { BiroAndroidBridge.syncState(JSON.stringify(p || {})); } catch (e) {}
                },
                haptic: function(style) {
                  try { BiroAndroidBridge.haptic(style || 'light'); } catch (e) {}
                },
                setOrientation: function(mode, reason) {
                  const valid = (reason === 'player-enter' && mode === 'auto') ||
                    (reason === 'player-exit' && (mode === 'portrait' || mode === 'auto')) ||
                    (reason === 'user-fullscreen' && (mode === 'landscape' || mode === 'portrait'));
                  if (!valid) return false;
                  try { BiroAndroidBridge.setOrientationForPage(mode, reason, ocrPageToken); return true; } catch (e) { return false; }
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
                installApk: function(localPath, digest, version) {
                  try { return Boolean(BiroAndroidBridge.installApk(String(localPath || ''),String(digest || ''),String(version || ''))); } catch (e) { return false; }
                },
                openExternalUrl: function(url) {
                  try { BiroAndroidBridge.openExternalUrl(String(url || '')); } catch (e) {}
                },
                ocrProbe: function(imageB64, crop) {
                  if (pendingOcr.size) return Promise.resolve(null);
                  return new Promise(function(resolve) {
                    const id = ocrSeq++;
                    pendingOcr.set(id, resolve);
                    setTimeout(function() {
                      if (pendingOcr.has(id)) {
                        pendingOcr.delete(id);
                        resolve(null);
                      }
                    }, 4000);
                    try {
                      BiroAndroidBridge.ocrProbe(ocrPageToken, id, String(imageB64 || ''), crop ? JSON.stringify(crop) : '');
                    } catch (e) {
                      pendingOcr.delete(id);
                      resolve(null);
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
              window.__BIRO_ANDROID_BOOTSTRAPPED__ = true;
              if (window.__biroRefreshPlatform) window.__biroRefreshPlatform();
            })();
        """.trimIndent()
    }

    private fun injectNativeBootstrap() {
        if (!rendererTerminated && isBackendPage(webView.url)) webView.evaluateJavascript(nativeBootstrapScript(), null)
    }

    private fun resolveOcr(token: String, reqId: Int, generation: Long, jsonArrayStr: String?) {
        runOnUiThread {
            if (!isFinishing && !isDestroyed && !rendererTerminated && ::webView.isInitialized &&
                ocrPageGeneration == generation && ocrDocumentToken == token && isBackendPage(webView.url)) {
                val safeToken = JSONObject.quote(token)
                val result = jsonArrayStr ?: "null"
                webView.evaluateJavascript(
                    "window.__biroNativeOcrResolve && window.__biroNativeOcrResolve($safeToken, $reqId, $result);",
                    null,
                )
            }
        }
    }

    private fun pushSafeAreaInsets(insetsOpt: WindowInsetsCompat? = null) {
        if (rendererTerminated || !::webView.isInitialized || isFinishing || isDestroyed) return
        val insets = insetsOpt ?: ViewCompat.getRootWindowInsets(rootContainer) ?: return
        val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
        val navBar = insets.getInsets(WindowInsetsCompat.Type.navigationBars())
        val ime = insets.getInsets(WindowInsetsCompat.Type.ime())
        val imeVisible = insets.isVisible(WindowInsetsCompat.Type.ime()) || ime.bottom > 0
        isImeOpen = imeVisible
        liquidDock?.updateBottomInset(navBar.bottom)
        updateLiquidDockVisibility(animated = true)
        val density = resources.displayMetrics.density.coerceAtLeast(1f)
        val topDp = (bars.top / density).toInt()
        val botDp = (bars.bottom / density).toInt()
        val leftDp = (bars.left / density).toInt()
        val rightDp = (bars.right / density).toInt()
        val js = """
            if (document.documentElement) document.documentElement.style.setProperty('--safe-top','${topDp}px');
            if (document.documentElement) document.documentElement.style.setProperty('--safe-bottom','${botDp}px');
            if (document.documentElement) document.documentElement.style.setProperty('--safe-left','${leftDp}px');
            if (document.documentElement) document.documentElement.style.setProperty('--safe-right','${rightDp}px');
            if (document.body) document.body.classList.toggle('ime-open', $imeVisible);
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
                if (rendererTerminated || isFinishing || isDestroyed || !isBackendPage(webView.url)) return@runOnUiThread
                try {
                    val obj = JSONObject(jsonStr)
                    val tab = obj.optString("tab", currentTabKey)
                    val theme = obj.optString("theme", "dark")
                    val playerOpen = obj.optBoolean("playerOpen", false)
                    val searchOpen = obj.optBoolean("searchOpen", false)
                    val detailOpen = obj.optBoolean("detailOpen", false)
                    val modalOpen = obj.optBoolean("modalOpen", false)
                    val nextDark = theme != "light"
                    isSearchOpen = searchOpen
                    isDetailOpen = detailOpen
                    isModalOpen = modalOpen
                    if (tab in ALLOWED_DOCK_TABS) {
                        currentTabKey = tab
                        liquidDock?.setActiveTab(tab, animate = true)
                    }
                    if (nextDark != isDarkTheme || playerOpen != isPlayerOpen) {
                        isDarkTheme = nextDark
                        isPlayerOpen = playerOpen
                        if (!isPlayerOpen) playbackRunning = false
                        val bgColor = if (isDarkTheme) Color.parseColor("#000000") else Color.parseColor("#F2F2F7")
                        rootContainer.setBackgroundColor(bgColor)
                        webView.setBackgroundColor(bgColor)
                        applySystemBars(dark = isDarkTheme || isPlayerOpen, immersive = isPlayerOpen)
                        updatePipParams()
                    }
                    liquidDock?.setDarkTheme(isDarkTheme)
                    updateLiquidDockVisibility(animated = true)
                } catch (_: Throwable) {
                }
            }
        }

        @JavascriptInterface
        fun haptic(style: String) {
            if (style != "speed" && style != "lock" && style != "medium") return
            runOnUiThread {
                if (!rendererTerminated && !isFinishing && !isDestroyed && isBackendPage(webView.url))
                    webView.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
            }
        }

        @JavascriptInterface
        fun setOcrSession(token: String) {
            if (!Regex("[0-9a-f]{32}").matches(token)) return
            val generation = ocrPageGeneration
            runOnUiThread {
                if (generation == ocrPageGeneration && !rendererTerminated && !isFinishing && !isDestroyed && isBackendPage(webView.url)) {
                    ocrDocumentToken = token
                }
            }
        }

        @JavascriptInterface
        fun ocrProbe(token: String, reqId: Int, imageB64: String, cropJson: String) {
            if (!Regex("[0-9a-f]{32}").matches(token) || reqId <= 0) return
            // Reject before posting a closure that could retain a large frame.
            // Busy requests enqueue only small identity/status data, never pixels.
            if (imageB64.length > MAX_OCR_ENCODED || cropJson.length > 128 || !ocrInFlight.compareAndSet(false, true)) {
                runOnUiThread { resolveOcr(token, reqId, ocrPageGeneration, null) }
                return
            }
            runOnUiThread {
                if (rendererTerminated || isFinishing || isDestroyed || ocrActivityClosed.get() ||
                    !isBackendPage(webView.url) || ocrDocumentToken != token) {
                    ocrInFlight.set(false)
                    return@runOnUiThread
                }
                val generation = ocrPageGeneration
                try {
                    ocrExecutor.execute {
                        var fullBmp: Bitmap? = null
                        var croppedBmp: Bitmap? = null
                        val finished = AtomicBoolean(false)
                        fun finish(result: String?) {
                            if (!finished.compareAndSet(false, true)) return
                            runCatching { croppedBmp?.takeIf { it !== fullBmp && !it.isRecycled }?.recycle() }
                            runCatching { fullBmp?.takeIf { !it.isRecycled }?.recycle() }
                            ocrInFlight.set(false)
                            resolveOcr(token, reqId, generation, result)
                        }
                        try {
                            if (ocrActivityClosed.get()) { finish(null); return@execute }
                            val rawB64 = imageB64.indexOf("base64,").let { idx ->
                                if (idx >= 0) imageB64.substring(idx + 7) else imageB64
                            }.trim()
                            if (rawB64.isEmpty() || rawB64.length > MAX_OCR_ENCODED) { finish(null); return@execute }
                            val bytes = Base64.decode(rawB64, Base64.DEFAULT)
                            if (bytes.isEmpty() || bytes.size > MAX_OCR_BYTES) { finish(null); return@execute }
                            // Read image dimensions without allocating decoded pixels.
                            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
                            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
                            val w = bounds.outWidth
                            val h = bounds.outHeight
                            val mime = bounds.outMimeType ?: ""
                            if (w !in 1..MAX_OCR_AXIS || h !in 1..MAX_OCR_AXIS ||
                                w.toLong() * h.toLong() > MAX_OCR_PIXELS ||
                                mime !in setOf("image/jpeg", "image/png", "image/webp")) {
                                finish(null); return@execute
                            }
                            fullBmp = BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
                            val decoded = fullBmp
                            if (decoded == null || decoded.width != w || decoded.height != h) {
                                finish(null); return@execute
                            }
                            val fullW = w
                            val fullH = h
                            var offsetX = 0
                            var offsetY = 0
                            var targetBmp = decoded
                            if (cropJson.isNotBlank()) {
                                val arr = JSONArray(cropJson)
                                if (arr.length() != 4) { finish(null); return@execute }
                                val coords = (0 until 4).map { arr.optDouble(it, Double.NaN) }
                                if (coords.any { !it.isFinite() || it !in 0.0..1.0 } ||
                                    coords[2] <= coords[0] || coords[3] <= coords[1]) {
                                    finish(null); return@execute
                                }
                                val px0 = (coords[0] * fullW).toInt().coerceIn(0, fullW - 1)
                                val py0 = (coords[1] * fullH).toInt().coerceIn(0, fullH - 1)
                                val px1 = (coords[2] * fullW).toInt().coerceIn(px0 + 1, fullW)
                                val py1 = (coords[3] * fullH).toInt().coerceIn(py0 + 1, fullH)
                                if (px1-px0 < fullW || py1-py0 < fullH) {
                                    val sub = Bitmap.createBitmap(decoded, px0, py0, px1-px0, py1-py0)
                                    croppedBmp = sub
                                    targetBmp = sub
                                    offsetX = px0
                                    offsetY = py0
                                }
                            }
                            if (ocrActivityClosed.get()) { finish(null); return@execute }
                            val recognizer = textRecognizer
                            if (ocrActivityClosed.get()) {
                                runCatching { recognizer.close() }
                                finish(null); return@execute
                            }
                            recognizer.process(InputImage.fromBitmap(targetBmp, 0))
                                .addOnSuccessListener { visionText ->
                                    try {
                                        val out = JSONArray()
                                        loop@ for (block in visionText.textBlocks) {
                                            for (line in block.lines) {
                                                val text = line.text.trim()
                                                val box = line.boundingBox ?: continue
                                                if (text.isEmpty()) continue
                                                val x0 = ((offsetX + box.left).toDouble() / fullW).coerceIn(0.0, 1.0)
                                                val y0 = ((offsetY + box.top).toDouble() / fullH).coerceIn(0.0, 1.0)
                                                val x1 = ((offsetX + box.right).toDouble() / fullW).coerceIn(0.0, 1.0)
                                                val y1 = ((offsetY + box.bottom).toDouble() / fullH).coerceIn(0.0, 1.0)
                                                if (x1 > x0 && y1 > y0) {
                                                    out.put(JSONObject().apply {
                                                        put("text", text.take(512))
                                                        put("x0", x0); put("y0", y0); put("x1", x1); put("y1", y1)
                                                    })
                                                    if (out.length() >= 512) break@loop
                                                }
                                            }
                                        }
                                        // Only successful recognition may be [].
                                        finish(out.toString())
                                    } catch (_: Throwable) { finish(null) }
                                }
                                .addOnFailureListener { finish(null) }
                                .addOnCanceledListener { finish(null) }
                        } catch (_: Throwable) { finish(null) }
                    }
                } catch (_: Throwable) {
                    ocrInFlight.set(false)
                    resolveOcr(token, reqId, generation, null)
                }
            }
        }

        @JavascriptInterface
        fun setOrientationForPage(mode: String, reason: String, token: String) {
            val valid = (reason == "player-enter" && mode == "auto") ||
                (reason == "player-exit" && (mode == "portrait" || mode == "auto")) ||
                (reason == "user-fullscreen" && (mode == "landscape" || mode == "portrait"))
            if (!valid || !Regex("[0-9a-f]{32}").matches(token)) return
            val generation = ocrPageGeneration
            runOnUiThread {
                if (generation != ocrPageGeneration || ocrDocumentToken != token ||
                    rendererTerminated || isFinishing || isDestroyed || !isBackendPage(webView.url)) return@runOnUiThread
                if (reason == "user-fullscreen" && !isPlayerOpen) return@runOnUiThread
                val target = when (mode) {
                    "landscape" -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
                    "portrait" -> ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
                    // Restore the app's normal system policy; never force
                    // FULL_SENSOR or SCREEN_ORIENTATION_LOCKED for a UI lock.
                    "auto" -> ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
                    else -> return@runOnUiThread
                }
                if (requestedOrientation != target) requestedOrientation = target
            }
        }

        @JavascriptInterface
        fun setPlaybackRunning(running: Boolean) {
            runOnUiThread {
                if (!rendererTerminated && !isFinishing && !isDestroyed && isBackendPage(webView.url) && playbackRunning != running) {
                    playbackRunning = running
                    updatePipParams()
                }
            }
        }

        @JavascriptInterface
        fun updatePipState(active: Boolean, aspectW: Int, aspectH: Int) {
            runOnUiThread {
                if (rendererTerminated || isFinishing || isDestroyed || !isBackendPage(webView.url)) return@runOnUiThread
                isPlayerOpen = active
                if (!active) playbackRunning = false
                if (aspectW > 0 && aspectH > 0) {
                    pipAspectW = aspectW
                    pipAspectH = aspectH
                }
                updatePipParams()
                updateLiquidDockVisibility(animated = true)
            }
        }

        @JavascriptInterface
        fun enterPip(aspectW: Int, aspectH: Int): Boolean {
            if (!platformMonitor.supportsPip) return false
            runOnUiThread {
                if (!rendererTerminated && !isFinishing && !isDestroyed) {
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

        private fun installRejected(): Boolean {
            runOnUiThread {
                webView.evaluateJavascript(
                    "window.dispatchEvent(new CustomEvent('biro-toast',{detail:'APK 官方摘要、包名、版本或签名校验失败；请查看官方发布页。'}));",
                    null,
                )
            }
            return false
        }

        private fun sha256File(file: File): String {
            val digest=MessageDigest.getInstance("SHA-256")
            file.inputStream().use { stream ->
                val buffer=ByteArray(65536)
                while(true){val n=stream.read(buffer);if(n<0)break;digest.update(buffer,0,n)}
            }
            return digest.digest().joinToString("") { "%02x".format(it.toInt() and 0xff) }
        }

        @Suppress("DEPRECATION")
        private fun verifiedSignerSet(info: PackageInfo): Set<String> {
            val signatures=if(Build.VERSION.SDK_INT>=Build.VERSION_CODES.P)info.signingInfo?.apkContentsSigners else info.signatures
            return signatures?.map { sig ->
                MessageDigest.getInstance("SHA-256").digest(sig.toByteArray())
                    .joinToString("") { "%02x".format(it.toInt() and 0xff) }
            }?.toSet() ?: emptySet()
        }

        // A bridge caller cannot validate an arbitrary private file by
        // supplying its own digest: the in-process official updater must
        // confirm the exact currently ready package, version and path.
        private fun officialApkHandoff(path: File, digest: String, version: String): Boolean {
            if(backendPort<=0)return false
            val connection=(URL("http://127.0.0.1:$backendPort/api/updater/install").openConnection(Proxy.NO_PROXY) as HttpURLConnection)
            return try{
                connection.requestMethod="POST"
                connection.instanceFollowRedirects=false
                connection.connectTimeout=3000
                connection.readTimeout=20000
                connection.doOutput=true
                connection.setRequestProperty("Content-Type","application/json")
                val body=JSONObject().put("confirmed",true).put("version",version).put("sha256",digest).toString().toByteArray(Charsets.UTF_8)
                connection.setFixedLengthStreamingMode(body.size)
                connection.outputStream.use{it.write(body)}
                if(connection.responseCode!=200)return false
                val bytes=connection.inputStream.use{input->
                    val output=java.io.ByteArrayOutputStream()
                    val buffer=ByteArray(4096)
                    while(true){val n=input.read(buffer);if(n<0)break;if(output.size()+n>65536)return false;output.write(buffer,0,n)}
                    output.toByteArray()
                }
                val reply=JSONObject(String(bytes,Charsets.UTF_8))
                reply.optBoolean("ok")&&reply.optString("action")=="android_apk_intent"&&
                    reply.optString("version")==version&&reply.optString("sha256").equals(digest,true)&&
                    File(reply.optString("local_path")).canonicalFile==path
            }catch(_:Throwable){false}finally{connection.disconnect()}
        }

        @Suppress("DEPRECATION")
        @JavascriptInterface
        fun installApk(localPath: String, expectedSha256: String, expectedVersion: String): Boolean {
            val apkFile=try{
                val root=File(filesDir,"biro_data/updates").canonicalFile
                val file=File(localPath).canonicalFile
                if(!expectedSha256.matches(Regex("[0-9a-fA-F]{64}"))||
                    !expectedVersion.matches(Regex("(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)"))||
                    file.parentFile!=root||file.name!="Biro-Android-$expectedVersion.apk"||!file.isFile)return installRejected()
                if(!officialApkHandoff(file,expectedSha256,expectedVersion)||!sha256File(file).equals(expectedSha256,true))return installRejected()
                val flags=if(Build.VERSION.SDK_INT>=Build.VERSION_CODES.P)PackageManager.GET_SIGNING_CERTIFICATES else PackageManager.GET_SIGNATURES
                val existing=packageManager.getPackageInfo(packageName,flags)
                val archive=packageManager.getPackageArchiveInfo(file.path,flags)?:return installRejected()
                val existingCode=if(Build.VERSION.SDK_INT>=Build.VERSION_CODES.P)existing.longVersionCode else existing.versionCode.toLong()
                val archiveCode=if(Build.VERSION.SDK_INT>=Build.VERSION_CODES.P)archive.longVersionCode else archive.versionCode.toLong()
                if(archive.packageName!=packageName||archive.versionName!=expectedVersion||archiveCode<=existingCode)return installRejected()
                file
            }catch(_:Throwable){return installRejected()}
            runOnUiThread {
                try {
                    if(rendererTerminated||!isBackendPage(webView.url))return@runOnUiThread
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
        fun getSystemVolume(): Float {
            return try {
                val am = getSystemService(Context.AUDIO_SERVICE) as AudioManager
                val max = am.getStreamMaxVolume(AudioManager.STREAM_MUSIC).coerceAtLeast(1)
                val cur = am.getStreamVolume(AudioManager.STREAM_MUSIC).coerceIn(0, max)
                cur.toFloat() / max.toFloat()
            } catch (_: Throwable) {
                0.85f
            }
        }

        @JavascriptInterface
        fun setSystemVolume(level: Float) {
            val clamped = level.coerceIn(0f, 1f)
            runOnUiThread {
                if (rendererTerminated || isFinishing || isDestroyed || !isBackendPage(webView.url)) return@runOnUiThread
                try {
                    val am = getSystemService(Context.AUDIO_SERVICE) as AudioManager
                    val max = am.getStreamMaxVolume(AudioManager.STREAM_MUSIC).coerceAtLeast(1)
                    val target = kotlin.math.round(clamped * max).toInt().coerceIn(0, max)
                    am.setStreamVolume(AudioManager.STREAM_MUSIC, target, 0)
                } catch (_: Throwable) {
                }
            }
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

        @JavascriptInterface
        fun startCloudDriveAuth(provider: String) {
            val prov = provider.trim().lowercase()
            val spec: Triple<String, String, List<String>> = when (prov) {
                "quark" -> Triple("夸克网盘", "https://pan.quark.cn/", listOf("https://pan.quark.cn", "https://drive-pc.quark.cn", "https://quark.cn"))
                "uc" -> Triple("UC 网盘", "https://drive.uc.cn/", listOf("https://drive.uc.cn", "https://pc-api.uc.cn", "https://uc.cn"))
                "baidu" -> Triple("百度网盘", "https://pan.baidu.com/disk/main", listOf("https://pan.baidu.com", "https://baidu.com"))
                "aliyun" -> Triple("阿里云盘", "https://www.alipan.com/drive", listOf("https://www.alipan.com", "https://alipan.com"))
                "123" -> Triple("123 云盘", "https://www.123pan.com/", listOf("https://www.123pan.com", "https://www.123684.com", "https://www.123865.com"))
                "115" -> Triple("115 网盘", "https://115.com/", listOf("https://115.com", "https://webapi.115.com"))
                "tianyi" -> Triple("天翼云盘", "https://cloud.189.cn/", listOf("https://cloud.189.cn", "https://e.189.cn"))
                "xunlei" -> Triple("迅雷云盘", "https://pan.xunlei.com/", listOf("https://pan.xunlei.com"))
                "mobile" -> Triple("移动云盘", "https://yun.139.com/", listOf("https://yun.139.com"))
                "pikpak" -> Triple("PikPak", "https://mypikpak.com/", listOf("https://mypikpak.com"))
                else -> return
            }
            runOnUiThread {
                if (rendererTerminated || isFinishing || isDestroyed || !isBackendPage(webView.url)) return@runOnUiThread
                val (label, loginUrl, cookieDomains) = spec
                val dialog = Dialog(this@MainActivity, android.R.style.Theme_Black_NoTitleBar_Fullscreen)
                val container = LinearLayout(this@MainActivity).apply {
                    orientation = LinearLayout.VERTICAL
                    setBackgroundColor(Color.parseColor("#0B0C10"))
                }
                val topBar = LinearLayout(this@MainActivity).apply {
                    orientation = LinearLayout.HORIZONTAL
                    gravity = Gravity.CENTER_VERTICAL
                    setPadding(24, 32, 24, 20)
                    setBackgroundColor(Color.parseColor("#14161D"))
                }
                val cancelBtn = Button(this@MainActivity).apply {
                    text = "取消"
                    setTextColor(Color.WHITE)
                    setBackgroundColor(Color.TRANSPARENT)
                    setOnClickListener { dialog.dismiss() }
                }
                val titleView = TextView(this@MainActivity).apply {
                    text = "授权登录 · $label"
                    setTextColor(Color.WHITE)
                    textSize = 15f
                    gravity = Gravity.CENTER
                    layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
                }
                val captureBtn = Button(this@MainActivity).apply {
                    text = "立即提取"
                    setTextColor(Color.parseColor("#111111"))
                    setBackgroundColor(Color.WHITE)
                }
                topBar.addView(cancelBtn)
                topBar.addView(titleView)
                topBar.addView(captureBtn)

                val authWv = WebView(this@MainActivity).apply {
                    layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f)
                    settings.javaScriptEnabled = true
                    settings.domStorageEnabled = true
                    settings.databaseEnabled = true
                    settings.userAgentString = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36"
                }
                val cm = CookieManager.getInstance()
                cm.setAcceptCookie(true)
                cm.setAcceptThirdPartyCookies(authWv, true)

                var delivered = false
                fun finishWithCred(cred: String) {
                    if (delivered || cred.isBlank()) return
                    delivered = true
                    runCatching { dialog.dismiss() }
                    runCatching { authWv.destroy() }
                    val pJson = JSONObject.quote(prov)
                    val cJson = JSONObject.quote(cred.trim())
                    webView.evaluateJavascript(
                        "window.__biroCloudAuthCaptured && window.__biroCloudAuthCaptured($pJson, $cJson);",
                        null,
                    )
                }

                fun mergeCookies(currentUrl: String?): String {
                    cm.flush()
                    val map = LinkedHashMap<String, String>()
                    val urls = buildList {
                        addAll(cookieDomains)
                        if (!currentUrl.isNullOrBlank()) add(currentUrl)
                    }
                    for (u in urls) {
                        val raw = cm.getCookie(u) ?: continue
                        for (part in raw.split(";")) {
                            val idx = part.indexOf('=')
                            if (idx > 0) {
                                val k = part.substring(0, idx).trim()
                                val v = part.substring(idx + 1).trim()
                                if (k.isNotEmpty()) map[k] = v
                            }
                        }
                    }
                    return map.entries.joinToString("; ") { "${it.key}=${it.value}" }
                }

                fun tryCapture(currentUrl: String?, force: Boolean) {
                    if (delivered) return
                    val ck = mergeCookies(currentUrl)
                    val tokenJs = when (prov) {
                        "123" -> "(function(){try{return String(localStorage.getItem('authorToken')||'').replace(/^Bearer\\s+/i,'').trim();}catch(e){return '';}})()"
                        "aliyun" -> "(function(){try{return String(JSON.parse(localStorage.getItem('token')||'{}').refresh_token||'').trim();}catch(e){return '';}})()"
                        else -> "''"
                    }
                    authWv.evaluateJavascript(tokenJs) { rawTok ->
                        val tok = (rawTok ?: "").trim().trim('"').replace("\\\"", "\"")
                        val cred: String? = when (prov) {
                            "quark", "uc" -> if (ck.contains("__pus=") || ck.contains("__puus=") || (force && ck.isNotEmpty())) ck else null
                            "baidu" -> if ((ck.contains("BDUSS=") && ck.contains("STOKEN=")) || (force && ck.isNotEmpty())) ck else null
                            "123" -> if (tok.length >= 16) tok else if (force && tok.isNotEmpty()) tok else if (force && ck.isNotEmpty()) ck else null
                            "aliyun" -> if (tok.length >= 16) tok else null
                            "115" -> if ((ck.contains("UID=") && ck.contains("CID=") && ck.contains("SEID=")) || (force && ck.isNotEmpty())) ck else null
                            "tianyi" -> if (ck.contains("COOKIE_LOGIN_USER=") || (force && ck.isNotEmpty())) ck else null
                            else -> if (tok.isNotEmpty()) tok else if (force && ck.isNotEmpty()) ck else null
                        }
                        if (!cred.isNullOrBlank()) finishWithCred(cred)
                    }
                }

                captureBtn.setOnClickListener { tryCapture(authWv.url, force = true) }
                authWv.webViewClient = object : WebViewClient() {
                    override fun onPageFinished(view: WebView?, url: String?) {
                        super.onPageFinished(view, url)
                        tryCapture(url, force = false)
                    }
                }
                dialog.setOnDismissListener { runCatching { authWv.destroy() } }
                container.addView(topBar)
                container.addView(authWv)
                dialog.setContentView(container)
                dialog.show()
                authWv.loadUrl(loginUrl)
            }
        }
    }
}
