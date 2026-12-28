package io.biro.cinema

import android.app.Activity
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.hardware.display.DisplayManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.view.Display
import androidx.annotation.RequiresApi
import androidx.core.content.ContextCompat
import org.json.JSONObject

/** Read-only, event-driven platform facts. No polling and no assumption of a 60Hz panel. */
internal class BiroPlatformMonitor(private val activity: Activity, private val emit: (String) -> Unit) {
    private val displayManager = activity.getSystemService(DisplayManager::class.java)
    private val power = activity.getSystemService(PowerManager::class.java)
    private var cleanupThermal: (() -> Unit)? = null
    private var listening = false
    private var displayRegistered = false
    private var powerRegistered = false
    private var last: String? = null
    private var lifecycle = "inactive"

    // Optional platform queries must never prevent the media UI from starting.
    private inline fun <T> optional(block: () -> T): T? = try { block() } catch (_: RuntimeException) { null }
    private val pipSupport: Boolean? get() = optional { activity.packageManager.hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE) }
    val supportsPip: Boolean get() = pipSupport == true
    private val receiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) { publish() }
    }
    private val displays = object : DisplayManager.DisplayListener {
        override fun onDisplayAdded(id: Int) = publish()
        override fun onDisplayRemoved(id: Int) = publish()
        override fun onDisplayChanged(id: Int) = publish()
    }

    fun start() {
        if (listening) return
        listening = true
        displayRegistered = optional {
            displayManager?.let { it.registerDisplayListener(displays, Handler(Looper.getMainLooper())); true } ?: false
        } == true
        powerRegistered = optional {
            ContextCompat.registerReceiver(activity, receiver, IntentFilter(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED), ContextCompat.RECEIVER_NOT_EXPORTED)
            true
        } == true
        if (Build.VERSION.SDK_INT >= 29 && power != null) cleanupThermal = optional { observeThermal(power) }
    }

    @RequiresApi(29)
    private fun observeThermal(pm: PowerManager): () -> Unit {
        val listener = PowerManager.OnThermalStatusChangedListener { publish() }
        pm.addThermalStatusListener(activity.mainExecutor, listener)
        return { pm.removeThermalStatusListener(listener) }
    }

    fun close() {
        if (!listening) return
        listening = false
        optional { cleanupThermal?.invoke() }
        cleanupThermal = null
        if (displayRegistered) optional { displayManager?.unregisterDisplayListener(displays) }
        if (powerRegistered) optional { activity.unregisterReceiver(receiver) }
        displayRegistered = false
        powerRegistered = false
        last = null
    }

    fun phase(name: String) { lifecycle = name; publish() }
    @Suppress("DEPRECATION")
    fun publish(force: Boolean = false) {
        if (!listening || activity.isFinishing || activity.isDestroyed) return
        val display: Display? = optional { if (Build.VERSION.SDK_INT >= 30) activity.display else activity.windowManager.defaultDisplay }
        val mode = optional { display?.mode }
        val thermal = if (Build.VERSION.SDK_INT >= 29) when (optional { power?.currentThermalStatus }) {
            PowerManager.THERMAL_STATUS_NONE -> "nominal"
            PowerManager.THERMAL_STATUS_LIGHT, PowerManager.THERMAL_STATUS_MODERATE -> "fair"
            PowerManager.THERMAL_STATUS_SEVERE -> "serious"
            PowerManager.THERMAL_STATUS_CRITICAL, PowerManager.THERMAL_STATUS_EMERGENCY, PowerManager.THERMAL_STATUS_SHUTDOWN -> "critical"
            else -> "unknown"
        } else "unknown"
        val displayJson = JSONObject()
            .put("widthPx", mode?.physicalWidth ?: JSONObject.NULL)
            .put("heightPx", mode?.physicalHeight ?: JSONObject.NULL)
            .put("refreshHz", optional { display?.refreshRate?.takeIf { it.isFinite() && it > 0 }?.toDouble() } ?: JSONObject.NULL)
            .put("maxRefreshHz", optional { display?.supportedModes?.map { it.refreshRate }?.filter { it.isFinite() && it > 0 }?.maxOrNull()?.toDouble() } ?: JSONObject.NULL)
        val snapshot = JSONObject().put("platform", "android").put("lifecycle", lifecycle)
            .put("pipSupported", pipSupport ?: JSONObject.NULL).put("pipActive", optional { activity.isInPictureInPictureMode } ?: JSONObject.NULL)
            .put("lowPower", optional { power?.isPowerSaveMode } ?: JSONObject.NULL).put("thermal", thermal)
            .put("display", displayJson).toString()
        if (force || last != snapshot) { last = snapshot; emit(snapshot) }
    }
}
