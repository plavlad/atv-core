package com.corvofeng.fakeatv

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.util.Log
import androidx.core.app.NotificationCompat

class AtvService : Service(), AtvNative.Callback {

    companion object {
        private const val TAG = "AtvService"
        const val CHANNEL_ID = "fake_atv_service_channel"
        const val NOTIFICATION_ID = 1001

        const val ACTION_START = "com.corvofeng.fakeatv.ACTION_START"
        const val ACTION_STOP = "com.corvofeng.fakeatv.ACTION_STOP"
        const val ACTION_SET_MENU_BINDING = "com.corvofeng.fakeatv.SET_MENU_BINDING"
        const val BROADCAST_EVENT = "com.corvofeng.fakeatv.EVENT_BROADCAST"

        const val EXTRA_NAME = "extra_name"
        const val EXTRA_BUTTON = "extra_button"
        const val EXTRA_EVENT_TYPE = "extra_event_type"
        const val EXTRA_EVENT_DETAIL = "extra_event_detail"

        @Volatile var displayCode: Int? = null
            private set
        @Volatile var showCodeUntil: Long = 0
            private set
        @Volatile
        var isRunning = false
            private set
    }

    private var multicastLock: WifiManager.MulticastLock? = null
    private var wakeLock: PowerManager.WakeLock? = null


    @Volatile
    private var isStopping = false
    private var startThread: Thread? = null

    override fun onCreate() {
        super.onCreate()
        createNotificationChannel()
        initMenuBinding()
    }

    private fun initMenuBinding() {
        val binding = DeviceInfo.getMenuButtonBinding(this)
        KeyDispatcher.menuBindingButton = binding
        RemoteController.menuBindingButton = binding
        AtvAccessibilityService.instance?.menuBindingButton = binding
        Log.i(TAG, "Initialized menu button binding: $binding")
    }

