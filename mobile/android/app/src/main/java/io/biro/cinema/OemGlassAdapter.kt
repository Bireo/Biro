package io.biro.cinema

import android.annotation.SuppressLint
import android.os.Build
import android.provider.Settings
import android.view.View

enum class OemFamily {
    XIAOMI,
    OPLUS,
    VIVO,
    HONOR,
    HUAWEI,
    SAMSUNG,
    MEIZU,
    AOSP,
}

enum class GlassTier {
    OEM_NATIVE,
    AGSL_LIQUID,
    RENDER_EFFECT_BLUR,
    NEUTRAL_TRANSLUCENT,
}

/**
 * Multi-OEM native in-window View blur adapter.
 * Every reflection / hidden-API access is guarded by runCatching so no OEM,
 * Android version, or Hidden API restriction can ever crash the app.
 * Uses strictly neutral R=G=B tint values (zero blue cast).
 *
 * Note: Cross-window BackgroundBlurDrawable is intentionally NOT used here
 * because it blurs behind a translucent Activity window rather than sibling
 * in-window WebView content. Devices without true in-window OEM View blur
 * cleanly fall through to GPU Tier 2 (AGSL_LIQUID) or Tier 3 (RENDER_EFFECT_BLUR).
 */
object OemGlassAdapter {

    // Strictly neutral R=G=B tints (zero blue cast)
    private const val NEUTRAL_DARK_TINT = 0xAA141414.toInt()
    private const val NEUTRAL_DARK_BLEND = 0x18FFFFFF.toInt()
    private const val NEUTRAL_LIGHT_TINT = 0xC8FFFFFF.toInt()
    private const val NEUTRAL_LIGHT_BLEND = 0x12000000.toInt()

    val oemFamily: OemFamily by lazy { detectOemFamily() }

    private fun detectOemFamily(): OemFamily {
        val manufacturer = Build.MANUFACTURER.orEmpty().lowercase()
        val brand = Build.BRAND.orEmpty().lowercase()
        val id = "$manufacturer $brand"

        return when {
            id.contains("xiaomi") || id.contains("redmi") || id.contains("poco") ||
                getSystemProperty("ro.mi.os.version.name").isNotEmpty() ||
                getSystemProperty("ro.miui.ui.version.name").isNotEmpty() -> OemFamily.XIAOMI

            id.contains("oppo") || id.contains("oneplus") || id.contains("realme") ||
                getSystemProperty("ro.build.version.oplusrom").isNotEmpty() -> OemFamily.OPLUS

            id.contains("vivo") || id.contains("iqoo") ||
                getSystemProperty("ro.vivo.os.version").isNotEmpty() -> OemFamily.VIVO

            id.contains("honor") ||
                getSystemProperty("ro.build.version.magic").isNotEmpty() -> OemFamily.HONOR

            id.contains("huawei") ||
                getSystemProperty("hw_sc.build.platform.version").isNotEmpty() ||
                getSystemProperty("ro.build.version.emui").isNotEmpty() -> OemFamily.HUAWEI

            id.contains("samsung") ||
                getSystemProperty("ro.build.version.oneui").isNotEmpty() -> OemFamily.SAMSUNG

            id.contains("meizu") ||
                getSystemProperty("ro.flyme.version.id").isNotEmpty() -> OemFamily.MEIZU

            else -> OemFamily.AOSP
        }
    }

    @SuppressLint("PrivateApi")
    private fun getSystemProperty(key: String): String = runCatching {
        val cls = Class.forName("android.os.SystemProperties")
        val get = cls.getMethod("get", String::class.java, String::class.java)
        (get.invoke(null, key, "") as? String).orEmpty().trim()
    }.getOrDefault("")

    fun applyNativeOemBlur(
        view: View,
        cornerRadiusPx: Float,
        blurRadiusPx: Int,
        isDark: Boolean,
    ): Boolean {
        val radius = blurRadiusPx.coerceIn(1, 200)
        return when (oemFamily) {
            OemFamily.XIAOMI -> applyXiaomiBlur(view, radius, isDark)
            OemFamily.OPLUS -> applyOplusBlur(view, radius)
            OemFamily.VIVO -> applyVivoBlur(view, cornerRadiusPx, radius)
            OemFamily.HONOR, OemFamily.HUAWEI -> applyHonorHuaweiBlur(view, radius, isDark)
            OemFamily.SAMSUNG -> applySamsungBlur(view, cornerRadiusPx, radius, isDark)
            OemFamily.MEIZU, OemFamily.AOSP -> false
        }
    }

