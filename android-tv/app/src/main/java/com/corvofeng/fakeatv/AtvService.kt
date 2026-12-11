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
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.os.IBinder
import android.os.PowerManager
import android.util.Log
import androidx.core.app.NotificationCompat

class AtvService : Service(), AtvNative.Callback {

    companion object {
        private const val TAG = "AtvService"
        // All service instances share one FIFO for the process-global native receiver.
        private val nativeQueue = java.util.concurrent.Executors.newSingleThreadExecutor()
        private val shutdowns = java.util.concurrent.atomic.AtomicInteger()
        val isShuttingDown get() = shutdowns.get() != 0
        private const val PAIRING_WINDOW_MS = 180_000L
        private const val MAX_ATTEMPTS = 60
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


    private val main = Handler(Looper.getMainLooper())
    @Volatile private var generation = 0L
    private var active = false // main thread only
    @Volatile private var acceptingInput = false

    override fun onCreate() {
        super.onCreate()
        createNotificationChannel()
        initMenuBinding()
    }

    private fun initMenuBinding() {
        val binding = DeviceInfo.getMenuButtonBinding(this)
        KeyDispatcher.menuBindingButton = binding
        RemoteController.menuBindingButton = binding
        Log.i(TAG, "Initialized menu button binding: $binding")
    }

    private fun applyMenuBinding(button: String) {
        val lower = button.lowercase().trim()
        DeviceInfo.setMenuButtonBinding(this, lower)
        KeyDispatcher.menuBindingButton = lower
        RemoteController.menuBindingButton = lower
        Log.i(TAG, "Applied menu button binding: $lower")
        broadcast("MenuBinding", lower)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> {
                stopServer()
                stopSelf()
            }
            ACTION_SET_MENU_BINDING -> {
                val btn = intent.getStringExtra(EXTRA_BUTTON)
                    ?: intent.getStringExtra("button")
                    ?: "none"
                applyMenuBinding(btn)
            }
            ACTION_START -> if (!active) {
                val name = intent.getStringExtra(EXTRA_NAME) ?: DeviceInfo.getDeviceName(this)
                val pin = 1000 + java.security.SecureRandom().nextInt(9000)
                displayCode = pin
                startServer(name, pin)
            }
            else -> { stopSelf(); return START_NOT_STICKY }
        }
        return START_NOT_STICKY
    }

