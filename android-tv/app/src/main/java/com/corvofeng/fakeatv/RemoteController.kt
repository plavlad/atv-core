package com.corvofeng.fakeatv

import android.util.Log
import java.io.File
import java.io.FileOutputStream
import android.system.Os
import android.system.OsConstants

/**
 * Optional, explicitly selected vendor driver. event0 is not a stable device identity.
 * Refuse unknown models, node types and key layouts instead of guessing at hardware inputs.
 */
object RemoteController {
    private const val TAG = "RemoteController"
    private const val DEFAULT_EVENT_PATH = "/dev/input/event0"

    // Key codes matching /vendor/usr/keylayout/fdd70030_pwm.kl
    const val KEY_ENTER = 28
    const val KEY_HOME = 102
    const val KEY_UP = 103
    const val KEY_LEFT = 105
    const val KEY_RIGHT = 106
    const val KEY_DOWN = 108
    const val KEY_MUTE = 113
    const val KEY_VOLUMEDOWN = 114
    const val KEY_VOLUMEUP = 115
    const val KEY_POWER = 116
    const val KEY_MENU = 139
    const val KEY_BACK = 158
    const val KEY_PLAYPAUSE = 164
    const val KEY_SEARCH = 217

    private val KEY_MAP = mapOf(
        "up" to KEY_UP,
        "down" to KEY_DOWN,
        "left" to KEY_LEFT,
        "right" to KEY_RIGHT,
        "select" to KEY_ENTER,
        "menu" to KEY_BACK,
        "home" to KEY_HOME,
        "play_pause" to KEY_PLAYPAUSE,
        "volume_up" to KEY_VOLUMEUP,
        "volume_down" to KEY_VOLUMEDOWN,
        "mute" to KEY_MUTE,
        "power" to KEY_POWER,
        "siri" to KEY_SEARCH
    )

    private var outputStream: FileOutputStream? = null
    @Volatile var isHardwareAvailable: Boolean = false
        private set

    @Synchronized fun close() {
        try { outputStream?.close() } catch (_: Exception) {}
        outputStream = null
        isHardwareAvailable = false
    }

    @Synchronized fun initDevice(): Boolean {
        try {
            val file = File(DEFAULT_EVENT_PATH)
            val receiverName = File("/sys/class/input/event0/device/name").bufferedReader().use { it.readLine() }
            val layoutExists = File("/vendor/usr/keylayout/fdd70030_pwm.kl").isFile
            val isCharDevice = OsConstants.S_ISCHR(Os.lstat(DEFAULT_EVENT_PATH).st_mode)
            if (VendorEvents.matches(receiverName, layoutExists, isCharDevice) && file.canWrite()) {
                if (outputStream == null) {
                    outputStream = FileOutputStream(file)
                }
                isHardwareAvailable = true
                Log.i(TAG, "Hardware remote driver opened successfully: $DEFAULT_EVENT_PATH")
                return true
            } else {
                Log.d(TAG, "Cannot write to $DEFAULT_EVENT_PATH (exists=${file.exists()}, canWrite=${file.canWrite()})")
            }
        } catch (e: Exception) {
            Log.d(TAG, "Failed to open $DEFAULT_EVENT_PATH: ${e.message}")
        }
        isHardwareAvailable = false
        return false
    }

    @Volatile
    var menuBindingButton: String = "none"

    fun sendKey(name: String, isMappedToMenu: Boolean = false): Boolean {
        val lowerName = name.lowercase().trim()
        val mappedMenu = isMappedToMenu || (menuBindingButton.isNotBlank() &&
                menuBindingButton != "none" &&
                menuBindingButton.equals(lowerName, ignoreCase = true))

        val keyCode = if (mappedMenu) {
            KEY_MENU
        } else {
            KEY_MAP[lowerName]
        } ?: return false

        return sendHardwareKey(keyCode)
    }

    fun handleButton(name: String) {
        sendKey(name)
    }

    private fun sendHardwareKey(keyCode: Int): Boolean {
        synchronized(this) {
            if (outputStream == null) {
                return false
            }
            try {
                val stream = outputStream ?: return false
                stream.write(VendorEvents.keyPress(keyCode, android.os.Process.is64Bit()))
                stream.flush()
                Log.d(TAG, "Hardware key written successfully: keyCode=$keyCode")
                return true
            } catch (e: Exception) {
                Log.w(TAG, "Error writing to hardware event device: ${e.message}")
                try { outputStream?.close() } catch (_: Exception) {}
                outputStream = null
                isHardwareAvailable = false
                return false
            }
        }
    }

}
