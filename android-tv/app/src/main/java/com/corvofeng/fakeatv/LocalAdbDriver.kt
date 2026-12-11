package com.corvofeng.fakeatv

import android.content.Context
import android.util.Log
import dadb.AdbKeyPair
import dadb.AdbShellStream
import dadb.Dadb
import java.io.File
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

object LocalAdbDriver {
    private const val TAG = "LocalAdbDriver"
    private const val ADB_HOST = "127.0.0.1"
    private const val ADB_PORT = 5555

    private val executor = Executors.newSingleThreadExecutor()
    private var appContext: Context? = null
    private var dadbInstance: Dadb? = null
    private var shellStream: AdbShellStream? = null

    val isConnected = AtomicBoolean(false)

    @Volatile private var enabled = false
    private val pending = AtomicBoolean(false)
    @Volatile private var nextTry = 0L

    fun init(context: Context) {
        appContext = context.applicationContext
        enabled = true
        scheduleConnection()
    }

    fun stop() {
        enabled = false
        executor.execute { if (!enabled) closeInternal() }
    }

    private fun scheduleConnection() {
        if (!enabled || android.os.SystemClock.elapsedRealtime() < nextTry || !pending.compareAndSet(false, true)) return
        executor.execute {
            try {
                if (enabled && !connectInternal()) nextTry = android.os.SystemClock.elapsedRealtime() + 5_000
                if (!enabled) closeInternal()
            } finally { pending.set(false) }
        }
    }

    @Synchronized
    private fun connectInternal(): Boolean {
        if (isConnected.get() && shellStream != null) {
            return true
        }
        closeInternal()
        try {
            Log.i(TAG, "Attempting to connect to local ADB at $ADB_HOST:$ADB_PORT...")
            val context = appContext
            val d = if (context != null) {
                val keyDir = File(context.noBackupFilesDir, "adb")
                keyDir.mkdirs()
                val privFile = File(keyDir, "adbkey")
                val pubFile = File(keyDir, "adbkey.pub")
                if (!privFile.exists() || !pubFile.exists()) {
                    Log.i(TAG, "Generating internal ADB keypair at $keyDir...")
                    AdbKeyPair.generate(privFile, pubFile)
                }
                val keyPair = AdbKeyPair.read(privFile, pubFile)
                Dadb.create(ADB_HOST, ADB_PORT, keyPair)
            } else {
                Dadb.create(ADB_HOST, ADB_PORT)
            }

            dadbInstance = d
            val stream = d.openShell()
            shellStream = stream
            isConnected.set(true)
            Log.i(TAG, "Successfully connected to local ADB daemon!")
            return true
        } catch (e: Exception) {
            Log.w(TAG, "Failed to connect to local ADB ($ADB_HOST:$ADB_PORT): ${e.message}")
            closeInternal()
            return false
        }
    }

    @Synchronized
    private fun closeInternal() {
        try { shellStream?.close() } catch (_: Exception) {}
        try { dadbInstance?.close() } catch (_: Exception) {}
        shellStream = null
        dadbInstance = null
        isConnected.set(false)
    }

    private val KEY_MAP = mapOf(
        "up" to "KEYCODE_DPAD_UP",
        "down" to "KEYCODE_DPAD_DOWN",
        "left" to "KEYCODE_DPAD_LEFT",
        "right" to "KEYCODE_DPAD_RIGHT",
        "select" to "KEYCODE_DPAD_CENTER",
        "menu" to "KEYCODE_BACK",
        "home" to "KEYCODE_HOME",
        "play_pause" to "KEYCODE_MEDIA_PLAY_PAUSE",
        "volume_up" to "KEYCODE_VOLUME_UP",
        "volume_down" to "KEYCODE_VOLUME_DOWN",
        "mute" to "KEYCODE_VOLUME_MUTE",
        "power" to "KEYCODE_POWER",
        "siri" to "KEYCODE_SEARCH"
    )

    fun sendKey(buttonName: String, isMappedToMenu: Boolean = false): Boolean {
        val keycode = if (isMappedToMenu) {
            "KEYCODE_MENU"
        } else {
            KEY_MAP[buttonName.lowercase()] ?: return false
        }

        if (!enabled) return false
        if (!isConnected.get()) {
            scheduleConnection()
            return false
        }
        return synchronized(this) {
            if (!enabled) return false
            val stream = shellStream ?: return false
            try {
                stream.write("input keyevent $keycode\n")
                true
            } catch (e: Exception) {
                // A failed write may have been partly delivered. Reconnect for the next key;
                // do not replay this one (notably a toggle or power button).
                closeInternal()
                scheduleConnection()
                false
            }
        }
    }
}
