package io.biro.cinema

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapShader
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.LinearGradient
import android.graphics.Matrix
import android.graphics.Outline
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.graphics.RenderEffect
import android.graphics.RuntimeShader
import android.graphics.Shader
import android.graphics.Typeface
import android.os.Build
import android.os.SystemClock
import android.util.TypedValue
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.VelocityTracker
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewOutlineProvider
import android.view.ViewTreeObserver
import android.widget.FrameLayout
import androidx.annotation.RequiresApi
import androidx.dynamicanimation.animation.DynamicAnimation
import androidx.dynamicanimation.animation.FloatValueHolder
import androidx.dynamicanimation.animation.SpringAnimation
import androidx.dynamicanimation.animation.SpringForce
import java.lang.ref.WeakReference
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min

/**
 * Native Android floating Liquid Glass 5-tab Dock with:
 *  - Golden proportion capsule geometry: min(screenWidth - 28dp, 384dp) x 62dp, 31dp radius
 *  - Multi-tier real-time glass backdrop:
 *      1) OEM native hardware compositor blur (HyperOS/ColorOS/OriginOS/MagicOS/OneUI/AOSP)
 *      2) API 33+ AGSL RuntimeShader refraction + RGB dispersion + live droplet lens coupling
 *      3) API 31-32 RenderEffect GPU blur over downsampled backdrop strip
 *      4) API 26-30 pure neutral translucent capsule with crisp Fresnel rim
 *  - 120Hz androidx.dynamicanimation SpringAnimation droplet physics + finger scrubbing
 */
