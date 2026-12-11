package com.corvofeng.fakeatv

import android.content.Context
import android.content.SharedPreferences
import android.net.ConnectivityManager
import android.os.Build
import android.provider.Settings
import java.net.Inet4Address
import java.net.NetworkInterface
import java.util.UUID

object DeviceInfo {

    const val PREF_MENU_BUTTON_BINDING = "menu_button_binding"
    const val PREF_INJECTION_MODE = "injection_mode"

    /** Local secret, never derived from a public device ID; excluded from Android backup. */
    @Synchronized fun identitySeed(context: Context): ByteArray {
        val file = java.io.File(context.noBackupFilesDir, "companion-identity")
        val store = android.util.AtomicFile(file)
        try {
            // readFully lets AtomicFile finish recovery before deciding this is a new installation.
            return store.readFully().also { require(it.size == 32) { "Invalid receiver identity" } }
        } catch (missing: java.io.FileNotFoundException) {
            if (file.exists() || java.io.File(context.noBackupFilesDir, "companion-owner").exists()) throw missing
        }
        val seed = ByteArray(32).also { java.security.SecureRandom().nextBytes(it) }
        val out = store.startWrite()
        try { out.write(seed); store.finishWrite(out) }
        catch (e: Exception) { store.failWrite(out); throw e }
        return store.readFully().also { require(it.contentEquals(seed)) { "Receiver identity could not be saved" } }
    }

    fun getPrefs(context: Context): SharedPreferences {
        val storageContext = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && !context.isDeviceProtectedStorage) {
            try {
                context.createDeviceProtectedStorageContext()
            } catch (_: Exception) {
                context
            }
        } else {
            context
        }
        return storageContext.getSharedPreferences("fakeatv_device_prefs", Context.MODE_PRIVATE)
    }

    fun getMenuButtonBinding(context: Context): String {
        return getPrefs(context).getString(PREF_MENU_BUTTON_BINDING, "none") ?: "none"
    }

    fun setMenuButtonBinding(context: Context, buttonName: String) {
        getPrefs(context).edit().putString(PREF_MENU_BUTTON_BINDING, buttonName.lowercase()).apply()
    }

    fun getInjectionMode(context: Context): String {
        return getPrefs(context).getString(PREF_INJECTION_MODE, "auto") ?: "auto"
    }

    fun setInjectionMode(context: Context, mode: String) {
        getPrefs(context).edit().putString(PREF_INJECTION_MODE, mode.lowercase()).apply()
    }

    fun getDeviceName(context: Context): String {
        val prefs = getPrefs(context)
        val customName = prefs.getString("custom_device_name", null)
        if (!customName.isNullOrBlank()) {
            return customName
        }

        // Check if device is Dangbei
        if (Build.BRAND.equals("Dangbei", ignoreCase = true) ||
            Build.MANUFACTURER.equals("Dangbei", ignoreCase = true) ||
            Build.MODEL.startsWith("DBBOX", ignoreCase = true)
        ) {
            return "当贝盒子"
        }

        val systemName = try {
            Settings.Global.getString(context.contentResolver, Settings.Global.DEVICE_NAME)
        } catch (_: Exception) {
            null
        }

        if (!systemName.isNullOrBlank() && systemName != "Android TV") {
            return systemName
        }

        return Build.MODEL?.takeIf { it.isNotBlank() } ?: "Android TV"
    }

    @Synchronized fun getDeviceId(context: Context): String {
        val prefs = getPrefs(context)
        val cached = prefs.getString("device_id", null)
        if (!cached.isNullOrBlank()) {
            return cached
        }

        // A public discovery address is not a pairing identity. Preserve previous installs'
        // stable addresses above; new installs need neither the hardware MAC nor Android ID.
        val bytes = ByteArray(6).also { java.security.SecureRandom().nextBytes(it) }
        bytes[0] = ((bytes[0].toInt() and 0xFC) or 0x02).toByte() // local unicast
        val deviceId = bytes.joinToString(":") { "%02X".format(java.util.Locale.ROOT, it.toInt() and 0xFF) }

        prefs.edit().putString("device_id", deviceId).apply()
        return deviceId
    }

    fun getServerIdentifier(context: Context, deviceId: String): String {
        val prefs = getPrefs(context)
        val cached = prefs.getString("server_uuid", null)
        if (!cached.isNullOrBlank()) {
            return cached
        }

        val uuid = UUID.nameUUIDFromBytes("FakeAtv:$deviceId".toByteArray()).toString().uppercase()
        prefs.edit().putString("server_uuid", uuid).apply()
        return uuid
    }

    fun getLocalIpAddress(context: Context): String? {
        // 1. Try ConnectivityManager on API 23+
        try {
            val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                val network = cm?.activeNetwork
                if (network != null) {
                    val linkProps = cm.getLinkProperties(network)
                    if (linkProps != null) {
                        for (linkAddr in linkProps.linkAddresses) {
                            val addr = linkAddr.address
                            if (addr is Inet4Address && !addr.isLoopbackAddress) {
                                val host = addr.hostAddress
                                if (!host.isNullOrBlank() && host != "0.0.0.0" && host != "127.0.0.1") {
                                    return host
                                }
                            }
                        }
                    }
                }
            }
        } catch (_: Exception) {}

        // 2. Iterate NetworkInterfaces (works for both Wi-Fi and Ethernet on all Android versions)
        try {
            val interfaces = NetworkInterface.getNetworkInterfaces() ?: return null
            for (intf in interfaces) {
                if (intf.isLoopback || !intf.isUp) continue
                for (addr in intf.inetAddresses) {
                    if (addr is Inet4Address && !addr.isLoopbackAddress) {
                        val host = addr.hostAddress
                        if (!host.isNullOrBlank() && host != "0.0.0.0" && host != "127.0.0.1") {
                            return host
                        }
                    }
                }
            }
        } catch (_: Exception) {}

        return null
    }

}