    private fun startServer(name: String, pin: Int) {
        active = true
        val ticket = ++generation
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                startForeground(NOTIFICATION_ID, buildNotification(name), ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE)
            } else {
                startForeground(NOTIFICATION_ID, buildNotification(name))
            }
            val wm = applicationContext.getSystemService(WIFI_SERVICE) as? WifiManager
            multicastLock = wm?.createMulticastLock("FakeAtv:Discovery")
            multicastLock?.acquire()
            val pm = getSystemService(POWER_SERVICE) as? PowerManager
            wakeLock = pm?.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "FakeAtv:Receiver")
            wakeLock?.acquire()
        } catch (e: RuntimeException) {
            // Foreground promotion is required. Never run a hidden receiver after a failure.
            Log.e(TAG, "Cannot start foreground receiver", e)
            failStart()
            return
        }
        KeyDispatcher.init(this, connectDriver = true)

        fun attempt(number: Int) {
            if (ticket != generation) return
            nativeQueue.execute {
                if (ticket != generation) return@execute
                // The native trust window starts during the successful native start, not
                // when the user requests a start while the TV is still offline.
                val began = SystemClock.elapsedRealtime()
                val started = try {
                    val ip = DeviceInfo.getLocalIpAddress(this)
                    if (ip.isNullOrBlank()) false else {
                        val id = DeviceInfo.getDeviceId(this)
                        AtvNative.nativeStartServer(name, pin, id, DeviceInfo.getServerIdentifier(this, id),
                            ip, DeviceInfo.identitySeed(this), java.io.File(noBackupFilesDir, "companion-owner").absolutePath, this)
                    }
                } catch (e: LinkageError) {
                    Log.e(TAG, "Receiver library unavailable", e)
                    main.post { if (generation == ticket) failStart() }
                    return@execute
                } catch (e: Exception) {
                    Log.e(TAG, "Cannot initialize receiver", e)
                    main.post { if (generation == ticket) failStart() }
                    return@execute
                }
                main.post {
                    if (ticket == generation) {
                        if (started) {
                            showCodeUntil = began + PAIRING_WINDOW_MS
                            acceptingInput = true
                            isRunning = true
                            broadcast("ServerStatus", "running")
                        } else if (number >= MAX_ATTEMPTS) {
                            failStart()
                        } else {
                            main.postDelayed({ attempt(number + 1) }, 2_500)
                        }
                    }
                }
            }
        }
        attempt(1)
    }

    private fun failStart() {
        stopServer("failed")
        stopSelf()
    }

    private fun stopServer(status: String = "stopped") {
        if (!active) return
        active = false
        acceptingInput = false
        ++generation
        main.removeCallbacksAndMessages(null)
        isRunning = false
        displayCode = null
        showCodeUntil = 0
        // Never block Android's main thread waiting for startup or native shutdown.
        // FIFO order guarantees that this stop cannot tear down a later start.
        shutdowns.incrementAndGet()
        nativeQueue.execute {
            try { AtvNative.nativeStopServer() }
            catch (e: LinkageError) { Log.w(TAG, "Receiver library unavailable during shutdown", e) }
            finally { shutdowns.decrementAndGet() }
        }
        KeyDispatcher.stopDrivers()
        multicastLock?.let { if (it.isHeld) it.release() }
        wakeLock?.let { if (it.isHeld) it.release() }
        multicastLock = null
        wakeLock = null
        stopForeground(STOP_FOREGROUND_REMOVE)
        broadcast("ServerStatus", status)
    }

    override fun onButton(name: String) {
        if (!acceptingInput) return
        val lowerName = name.lowercase().trim()
        val isMapped = KeyDispatcher.supportsMenuBinding && KeyDispatcher.menuBindingButton.isNotBlank() &&
                KeyDispatcher.menuBindingButton != "none" &&
                KeyDispatcher.menuBindingButton.equals(lowerName, ignoreCase = true)

        val display = if (isMapped) "$name -> MENU" else name
        val engine = KeyDispatcher.dispatchButton(name)
        Log.i(TAG, "onButton: $display via [$engine]")
        broadcast("Button", "$display [$engine]")
    }

    override fun onTouch(dx: Double, dy: Double, phase: Int) {
        if (!acceptingInput) return
        AtvAccessibilityService.instance?.handleTouch(dx, dy, phase)
    }

    override fun onAudio(volume: Double, muted: Boolean) {
        if (!acceptingInput) return
        broadcast("Audio", "vol=$volume muted=$muted")
    }

    override fun onEvent(kind: String, detail: String) {
        if (!acceptingInput) return
        Log.i(TAG, "onEvent: $kind $detail")
        if (kind == "MouseClick") {
            AtvAccessibilityService.instance?.handleMouseClick()
        }
        broadcast("Event", "$kind: $detail")
    }

    override fun onTextInput(text: String) = applyText(text, insert = false)
    override fun onTextInsertion(text: String) = applyText(text, insert = true)

    private fun applyText(text: String, insert: Boolean) {
        if (!acceptingInput) return
        val inserted = try { AtvAccessibilityService.instance?.setFocusedText(text, insert) == true }
            catch (_: RuntimeException) { false }
        val status = if (inserted) "applied" else "ignored"
        Log.i(TAG, "onTextInput: $status")
        broadcast("TextInput", status)
    }

    override fun onMediaCommand(command: String, param: Long) {
        if (!acceptingInput) return
        Log.i(TAG, "onMediaCommand: $command $param")
        val sent = AtvMediaManager.handleMediaCommand(this, command, param)
        broadcast("MediaCommand", "$command: " + if (sent) "dispatched" else "unavailable")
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
        val channel = NotificationChannel(CHANNEL_ID, getString(R.string.notification_channel), NotificationManager.IMPORTANCE_LOW).apply {
            description = getString(R.string.notification_description)
        }
        getSystemService(NotificationManager::class.java)?.createNotificationChannel(channel)
    }

    private fun buildNotification(name: String): Notification {
        val pendingIntent = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE
        )

        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle(getString(R.string.app_name))
            .setContentText(getString(R.string.notification_listening, name))
            .setSmallIcon(android.R.drawable.ic_menu_compass)
            .setContentIntent(pendingIntent)
            .setOngoing(true)
            .build()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onDestroy() {
        stopServer()
        super.onDestroy()
    }
}