    @SuppressLint("PrivateApi")
    fun clearNativeOemBlur(view: View) {
        val viewCls = View::class.java
        when (oemFamily) {
            OemFamily.XIAOMI -> runCatching {
                runCatching { viewCls.getMethod("clearMiBackgroundBlendColor").invoke(view) }
                runCatching { viewCls.getMethod("clearMiBackgroundBlurMode").invoke(view) }
                    .onFailure {
                        runCatching {
                            viewCls.getMethod("setMiBackgroundBlurMode", Int::class.javaPrimitiveType)
                                .invoke(view, 0)
                        }
                    }
            }

            OemFamily.OPLUS -> runCatching {
                runCatching {
                    viewCls.getMethod("setOplusBackgroundBlurMode", Int::class.javaPrimitiveType)
                        .invoke(view, 0)
                }.onFailure {
                    runCatching {
                        viewCls.getMethod("setBackgroundBlurMode", Int::class.javaPrimitiveType)
                            .invoke(view, 0)
                    }
                }
            }

            OemFamily.VIVO -> runCatching {
                viewCls.getMethod("setBlurMode", Int::class.javaPrimitiveType).invoke(view, 0)
            }

            OemFamily.HONOR, OemFamily.HUAWEI -> runCatching {
                runCatching {
                    viewCls.getMethod("setBlurEnabled", Boolean::class.javaPrimitiveType)
                        .invoke(view, false)
                }
                runCatching {
                    val engineCls = Class.forName("com.huawei.uikit.hwblurengine.HwBlurEngine")
                    val engine = engineCls.getMethod("getInstance").invoke(null)
                    if (engine != null) {
                        engineCls.getMethod("removeBlurTargetView", View::class.java)
                            .invoke(engine, view)
                    }
                }
            }

            OemFamily.SAMSUNG -> runCatching {
                val semInfoCls = Class.forName("android.view.SemBlurInfo")
                runCatching { viewCls.getMethod("semSetBlurInfo", semInfoCls).invoke(view, null) }
                    .onFailure {
                        runCatching {
                            viewCls.getMethod("hidden_semSetBlurInfo", semInfoCls).invoke(view, null)
                        }
                    }
            }

            OemFamily.MEIZU, OemFamily.AOSP -> runCatching {
                view.background = null
            }
        }
    }

    fun resolveGlassTier(oemNativeApplied: Boolean): GlassTier = when {
        oemNativeApplied -> GlassTier.OEM_NATIVE
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU -> GlassTier.AGSL_LIQUID
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.S -> GlassTier.RENDER_EFFECT_BLUR
        else -> GlassTier.NEUTRAL_TRANSLUCENT
    }

    private fun applyXiaomiBlur(view: View, blurRadiusPx: Int, isDark: Boolean): Boolean {
        val coreApplied = runCatching {
            val viewCls = View::class.java
            val setBgMode = viewCls.getMethod("setMiBackgroundBlurMode", Int::class.javaPrimitiveType)
            val setBgRadius = viewCls.getMethod("setMiBackgroundBlurRadius", Int::class.javaPrimitiveType)
            setBgMode.invoke(view, 1)
            setBgRadius.invoke(view, blurRadiusPx)
            true
        }.getOrDefault(false)

        if (!coreApplied) return false

        // Keep child content crisp (no foreground blur)
        runCatching {
            View::class.java
                .getMethod("setMiViewBlurMode", Int::class.javaPrimitiveType)
                .invoke(view, 0)
        }

        // Apply strict neutral R=G=B blend layers on HyperOS / MIUI
        runCatching {
            val viewCls = View::class.java
            runCatching { viewCls.getMethod("clearMiBackgroundBlendColor").invoke(view) }
            val addBlend = viewCls.getMethod(
                "addMiBackgroundBlendColor",
                Int::class.javaPrimitiveType,
                Int::class.javaPrimitiveType,
            )
            if (isDark) {
                addBlend.invoke(view, NEUTRAL_DARK_TINT, 19)
                addBlend.invoke(view, NEUTRAL_DARK_BLEND, 18)
            } else {
                addBlend.invoke(view, NEUTRAL_LIGHT_TINT, 19)
                addBlend.invoke(view, NEUTRAL_LIGHT_BLEND, 18)
            }
        }
        return true
    }