@SuppressLint("ViewConstructor")
class BiroAndroidLiquidDock(
    context: Context,
    backdropSourceView: View,
) : FrameLayout(context) {

    private data class TabSpec(val key: String, val label: String)

    companion object {
        private val TABS = listOf(
            TabSpec("home", "发现"),
            TabSpec("all", "分类"),
            TabSpec("ai_short_drama", "AI短剧"),
            TabSpec("library", "片库"),
            TabSpec("profile", "我的"),
        )

        private const val CAPTURE_SCALE = 0.30f
        private const val CAPTURE_MIN_INTERVAL_MS = 48L
        private const val DOCK_HEIGHT_DP = 62f
        private const val DOCK_CORNER_DP = 31f
        private const val DOCK_MAX_WIDTH_DP = 384f
        private const val DOCK_SIDE_MARGIN_DP = 14f
        private const val DOCK_BASE_BOTTOM_MARGIN_DP = 10f

        private const val LIQUID_GLASS_AGSL = """
            uniform shader backdrop;
            uniform float2 resolution;
            uniform float2 dropletCenter;
            uniform float dropletRadius;
            uniform float isDark;

            float sdRoundedBox(float2 p, float2 b, float r) {
                float2 q = abs(p) - b + float2(r);
                return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r;
            }

            half4 sampleSoft(float2 uv, float2 res) {
                float2 lo = float2(1.0);
                float2 hi = res - float2(1.0);
                float inner = 9.0;
                float diag = 14.0 * 0.7071;
                half4 c = backdrop.eval(clamp(uv, lo, hi)) * 0.20;
                c += backdrop.eval(clamp(uv + float2(inner, 0.0), lo, hi)) * 0.12;
                c += backdrop.eval(clamp(uv + float2(-inner, 0.0), lo, hi)) * 0.12;
                c += backdrop.eval(clamp(uv + float2(0.0, inner), lo, hi)) * 0.12;
                c += backdrop.eval(clamp(uv + float2(0.0, -inner), lo, hi)) * 0.12;
                c += backdrop.eval(clamp(uv + float2(diag, diag), lo, hi)) * 0.08;
                c += backdrop.eval(clamp(uv + float2(-diag, diag), lo, hi)) * 0.08;
                c += backdrop.eval(clamp(uv + float2(diag, -diag), lo, hi)) * 0.08;
                c += backdrop.eval(clamp(uv + float2(-diag, -diag), lo, hi)) * 0.08;
                return c;
            }

            half4 main(float2 fragCoord) {
                float2 res = max(resolution, float2(1.0, 1.0));
                float2 halfRes = res * 0.5;
                float cornerR = halfRes.y;
                float2 p = fragCoord - halfRes;
                float dist = sdRoundedBox(p, halfRes, cornerR);

                // Approximate outward capsule normal for rim refraction
                float eps = 1.5;
                float gx = sdRoundedBox(p + float2(eps, 0.0), halfRes, cornerR)
                         - sdRoundedBox(p - float2(eps, 0.0), halfRes, cornerR);
                float gy = sdRoundedBox(p + float2(0.0, eps), halfRes, cornerR)
                         - sdRoundedBox(p - float2(0.0, eps), halfRes, cornerR);
                float2 normal = normalize(float2(gx, gy) + float2(0.0001));

                float edgeDepth = clamp(-dist / max(cornerR * 0.58, 1.0), 0.0, 1.0);
                float rimCurve = pow(1.0 - edgeDepth, 2.2);

                // Coupled active droplet elliptical lens displacement
                float2 uvNorm = fragCoord / res;
                float2 dropDelta = uvNorm - dropletCenter;
                float dropRx = max(dropletRadius, 0.08);
                float dropRy = 0.42;
                float2 dropScaled = float2(dropDelta.x / dropRx, dropDelta.y / dropRy);
                float dropDist = length(dropScaled);
                float dropRim = smoothstep(1.18, 0.72, dropDist) * smoothstep(0.15, 0.88, dropDist);
                float2 dropDir = normalize(dropDelta + float2(0.0001));

                float2 refractOffset = -normal * (rimCurve * 7.5) - dropDir * (dropRim * 4.2);
                float2 baseCoord = clamp(fragCoord + refractOffset, float2(1.0), res - float2(1.0));

                // Subtle physical RGB chromatic dispersion along curved glass edges
                float dispMag = (rimCurve * 1.45) + (dropRim * 0.95);
                float2 dispVec = normal * dispMag;

                half4 cR = sampleSoft(baseCoord + dispVec, res);
                half4 cG = sampleSoft(baseCoord, res);
                half4 cB = sampleSoft(baseCoord - dispVec, res);
                float3 refracted = float3(cR.r, cG.g, cB.b);

                // Strictly neutral R=G=B tint (zero blue tint, zero milky washout)
                float3 neutralBase = mix(float3(0.98, 0.98, 0.98), float3(0.078, 0.078, 0.078), isDark);
                float tintStrength = mix(0.66, 0.60, isDark);
                float3 color = mix(refracted, neutralBase, tintStrength);

                // Fresnel top specular rim + delicate bottom depth rim
                float topFactor = clamp(-normal.y, 0.0, 1.0);
                float fresnel = pow(1.0 - edgeDepth, 4.5);
                float topSpec = fresnel * (0.12 + 0.24 * topFactor) * mix(1.0, 0.65, isDark);
                float dropSpec = dropRim * mix(0.07, 0.11, isDark);
                color = clamp(color + float3(topSpec + dropSpec), 0.0, 1.0);

                float alpha = smoothstep(0.8, -0.8, dist);
                return half4(color * alpha, alpha);
            }
        """
    }

    var onTabSelected: ((String) -> Unit)? = null

    private val density = resources.displayMetrics.density.coerceAtLeast(1f)
    private val scaledDensity = resources.displayMetrics.scaledDensity.coerceAtLeast(1f)
    private val dockHeightPx = dp(DOCK_HEIGHT_DP).toInt()
    private val cornerRadiusPx = dp(DOCK_CORNER_DP)
    private val maxWidthPx = dp(DOCK_MAX_WIDTH_DP).toInt()
    private val sideMarginPx = dp(DOCK_SIDE_MARGIN_DP).toInt()
    private val baseBottomMarginPx = dp(DOCK_BASE_BOTTOM_MARGIN_DP).toInt()
    private val touchSlop = ViewConfiguration.get(context).scaledTouchSlop.toFloat()

    private val backdropSourceRef = WeakReference(backdropSourceView)
    private val backdropView: BackdropRenderView

    private var glassTier: GlassTier = OemGlassAdapter.resolveGlassTier(false)
    private var oemBlurApplied = false
    private var isDarkTheme = true
    private var dockVisible = true
    private var bottomInsetPx = 0

    // Reusable offscreen capture buffers (zero per-frame allocation)
    private var backdropBitmap: Bitmap? = null
    private var backdropCanvas: Canvas? = null
    private var backdropShader: BitmapShader? = null
    private val shaderMatrix = Matrix()
    private val dockScreenLoc = IntArray(2)
    private val sourceScreenLoc = IntArray(2)
    private var isCapturingBackdrop = false
    private var selfInvalidating = false
    private var lastCaptureTimeMs = 0L

    // API 33+ AGSL shader object (typed as Any? for API 26 compatibility)
    private var agslShaderObj: Any? = null
    private var agslFailed = false

    // Tab & gesture state
    private var activeIndex = 0
    private var visualIndex = 0
    private var isPointerDown = false
    private var isDragging = false
    private var downX = 0f
    private var downY = 0f
    private var velocityTracker: VelocityTracker? = null

    // 120Hz SpringAnimation holders
    private val dropletXHolder = FloatValueHolder(0f)
    private val dropletScaleXHolder = FloatValueHolder(1f)
    private val dropletScaleYHolder = FloatValueHolder(1f)
    private val dropletLiftHolder = FloatValueHolder(0f)
    private val iconLiftHolder = FloatValueHolder(0f)
    private val visibilityTransYHolder = FloatValueHolder(0f)

    private var dropletX = 0f
    private var dropletVelocity = 0f
    private var dropletScaleX = 1f
    private var dropletScaleY = 1f
    private var velStretchX = 1f
    private var velStretchY = 1f
    private var dropletLift = 0f
    private var iconLift = 0f
    private var dropletInitialized = false

    private val dropletXSpring = SpringAnimation(dropletXHolder).apply {
        spring = SpringForce(0f).apply {
            stiffness = 380f
            dampingRatio = 0.72f
        }
        addUpdateListener { _, value, velocity ->
            dropletX = value
            dropletVelocity = velocity
            // Organic velocity-coupled horizontal stretch kept independent from scale springs
            if (!isDragging) {
                val speedFactor = (abs(velocity) / 2600f).coerceIn(0f, 1f)
                if (speedFactor > 0.02f) {
                    velStretchX = 1f + speedFactor * 0.18f
                    velStretchY = 1f - speedFactor * 0.08f
                } else {
                    velStretchX = 1f
                    velStretchY = 1f
                }
            } else {
                velStretchX = 1f
                velStretchY = 1f
            }
            if (glassTier == GlassTier.AGSL_LIQUID) {
                selfInvalidating = true
                backdropView.invalidate()
            }
            invalidate()
        }
        addEndListener { _, _, _, _ ->
            dropletVelocity = 0f
            velStretchX = 1f
            velStretchY = 1f
            if (!isDragging) {
                animateDropletScale(1f, 1f)
            }
        }
    }

    private val dropletScaleXSpring = SpringAnimation(dropletScaleXHolder).apply {
        minimumVisibleChange = DynamicAnimation.MIN_VISIBLE_CHANGE_SCALE
        spring = SpringForce(1f).apply {
            stiffness = 460f
            dampingRatio = 0.65f
        }
        addUpdateListener { _, value, _ ->
            dropletScaleX = value
            invalidate()
        }
    }

    private val dropletScaleYSpring = SpringAnimation(dropletScaleYHolder).apply {
        minimumVisibleChange = DynamicAnimation.MIN_VISIBLE_CHANGE_SCALE
        spring = SpringForce(1f).apply {
            stiffness = 460f
            dampingRatio = 0.65f
        }
        addUpdateListener { _, value, _ ->
            dropletScaleY = value
            invalidate()
        }
    }

    private val dropletLiftSpring = SpringAnimation(dropletLiftHolder).apply {
        minimumVisibleChange = DynamicAnimation.MIN_VISIBLE_CHANGE_SCALE
        spring = SpringForce(0f).apply {
            stiffness = 520f
            dampingRatio = 0.78f
        }
        addUpdateListener { _, value, _ ->
            dropletLift = value.coerceIn(0f, 1.2f)
            if (glassTier == GlassTier.AGSL_LIQUID) {
                selfInvalidating = true
                backdropView.invalidate()
            }
            invalidate()
        }
    }

    private val iconLiftSpring = SpringAnimation(iconLiftHolder).apply {
        minimumVisibleChange = DynamicAnimation.MIN_VISIBLE_CHANGE_SCALE
        spring = SpringForce(0f).apply {
            stiffness = 500f
            dampingRatio = 0.60f
        }
        addUpdateListener { _, value, _ ->
            iconLift = value
            invalidate()
        }
    }

    private val settleScaleRunnable = Runnable {
        if (!isDragging) animateDropletScale(1f, 1f)
    }

    private val visibilityTransYSpring = SpringAnimation(visibilityTransYHolder).apply {
        spring = SpringForce(0f).apply {
            stiffness = 420f
            dampingRatio = 0.84f
        }
        addUpdateListener { _, value, _ ->
            translationY = value
        }
        addEndListener { _, canceled, _, _ ->
            if (!canceled && !dockVisible) {
                backdropView.visibility = View.GONE
                visibility = View.GONE
            }
        }
    }

    // Pre-allocated drawing objects (zero per-frame GC churn)
    private val dockRect = RectF()
    private val dropletRect = RectF()
    private val rimRect = RectF()
    private val capsuleClipPath = Path()
    private val iconPath = Path()
    private val auxRect = RectF()

    private val rimBorderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = dp(0.75f)
    }
    private val dropletFillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
    }
    private val dropletRimPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = dp(0.8f)
    }
    private val iconStrokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
        strokeWidth = dp(1.75f)
    }
    private val iconFillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
    }
    private val labelPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        textAlign = Paint.Align.CENTER
        textSize = sp(10.5f)
        typeface = Typeface.create(Typeface.SANS_SERIF, Typeface.NORMAL)
    }
    private val activeTypeface = Typeface.create(Typeface.SANS_SERIF, Typeface.BOLD)
    private val normalTypeface = Typeface.create(Typeface.SANS_SERIF, Typeface.NORMAL)

    private val preDrawListener = ViewTreeObserver.OnPreDrawListener {
        if (selfInvalidating) {
            selfInvalidating = false
            return@OnPreDrawListener true
        }
        if ((glassTier == GlassTier.AGSL_LIQUID || glassTier == GlassTier.RENDER_EFFECT_BLUR) &&
            dockVisible && isAttachedToWindow && visibility == View.VISIBLE &&
            alpha > 0.02f && !isCapturingBackdrop
        ) {
            captureBackdropIfNeeded(force = false)
        }
        true
    }

    init {
        setWillNotDraw(false)
        clipChildren = false
        clipToPadding = false
        isClickable = true
        isFocusable = true
        isHapticFeedbackEnabled = true
        elevation = dp(12f)
        outlineProvider = CapsuleOutlineProvider()
        clipToOutline = false

        backdropView = BackdropRenderView(context).apply {
            outlineProvider = CapsuleOutlineProvider()
            clipToOutline = true
        }
        addView(
            backdropView,
            LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT),
        )

        updateRimShaders(0, 0)
    }

    private inner class CapsuleOutlineProvider : ViewOutlineProvider() {
        override fun getOutline(view: View, outline: Outline) {
            if (view.width > 0 && view.height > 0) {
                outline.setRoundRect(0, 0, view.width, view.height, cornerRadiusPx)
            }
        }
    }

    private inner class BackdropRenderView(context: Context) : View(context) {
        private val fallbackPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
        private val bitmapPaint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
        private val tintOverlayPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
        private val agslPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
        private val drawRect = RectF()

        override fun onDraw(canvas: Canvas) {
            val w = width.toFloat()
            val h = height.toFloat()
            if (w <= 0f || h <= 0f) return
            drawRect.set(0f, 0f, w, h)

            when (glassTier) {
                GlassTier.OEM_NATIVE -> {
                    // Native OEM compositor renders live background blur on this view;
                    // add only a subtle neutral glass veil for guaranteed contrast.
                    tintOverlayPaint.color = if (isDarkTheme) 0x38141414 else 0x42FAFAFA
                    canvas.drawRoundRect(drawRect, cornerRadiusPx, cornerRadiusPx, tintOverlayPaint)
                }

                GlassTier.AGSL_LIQUID -> {
                    val bmp = backdropBitmap
                    val shader = backdropShader
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
                        !agslFailed && bmp != null && !bmp.isRecycled && shader != null
                    ) {
                        val drewAgsl = drawAgslBackdrop(canvas, w, h, bmp, shader, agslPaint)
                        if (drewAgsl) return
                    }
                    drawNeutralFallback(canvas, drawRect)
                }

                GlassTier.RENDER_EFFECT_BLUR -> {
                    val bmp = backdropBitmap
                    if (bmp != null && !bmp.isRecycled) {
                        canvas.drawBitmap(bmp, null, drawRect, bitmapPaint)
                        tintOverlayPaint.color = if (isDarkTheme) 0xAD141414.toInt() else 0xC4FAFAFA.toInt()
                        canvas.drawRect(drawRect, tintOverlayPaint)
                    } else {
                        drawNeutralFallback(canvas, drawRect)
                    }
                }

                GlassTier.NEUTRAL_TRANSLUCENT -> {
                    drawNeutralFallback(canvas, drawRect)
                }
            }
        }

        private fun drawNeutralFallback(canvas: Canvas, rect: RectF) {
            fallbackPaint.color = if (isDarkTheme) 0xDE141414.toInt() else 0xEEFFFFFF.toInt()
            canvas.drawRoundRect(rect, cornerRadiusPx, cornerRadiusPx, fallbackPaint)
        }
    }

    @RequiresApi(Build.VERSION_CODES.TIRAMISU)
    private fun drawAgslBackdrop(
        canvas: Canvas,
        w: Float,
        h: Float,
        bmp: Bitmap,
        bmpShader: BitmapShader,
        paint: Paint,
    ): Boolean {
        return runCatching {
            val runtimeShader = (agslShaderObj as? RuntimeShader)
                ?: RuntimeShader(LIQUID_GLASS_AGSL).also { agslShaderObj = it }

            shaderMatrix.reset()
            shaderMatrix.setScale(w / bmp.width.toFloat(), h / bmp.height.toFloat())
            bmpShader.setLocalMatrix(shaderMatrix)

            runtimeShader.setInputShader("backdrop", bmpShader)
            runtimeShader.setFloatUniform("resolution", w, h)
            val normX = (dropletX / max(1f, w)).coerceIn(0.05f, 0.95f)
            runtimeShader.setFloatUniform("dropletCenter", normX, 0.5f)
            val slotFraction = (1f / TABS.size.toFloat()) * 0.46f * dropletScaleX * velStretchX * (1f + dropletLift * 0.08f)
            runtimeShader.setFloatUniform("dropletRadius", slotFraction)
            runtimeShader.setFloatUniform("isDark", if (isDarkTheme) 1f else 0f)

            paint.shader = runtimeShader
            canvas.drawRoundRect(dockRect, cornerRadiusPx, cornerRadiusPx, paint)
            true
        }.getOrElse {
            agslFailed = true
            glassTier = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                GlassTier.RENDER_EFFECT_BLUR
            } else {
                GlassTier.NEUTRAL_TRANSLUCENT
            }
            configureTierEffects()
            false
        }
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val specMode = MeasureSpec.getMode(widthMeasureSpec)
        val specSize = MeasureSpec.getSize(widthMeasureSpec)
        val availableWidth = if (specMode != MeasureSpec.UNSPECIFIED && specSize > 0) {
            specSize
        } else {
            resources.displayMetrics.widthPixels
        }
        val targetWidth = min(max(0, availableWidth - sideMarginPx * 2), maxWidthPx)
        val exactW = MeasureSpec.makeMeasureSpec(targetWidth, MeasureSpec.EXACTLY)
        val exactH = MeasureSpec.makeMeasureSpec(dockHeightPx, MeasureSpec.EXACTLY)
        super.onMeasure(exactW, exactH)
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        if (w <= 0 || h <= 0) return
        dockRect.set(0f, 0f, w.toFloat(), h.toFloat())
        capsuleClipPath.reset()
        capsuleClipPath.addRoundRect(dockRect, cornerRadiusPx, cornerRadiusPx, Path.Direction.CW)
        val inset = dp(0.5f)
        rimRect.set(inset, inset, w - inset, h - inset)
        updateRimShaders(w, h)

        val targetX = slotCenterX(activeIndex, w.toFloat())
        if (!dropletInitialized) {
            dropletInitialized = true
            dropletX = targetX
            dropletXHolder.value = targetX
        } else {
            dropletXSpring.animateToFinalPosition(targetX)
        }

        allocateBackdropBuffer(w, h)
        if (isAttachedToWindow) {
            captureBackdropIfNeeded(force = true)
        }
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        applyBottomMargin()
        viewTreeObserver.addOnPreDrawListener(preDrawListener)
        post {
            if (isAttachedToWindow && backdropView.isAttachedToWindow) {
                reconfigureGlassTier()
                if ((glassTier == GlassTier.AGSL_LIQUID || glassTier == GlassTier.RENDER_EFFECT_BLUR) &&
                    width > 0 && height > 0
                ) {
                    allocateBackdropBuffer(width, height)
                    captureBackdropIfNeeded(force = true)
                }
            }
        }
    }

    override fun onDetachedFromWindow() {
        runCatching { viewTreeObserver.removeOnPreDrawListener(preDrawListener) }
        super.onDetachedFromWindow()
    }

    private fun reconfigureGlassTier() {
        val blurPx = dp(24f).toInt().coerceIn(12, 64)
        oemBlurApplied = OemGlassAdapter.applyNativeOemBlur(
            view = backdropView,
            cornerRadiusPx = cornerRadiusPx,
            blurRadiusPx = blurPx,
            isDark = isDarkTheme,
        )
        glassTier = OemGlassAdapter.resolveGlassTier(oemBlurApplied)
        if (glassTier == GlassTier.AGSL_LIQUID && agslFailed) {
            glassTier = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                GlassTier.RENDER_EFFECT_BLUR
            } else {
                GlassTier.NEUTRAL_TRANSLUCENT
            }
        }
        if ((glassTier == GlassTier.AGSL_LIQUID || glassTier == GlassTier.RENDER_EFFECT_BLUR) &&
            width > 0 && height > 0
        ) {
            allocateBackdropBuffer(width, height)
        }
        configureTierEffects()
        selfInvalidating = true
        backdropView.invalidate()
        invalidate()
    }

    private fun configureTierEffects() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            if (glassTier == GlassTier.RENDER_EFFECT_BLUR) {
                runCatching {
                    backdropView.setRenderEffect(
                        RenderEffect.createBlurEffect(22f, 22f, Shader.TileMode.CLAMP),
                    )
                }
            } else {
                runCatching { backdropView.setRenderEffect(null) }
            }
        }
    }

    private fun allocateBackdropBuffer(w: Int, h: Int) {
        if (glassTier == GlassTier.OEM_NATIVE || glassTier == GlassTier.NEUTRAL_TRANSLUCENT) return
        val bw = (w * CAPTURE_SCALE).toInt().coerceAtLeast(16)
        val bh = (h * CAPTURE_SCALE).toInt().coerceAtLeast(8)
        val current = backdropBitmap
        if (current != null && !current.isRecycled && current.width == bw && current.height == bh) {
            return
        }
        current?.recycle()
        val bmp = Bitmap.createBitmap(bw, bh, Bitmap.Config.ARGB_8888)
        backdropBitmap = bmp
        backdropCanvas = Canvas(bmp)
        backdropShader = BitmapShader(bmp, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP)
    }

    private fun captureBackdropIfNeeded(force: Boolean) {
        if (isCapturingBackdrop || !isAttachedToWindow || width <= 0 || height <= 0) return
        if (glassTier != GlassTier.AGSL_LIQUID && glassTier != GlassTier.RENDER_EFFECT_BLUR) return
        val now = SystemClock.elapsedRealtime()
        if (!force && now - lastCaptureTimeMs < CAPTURE_MIN_INTERVAL_MS) return

        val source = backdropSourceRef.get() ?: return
        if (!source.isAttachedToWindow || source.width <= 0 || source.height <= 0) return

        allocateBackdropBuffer(width, height)
        val canvas = backdropCanvas ?: return
        val bmp = backdropBitmap ?: return
        if (bmp.isRecycled) return

        isCapturingBackdrop = true
        try {
            getLocationInWindow(dockScreenLoc)
            source.getLocationInWindow(sourceScreenLoc)
            val dx = (dockScreenLoc[0] - sourceScreenLoc[0]).toFloat()
            val dy = (dockScreenLoc[1] - sourceScreenLoc[1]).toFloat()

            canvas.save()
            canvas.drawColor(if (isDarkTheme) Color.BLACK else 0xFFF2F2F7.toInt())
            canvas.scale(CAPTURE_SCALE, CAPTURE_SCALE)
            canvas.translate(-dx, -dy)
            runCatching { source.draw(canvas) }
            canvas.restore()
            lastCaptureTimeMs = SystemClock.elapsedRealtime()
            selfInvalidating = true
            backdropView.invalidate()
        } finally {
            isCapturingBackdrop = false
        }
    }

    private fun updateRimShaders(w: Int, h: Int) {
        val heightF = max(1f, h.toFloat())
        rimBorderPaint.shader = if (isDarkTheme) {
            LinearGradient(
                0f, 0f, 0f, heightF,
                intArrayOf(0x40FFFFFF, 0x16FFFFFF, 0x0AFFFFFF),
                floatArrayOf(0f, 0.45f, 1f),
                Shader.TileMode.CLAMP,
            )
        } else {
            LinearGradient(
                0f, 0f, 0f, heightF,
                intArrayOf(0xE6FFFFFF.toInt(), 0x22000000, 0x16000000),
                floatArrayOf(0f, 0.5f, 1f),
                Shader.TileMode.CLAMP,
            )
        }
        val pillTop = dp(5f)
        val pillBottom = max(pillTop + 1f, heightF - dp(5f))
        dropletFillPaint.shader = if (isDarkTheme) {
            LinearGradient(
                0f, pillTop, 0f, pillBottom,
                0x36FFFFFF,
                0x16FFFFFF,
                Shader.TileMode.CLAMP,
            )
        } else {
            LinearGradient(
                0f, pillTop, 0f, pillBottom,
                0x1C000000,
                0x0F000000,
                Shader.TileMode.CLAMP,
            )
        }
    }

    override fun dispatchDraw(canvas: Canvas) {
        // 1. Draw child backdropView (OEM blur / AGSL shader / RenderEffect / neutral fill)
        super.dispatchDraw(canvas)

        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return

        // 2. Interactive fluid optical liquid droplet pill (clipped strictly inside capsule)
        canvas.save()
        canvas.clipPath(capsuleClipPath)
        drawDroplet(canvas, w, h)
        canvas.restore()

        // 3. Crisp neutral Fresnel outer capsule border
        canvas.drawRoundRect(rimRect, cornerRadiusPx, cornerRadiusPx, rimBorderPaint)

        // 4. Crisp 21dp vector icons + 10.5sp labels
        drawTabs(canvas, w, h)
    }

    private fun drawDroplet(canvas: Canvas, w: Float, h: Float) {
        val padH = dp(4f)
        val slotW = (w - padH * 2f) / TABS.size
        val liftScale = 1f + dropletLift * 0.08f
        val pillW = (slotW - dp(2f)) * dropletScaleX * velStretchX * liftScale
        val pillH = (h - dp(10f)) * dropletScaleY * velStretchY * (1f + dropletLift * 0.05f)
        val cx = dropletX.coerceIn(padH + slotW * 0.5f, w - padH - slotW * 0.5f)
        val cy = h * 0.5f
        val left = cx - pillW * 0.5f
        val top = cy - pillH * 0.5f
        val right = cx + pillW * 0.5f
        val bottom = cy + pillH * 0.5f
        val pillRadius = pillH * 0.5f
        dropletRect.set(left, top, right, bottom)

        val boost = (dropletLift * 28f).toInt().coerceIn(0, 36)
        dropletFillPaint.alpha = (210 + (dropletLift * 45f).toInt()).coerceIn(190, 255)
        dropletRimPaint.color = if (isDarkTheme) {
            Color.argb((0x44 + boost).coerceAtMost(0x80), 255, 255, 255)
        } else {
            Color.argb((0x20 + boost / 2).coerceAtMost(0x38), 0, 0, 0)
        }

        canvas.drawRoundRect(dropletRect, pillRadius, pillRadius, dropletFillPaint)
        canvas.drawRoundRect(dropletRect, pillRadius, pillRadius, dropletRimPaint)
    }

    private fun drawTabs(canvas: Canvas, w: Float, h: Float) {
        val padH = dp(4f)
        val slotW = (w - padH * 2f) / TABS.size
        val iconSize = dp(21f)
        val gap = dp(3f)
        val fm = labelPaint.fontMetrics
        val labelH = fm.descent - fm.ascent
        val blockH = iconSize + gap + labelH
        val iconTopBase = (h - blockH) * 0.5f

        val activeColor = if (isDarkTheme) Color.WHITE else 0xFF0A0A0A.toInt()
        val inactiveColor = if (isDarkTheme) 0x8CFFFFFF.toInt() else 0x80000000.toInt()

        for (i in TABS.indices) {
            val tab = TABS[i]
            val cx = padH + slotW * (i + 0.5f)
            val isSelected = i == visualIndex

            val color = if (isSelected) activeColor else inactiveColor
            val liftOffsetY = if (isSelected) -dp(1.8f) * iconLift - dp(1.2f) * dropletLift else 0f
            val iconScale = if (isSelected) 1f + 0.06f * iconLift + 0.05f * dropletLift else 1f
            val iconCy = iconTopBase + iconSize * 0.5f + liftOffsetY

            iconStrokePaint.color = color
            iconFillPaint.color = color

            canvas.save()
            canvas.translate(cx, iconCy)
            canvas.scale(iconScale, iconScale)
            drawTabIcon(canvas, tab.key, iconSize, isSelected)
            canvas.restore()

            labelPaint.color = color
            labelPaint.typeface = if (isSelected) activeTypeface else normalTypeface
            val labelBaseline = iconTopBase + iconSize + gap - fm.ascent + (if (isSelected) liftOffsetY * 0.35f else 0f)
            canvas.drawText(tab.label, cx, labelBaseline, labelPaint)
        }
    }

    private fun drawTabIcon(canvas: Canvas, key: String, size: Float, active: Boolean) {
        val r = size * 0.5f
        when (key) {
            "home" -> {
                // Compass / Discover icon
                canvas.drawCircle(0f, 0f, r * 0.84f, iconStrokePaint)
                iconPath.reset()
                iconPath.moveTo(r * 0.34f, -r * 0.34f)
                iconPath.lineTo(r * 0.11f, r * 0.11f)
                iconPath.lineTo(-r * 0.34f, r * 0.34f)
                iconPath.lineTo(-r * 0.11f, -r * 0.11f)
                iconPath.close()
                if (active) {
                    canvas.drawPath(iconPath, iconFillPaint)
                } else {
                    canvas.drawPath(iconPath, iconStrokePaint)
                }
            }

            "all" -> {
                // 4-square rounded grid icon
                val cell = r * 0.62f
                val gap = r * 0.20f
                val cr = r * 0.18f
                val paint = if (active) iconFillPaint else iconStrokePaint
                auxRect.set(-gap * 0.5f - cell, -gap * 0.5f - cell, -gap * 0.5f, -gap * 0.5f)
                canvas.drawRoundRect(auxRect, cr, cr, paint)
                auxRect.set(gap * 0.5f, -gap * 0.5f - cell, gap * 0.5f + cell, -gap * 0.5f)
                canvas.drawRoundRect(auxRect, cr, cr, paint)
                auxRect.set(-gap * 0.5f - cell, gap * 0.5f, -gap * 0.5f, gap * 0.5f + cell)
                canvas.drawRoundRect(auxRect, cr, cr, paint)
                auxRect.set(gap * 0.5f, gap * 0.5f, gap * 0.5f + cell, gap * 0.5f + cell)
                canvas.drawRoundRect(auxRect, cr, cr, paint)
            }

            "ai_short_drama" -> {
                // Film frame + spark play icon
                val cr = r * 0.24f
                auxRect.set(-r * 0.82f, -r * 0.68f, r * 0.82f, r * 0.68f)
                canvas.drawRoundRect(auxRect, cr, cr, iconStrokePaint)
                // Play triangle inside
                iconPath.reset()
                iconPath.moveTo(-r * 0.22f, -r * 0.30f)
                iconPath.lineTo(r * 0.32f, 0f)
                iconPath.lineTo(-r * 0.22f, r * 0.30f)
                iconPath.close()
                canvas.drawPath(iconPath, iconFillPaint)
                // Tiny AI 4-point spark at top-right corner
                val sx = r * 0.72f
                val sy = -r * 0.72f
                val sr = r * 0.28f
                iconPath.reset()
                iconPath.moveTo(sx, sy - sr)
                iconPath.lineTo(sx + sr * 0.32f, sy - sr * 0.32f)
                iconPath.lineTo(sx + sr, sy)
                iconPath.lineTo(sx + sr * 0.32f, sy + sr * 0.32f)
                iconPath.lineTo(sx, sy + sr)
                iconPath.lineTo(sx - sr * 0.32f, sy + sr * 0.32f)
                iconPath.lineTo(sx - sr, sy)
                iconPath.lineTo(sx - sr * 0.32f, sy - sr * 0.32f)
                iconPath.close()
                canvas.drawPath(iconPath, iconFillPaint)
            }

            "library" -> {
                // Bookmark / Collection icon
                iconPath.reset()
                iconPath.moveTo(-r * 0.58f, -r * 0.78f)
                iconPath.lineTo(r * 0.58f, -r * 0.78f)
                iconPath.lineTo(r * 0.58f, r * 0.80f)
                iconPath.lineTo(0f, r * 0.38f)
                iconPath.lineTo(-r * 0.58f, r * 0.80f)
                iconPath.close()
                if (active) {
                    canvas.drawPath(iconPath, iconFillPaint)
                } else {
                    canvas.drawPath(iconPath, iconStrokePaint)
                }
            }

            "profile" -> {
                // Person circle icon
                canvas.drawCircle(0f, 0f, r * 0.84f, iconStrokePaint)
                canvas.drawCircle(0f, -r * 0.20f, r * 0.27f, if (active) iconFillPaint else iconStrokePaint)
                auxRect.set(-r * 0.48f, r * 0.16f, r * 0.48f, r * 0.96f)
                canvas.drawArc(auxRect, 200f, 140f, false, iconStrokePaint)
            }
        }
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!dockVisible || visibility != View.VISIBLE || !isEnabled) return false

        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                isPointerDown = true
                isDragging = false
                downX = event.x
                downY = event.y
                velocityTracker?.recycle()
                velocityTracker = VelocityTracker.obtain().apply { addMovement(event) }
                parent?.requestDisallowInterceptTouchEvent(true)
                return true
            }

            MotionEvent.ACTION_MOVE -> {
                if (!isPointerDown) return false
                velocityTracker?.addMovement(event)
                val dx = abs(event.x - downX)
                if (!isDragging && dx > touchSlop) {
                    isDragging = true
                    dropletXSpring.spring.stiffness = 900f
                    dropletXSpring.spring.dampingRatio = 0.85f
                    dropletLiftSpring.animateToFinalPosition(1f)
                    animateDropletScale(1.06f, 1.04f)
                }
                if (isDragging) {
                    val padH = dp(4f)
                    val slotW = (width - padH * 2f) / TABS.size
                    val clampedX = event.x.coerceIn(padH + slotW * 0.5f, width - padH - slotW * 0.5f)
                    dropletXSpring.animateToFinalPosition(clampedX)

                    val hovered = indexForX(event.x)
                    if (hovered != visualIndex) {
                        visualIndex = hovered
                        performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
                        triggerIconBounce()
                        invalidate()
                    }
                }
                return true
            }

            MotionEvent.ACTION_UP -> {
                if (!isPointerDown) return false
                isPointerDown = false
                parent?.requestDisallowInterceptTouchEvent(false)
                velocityTracker?.addMovement(event)
                velocityTracker?.computeCurrentVelocity(1000)
                val vx = velocityTracker?.xVelocity ?: 0f
                velocityTracker?.recycle()
                velocityTracker = null

                val wasDragging = isDragging
                isDragging = false

                // Cancel non-drag tap if pointer drifted outside dock hit bounds
                if (!wasDragging && (event.x < -touchSlop || event.x > width + touchSlop ||
                        event.y < -touchSlop || event.y > height + touchSlop)
                ) {
                    return true
                }

                val targetIdx = if (wasDragging) {
                    val projectedX = (event.x + vx * 0.04f).coerceIn(0f, width.toFloat())
                    indexForX(projectedX)
                } else {
                    indexForX(event.x)
                }

                dropletXSpring.spring.stiffness = 380f
                dropletXSpring.spring.dampingRatio = 0.72f
                dropletLiftSpring.animateToFinalPosition(0f)

                val changed = targetIdx != activeIndex
                activeIndex = targetIdx
                visualIndex = targetIdx

                val targetX = slotCenterX(targetIdx, width.toFloat())
                if (wasDragging) {
                    removeCallbacks(settleScaleRunnable)
                    dropletXSpring.setStartVelocity(vx * 0.35f)
                    animateDropletScale(1.0f, 1.0f)
                } else if (changed) {
                    removeCallbacks(settleScaleRunnable)
                    animateDropletScale(1.16f, 0.93f)
                    postDelayed(settleScaleRunnable, 90L)
                }
                dropletXSpring.animateToFinalPosition(targetX)
                triggerIconBounce()
                performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
                invalidate()

                onTabSelected?.invoke(TABS[targetIdx].key)
                return true
            }

            MotionEvent.ACTION_CANCEL -> {
                isPointerDown = false
                isDragging = false
                parent?.requestDisallowInterceptTouchEvent(false)
                velocityTracker?.recycle()
                velocityTracker = null

                dropletXSpring.spring.stiffness = 380f
                dropletXSpring.spring.dampingRatio = 0.72f
                dropletLiftSpring.animateToFinalPosition(0f)
                animateDropletScale(1f, 1f)
                visualIndex = activeIndex
                dropletXSpring.animateToFinalPosition(slotCenterX(activeIndex, width.toFloat()))
                invalidate()
                return true
            }
        }
        return super.onTouchEvent(event)
    }

    private fun indexForX(x: Float): Int {
        if (width <= 0) return activeIndex
        val rel = (x / width.toFloat()).coerceIn(0f, 0.9999f)
        return (rel * TABS.size).toInt().coerceIn(0, TABS.size - 1)
    }

    private fun slotCenterX(idx: Int, w: Float): Float {
        val padH = dp(4f)
        val slotW = (w - padH * 2f) / TABS.size
        return padH + slotW * (idx + 0.5f)
    }

    private fun animateDropletScale(sx: Float, sy: Float) {
        dropletScaleXHolder.value = dropletScaleX
        dropletScaleYHolder.value = dropletScaleY
        dropletScaleXSpring.animateToFinalPosition(sx)
        dropletScaleYSpring.animateToFinalPosition(sy)
    }

    private fun triggerIconBounce() {
        iconLiftHolder.value = 0f
        iconLiftSpring.setStartVelocity(8.5f)
        iconLiftSpring.animateToFinalPosition(1f)
    }

    fun setActiveTab(tabKey: String, animate: Boolean = true) {
        val idx = TABS.indexOfFirst { it.key == tabKey }
        if (idx < 0) return
        val changed = idx != activeIndex
        activeIndex = idx
        if (!isDragging) {
            visualIndex = idx
        }
        if (width <= 0) {
            invalidate()
            return
        }
        if (!changed && animate) {
            invalidate()
            return
        }
        val targetX = slotCenterX(idx, width.toFloat())
        if (animate && !isDragging) {
            dropletXSpring.spring.stiffness = 380f
            dropletXSpring.spring.dampingRatio = 0.72f
            dropletXSpring.animateToFinalPosition(targetX)
            triggerIconBounce()
        } else if (!animate && !isDragging) {
            dropletXSpring.cancel()
            dropletX = targetX
            dropletXHolder.value = targetX
            velStretchX = 1f
            velStretchY = 1f
            iconLift = 1f
            iconLiftHolder.value = 1f
        }
        if (glassTier == GlassTier.AGSL_LIQUID) {
            selfInvalidating = true
            backdropView.invalidate()
        }
        invalidate()
    }

    fun setDarkTheme(dark: Boolean) {
        if (isDarkTheme == dark && isAttachedToWindow) return
        isDarkTheme = dark
        updateRimShaders(width, height)
        if (isAttachedToWindow) {
            reconfigureGlassTier()
            captureBackdropIfNeeded(force = true)
        } else {
            backdropView.invalidate()
            invalidate()
        }
    }

    fun setDockVisible(visible: Boolean, animated: Boolean = true) {
        if (dockVisible == visible && ((visible && visibility == View.VISIBLE) || (!visible && visibility == View.GONE))) {
            return
        }
        dockVisible = visible
        isEnabled = visible
        isClickable = visible

        val hiddenOffsetY = (dockHeightPx + baseBottomMarginPx + bottomInsetPx + dp(24f))
        if (!animated) {
            visibilityTransYSpring.cancel()
            animate().cancel()
            if (visible) {
                backdropView.visibility = View.VISIBLE
                visibility = View.VISIBLE
                alpha = 1f
                translationY = 0f
                visibilityTransYHolder.value = 0f
                captureBackdropIfNeeded(force = true)
            } else {
                alpha = 0f
                translationY = hiddenOffsetY
                visibilityTransYHolder.value = hiddenOffsetY
                backdropView.visibility = View.GONE
                visibility = View.GONE
            }
            return
        }

        if (visible) {
            backdropView.visibility = View.VISIBLE
            if (visibility != View.VISIBLE) {
                visibility = View.VISIBLE
                translationY = hiddenOffsetY
                visibilityTransYHolder.value = hiddenOffsetY
                alpha = 0f
            }
            captureBackdropIfNeeded(force = true)
            animate().alpha(1f).setDuration(180L).start()
            visibilityTransYSpring.animateToFinalPosition(0f)
        } else {
            animate().alpha(0f).setDuration(150L).start()
            visibilityTransYHolder.value = translationY
            visibilityTransYSpring.animateToFinalPosition(hiddenOffsetY)
        }
    }

    fun updateBottomInset(bottomInsetPx: Int) {
        val safeBottom = bottomInsetPx.coerceAtLeast(0)
        if (this.bottomInsetPx == safeBottom) return
        this.bottomInsetPx = safeBottom
        applyBottomMargin()
    }

    private fun applyBottomMargin() {
        val lp = layoutParams as? LayoutParams ?: return
        val desiredBottom = baseBottomMarginPx + bottomInsetPx
        if (lp.bottomMargin != desiredBottom) {
            lp.bottomMargin = desiredBottom
            layoutParams = lp
        }
    }

    fun release() {
        removeCallbacks(settleScaleRunnable)
        runCatching { viewTreeObserver.removeOnPreDrawListener(preDrawListener) }
        dropletXSpring.cancel()
        dropletScaleXSpring.cancel()
        dropletScaleYSpring.cancel()
        dropletLiftSpring.cancel()
        iconLiftSpring.cancel()
        visibilityTransYSpring.cancel()
        animate().cancel()
        velocityTracker?.recycle()
        velocityTracker = null
        OemGlassAdapter.clearNativeOemBlur(backdropView)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            runCatching { backdropView.setRenderEffect(null) }
        }
        backdropShader = null
        backdropCanvas = null
        backdropBitmap?.recycle()
        backdropBitmap = null
        agslShaderObj = null
        onTabSelected = null
    }

    private fun dp(v: Float): Float = TypedValue.applyDimension(
        TypedValue.COMPLEX_UNIT_DIP,
        v,
        resources.displayMetrics,
    )

    private fun sp(v: Float): Float = v * scaledDensity
}
