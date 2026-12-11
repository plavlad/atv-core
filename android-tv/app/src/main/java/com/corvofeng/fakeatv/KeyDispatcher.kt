package com.corvofeng.fakeatv

import android.content.Context
import androidx.annotation.StringRes

enum class InjectionMode(val key: String, @StringRes val label: Int) {
    AUTO("auto", R.string.mode_auto), EVENT("event", R.string.mode_event),
    ADB("adb", R.string.mode_adb), A11Y("a11y", R.string.mode_access);
    companion object {
        fun fromKey(key: String) = values().firstOrNull { it.key.equals(key, true) } ?: AUTO
    }
}

object KeyDispatcher {
    @Volatile var currentMode = InjectionMode.AUTO
        private set
    @Volatile var menuBindingButton = "none"
    @Volatile var lastUsedEngine = ""
        private set

    val supportsMenuBinding get() = currentMode == InjectionMode.ADB || currentMode == InjectionMode.EVENT

    fun init(context: Context, connectDriver: Boolean = false) {
        currentMode = InjectionMode.fromKey(DeviceInfo.getInjectionMode(context))
        menuBindingButton = DeviceInfo.getMenuButtonBinding(context)
        if (connectDriver) activate(context, currentMode)
    }

    private fun activate(context: Context, mode: InjectionMode) {
        if (mode == InjectionMode.ADB) LocalAdbDriver.init(context) else LocalAdbDriver.stop()
        if (mode == InjectionMode.EVENT) RemoteController.initDevice() else RemoteController.close()
    }

    fun setMode(context: Context, mode: InjectionMode) {
        currentMode = mode
        DeviceInfo.setInjectionMode(context, mode.key)
        if (AtvService.displayCode != null) activate(context, mode)
    }

    fun stopDrivers() {
        LocalAdbDriver.stop()
        RemoteController.close()
        lastUsedEngine = ""
    }

    fun dispatchButton(name: String): String {
        val lower = name.lowercase().trim()
        val mapped = menuBindingButton != "none" && menuBindingButton.equals(lower, true)
        val mode = currentMode
        val used = when (mode) {
            InjectionMode.ADB -> if (LocalAdbDriver.sendKey(lower, mapped)) "ADB" else null
            InjectionMode.EVENT -> if (RemoteController.sendKey(lower, mapped)) "event" else null
            InjectionMode.AUTO, InjectionMode.A11Y ->
                if (AtvAccessibilityService.instance?.sendKey(lower) == true) "Accessibility" else null
        }
        return (used ?: "unavailable").also { lastUsedEngine = it }
    }
}