    private fun applyOplusBlur(view: View, blurRadiusPx: Int): Boolean {
        val materialBlurSetting = runCatching {
            Settings.System.getInt(view.context.contentResolver, "system_material_blur_enable", -1)
        }.getOrDefault(-1)
        if (materialBlurSetting == 0) return false

        return runCatching {
            val viewCls = View::class.java
            val setMode = runCatching {
                viewCls.getMethod("setOplusBackgroundBlurMode", Int::class.javaPrimitiveType)
            }.getOrNull() ?: runCatching {
                viewCls.getMethod("setBackgroundBlurMode", Int::class.javaPrimitiveType)
            }.getOrNull() ?: return@runCatching false

            val setRadius = runCatching {
                viewCls.getMethod("setOplusBackgroundBlurRadius", Int::class.javaPrimitiveType)
            }.getOrNull() ?: runCatching {
                viewCls.getMethod("setBackgroundBlurRadius", Int::class.javaPrimitiveType)
            }.getOrNull() ?: return@runCatching false

            setMode.invoke(view, 1)
            setRadius.invoke(view, blurRadiusPx)
            true
        }.getOrDefault(false)
    }

    private fun applyVivoBlur(
        view: View,
        cornerRadiusPx: Float,
        blurRadiusPx: Int,
    ): Boolean = runCatching {
        val viewCls = View::class.java
        val setMode = viewCls.getMethod("setBlurMode", Int::class.javaPrimitiveType)
        setMode.invoke(view, 1)
        val radiusApplied = runCatching {
            viewCls.getMethod("setBlurRadius", Int::class.javaPrimitiveType).invoke(view, blurRadiusPx)
            true
        }.getOrElse {
            runCatching {
                viewCls.getMethod("setBlurRadius", Float::class.javaPrimitiveType)
                    .invoke(view, blurRadiusPx.toFloat())
                true
            }.getOrDefault(false)
        }
        if (!radiusApplied) return@runCatching false
        runCatching {
            viewCls.getMethod("setBlurCornerRadius", Float::class.javaPrimitiveType)
                .invoke(view, cornerRadiusPx)
        }
        true
    }.getOrDefault(false)

    @SuppressLint("PrivateApi")
    private fun applyHonorHuaweiBlur(
        view: View,
        blurRadiusPx: Int,
        isDark: Boolean,
    ): Boolean {
        val hwViewHook = runCatching {
            val viewCls = View::class.java
            val setEnabled = viewCls.getMethod("setBlurEnabled", Boolean::class.javaPrimitiveType)
            setEnabled.invoke(view, true)
            runCatching {
                viewCls.getMethod("setBlurRadius", Int::class.javaPrimitiveType).invoke(view, blurRadiusPx)
            }
            true
        }.getOrDefault(false)
        if (hwViewHook) return true

        return runCatching {
            val engineCls = Class.forName("com.huawei.uikit.hwblurengine.HwBlurEngine")
            val engine = engineCls.getMethod("getInstance").invoke(null) ?: return@runCatching false
            val addTarget = engineCls.getMethod(
                "addBlurTargetView",
                View::class.java,
                Int::class.javaPrimitiveType,
            )
            addTarget.invoke(engine, view, if (isDark) 4 else 1)
            true
        }.getOrDefault(false)
    }

    @SuppressLint("PrivateApi")
    private fun applySamsungBlur(
        view: View,
        cornerRadiusPx: Float,
        blurRadiusPx: Int,
        isDark: Boolean,
    ): Boolean = runCatching {
        val builderCls = Class.forName("android.view.SemBlurInfo\$Builder")
        val blurInfoCls = Class.forName("android.view.SemBlurInfo")
        // BLUR_MODE_CANVAS (1) blurs in-window sibling views beneath this View
        val canvasMode = runCatching {
            blurInfoCls.getField("BLUR_MODE_CANVAS").getInt(null)
        }.getOrDefault(1)
        val builder = builderCls.getConstructor(Int::class.javaPrimitiveType).newInstance(canvasMode)
        builderCls.getMethod("setRadius", Int::class.javaPrimitiveType).invoke(builder, blurRadiusPx)
        builderCls.getMethod("setBackgroundCornerRadius", Float::class.javaPrimitiveType)
            .invoke(builder, cornerRadiusPx)
        val tint = if (isDark) NEUTRAL_DARK_TINT else NEUTRAL_LIGHT_TINT
        runCatching {
            builderCls.getMethod("setBackgroundColor", Int::class.javaPrimitiveType).invoke(builder, tint)
        }
        val blurInfo = builderCls.getMethod("build").invoke(builder) ?: return@runCatching false

        val viewCls = View::class.java
        val setter = runCatching { viewCls.getMethod("semSetBlurInfo", blurInfoCls) }.getOrNull()
            ?: runCatching { viewCls.getMethod("hidden_semSetBlurInfo", blurInfoCls) }.getOrNull()
            ?: return@runCatching false
        setter.invoke(view, blurInfo)
        true
    }.getOrDefault(false)
}