    private fun applyMenuBinding(button: String) {
        val lower = button.lowercase().trim()
        DeviceInfo.setMenuButtonBinding(this, lower)
        KeyDispatcher.menuBindingButton = lower
        RemoteController.menuBindingButton = lower
        AtvAccessibilityService.instance?.menuBindingButton = lower
        Log.i(TAG, "Applied menu button binding: $lower")
        broadcast("MenuBinding", lower)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> {
                stopServer()
                stopForeground(STOP_FOREGROUND_REMOVE)
                stopSelf()
            }
            ACTION_SET_MENU_BINDING -> {
                val btn = intent.getStringExtra(EXTRA_BUTTON)
                    ?: intent.getStringExtra("button")
                    ?: "none"
                applyMenuBinding(btn)
            }
            ACTION_START -> if (!isRunning && startThread?.isAlive != true) {
                KeyDispatcher.init(this, connectDriver = true)
                val name = intent.getStringExtra(EXTRA_NAME) ?: DeviceInfo.getDeviceName(this)
                val pin = 1000 + java.security.SecureRandom().nextInt(9000)
                displayCode = pin
                showCodeUntil = android.os.SystemClock.elapsedRealtime() + 180_000
                startServer(name, pin)
            }
            else -> { stopSelf(); return START_NOT_STICKY }
        }
        return START_NOT_STICKY
    }

    @Synchronized
    private fun startServer(name: String, pin: Int) {
        isStopping = false

        if (isRunning) return

        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                startForeground(
                    NOTIFICATION_ID,
                    buildNotification(name),
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE
                )
            } else {
                startForeground(NOTIFICATION_ID, buildNotification(name))
            }
        } catch (e: Exception) {
            Log.e(TAG, "Failed to startForeground", e)
        }

        // Acquire MulticastLock to allow Bonjour mDNS discovery on Android TV Wi-Fi
        if (multicastLock == null || !multicastLock!!.isHeld) {
            val wm = applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
            multicastLock = wm?.createMulticastLock("FakeAtvMulticastLock")?.apply {
                setReferenceCounted(true)
                acquire()
            }
        }

        // Acquire WakeLock to keep networking responsive (indefinite for TV)
        if (wakeLock == null || !wakeLock!!.isHeld) {
            val pm = getSystemService(Context.POWER_SERVICE) as? PowerManager
            wakeLock = pm?.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "FakeAtv:WakeLock")?.apply {
                acquire()
            }
        }

        val deviceId = DeviceInfo.getDeviceId(this)
        val serverId = DeviceInfo.getServerIdentifier(this, deviceId)

        if (startThread?.isAlive == true) {
            return
        }

        startThread = Thread {
            var attempts = 0
            val maxAttempts = 60 // 60 attempts * 2.5s = 150 seconds (handles boot Wi-Fi delay)
            while (!isRunning && !isStopping && attempts < maxAttempts) {
                attempts++
                val localIp = DeviceInfo.getLocalIpAddress(this)
                val hasValidIp = !localIp.isNullOrBlank()

                if (hasValidIp) {
                    Log.i(TAG, "Attempt $attempts: starting native server with IP $localIp (приёмник: $name)")
                    val started = try {
                        AtvNative.nativeStartServer(name, pin, deviceId, serverId, localIp!!,
                            DeviceInfo.identitySeed(this), java.io.File(noBackupFilesDir, "companion-owner").absolutePath, this)
                    } catch (e: Exception) {
                        Log.e(TAG, "Не удалось открыть локальное хранилище сопряжения", e)
                        false
                    }
                    if (isStopping || Thread.currentThread().isInterrupted) {
                        if (started) AtvNative.nativeStopServer()
                        break
                    }
                    if (started) {
                        isRunning = true
                        broadcast("ServerStatus", "running")
                        Log.i(TAG, "Native server started successfully on attempt $attempts with IP $localIp")
                        break
                    } else {
                        Log.w(TAG, "nativeStartServer returned false on attempt $attempts, will retry in 2.5s")
                    }
                } else {
                    Log.i(TAG, "Waiting for network IP before starting server (attempt $attempts/$maxAttempts)...")
                }

                try {
                    Thread.sleep(2500)
                } catch (_: InterruptedException) {
                    break
                }
            }

            if (!isRunning && !isStopping) {
                Log.e(TAG, "Failed to start native server after $attempts attempts")
                broadcast("ServerStatus", "failed")
                stopSelf()
            }
        }.apply {
            this.name = "AtvServerStartThread"
            start()
        }
    }

    @Synchronized
    private fun stopServer() {
        isStopping = true
        startThread?.interrupt()
        startThread = null

        displayCode = null
        showCodeUntil = 0
        Log.i(TAG, "Stopping native server")
        AtvNative.nativeStopServer()
        isRunning = false

        multicastLock?.let {
            if (it.isHeld) it.release()
        }
        wakeLock?.let {
            if (it.isHeld) it.release()
        }
        broadcast("ServerStatus", "stopped")
    }

    override fun onButton(name: String) {
        val lowerName = name.lowercase().trim()
        val isMapped = KeyDispatcher.menuBindingButton.isNotBlank() &&
                KeyDispatcher.menuBindingButton != "none" &&
                KeyDispatcher.menuBindingButton.equals(lowerName, ignoreCase = true)

        val display = if (isMapped) "$name -> MENU" else name
        val engine = KeyDispatcher.dispatchButton(name)
        Log.i(TAG, "onButton: $display via [$engine]")
        broadcast("Button", "$display [$engine]")
    }

    override fun onTouch(dx: Double, dy: Double, phase: Int) {
        AtvAccessibilityService.instance?.handleTouch(dx, dy, phase)
    }

    override fun onAudio(volume: Double, muted: Boolean) {
        broadcast("Audio", "vol=$volume muted=$muted")
    }

    override fun onEvent(kind: String, detail: String) {
        Log.i(TAG, "onEvent: $kind $detail")
        if (kind == "MouseClick") {
            AtvAccessibilityService.instance?.handleMouseClick()
        }
        broadcast("Event", "$kind: $detail")
    }

    override fun onTextInput(text: String) {
        val inserted = AtvAccessibilityService.instance?.setFocusedText(text) == true
        val status = if (inserted) "applied" else "ignored"
        Log.i(TAG, "onTextInput: $status")
        broadcast("TextInput", status)
    }

    override fun onMediaCommand(command: String, param: Long) {
        Log.i(TAG, "onMediaCommand: $command $param")
        AtvMediaManager.handleMediaCommand(command, param)
        broadcast("MediaCommand", "$command: $param")
    }

    private fun broadcast(type: String, detail: String) {
        val intent = Intent(BROADCAST_EVENT).apply {
            putExtra(EXTRA_EVENT_TYPE, type)
            putExtra(EXTRA_EVENT_DETAIL, detail)
            setPackage(packageName)
        }
        sendBroadcast(intent)
    }

    private fun createNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val channel = NotificationChannel(
                CHANNEL_ID,
                "Сервис Apple TV Remote",
                NotificationManager.IMPORTANCE_LOW
            ).apply {
                description = "Запускает приёмник Apple TV Remote на Android TV"
            }
            val manager = getSystemService(NotificationManager::class.java)
            manager?.createNotificationChannel(channel)
        }
    }

    private fun buildNotification(name: String): Notification {
        val pendingIntent = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE
        )

        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle("Приёмник Apple TV Remote")
            .setContentText("Ожидание подключений как \"$name\"")
            .setSmallIcon(android.R.drawable.ic_menu_compass)
            .setContentIntent(pendingIntent)
            .setOngoing(true)
            .build()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onDestroy() {
        super.onDestroy()
        stopServer()


    }
}
