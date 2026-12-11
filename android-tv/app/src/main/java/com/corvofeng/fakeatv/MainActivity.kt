package com.corvofeng.fakeatv

import android.content.ActivityNotFoundException
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Bundle
import android.provider.Settings
import android.widget.Button
import android.widget.TextView
import android.widget.Toast
import androidx.appcompat.app.AlertDialog
import androidx.appcompat.app.AppCompatActivity

class MainActivity : AppCompatActivity() {

    private lateinit var tvStatus: TextView
    private lateinit var tvIp: TextView
    private lateinit var tvPin: TextView
    private lateinit var tvAccessibility: TextView
    private lateinit var tvMenuBinding: TextView
    private lateinit var tvInjectionMode: TextView
    private lateinit var tvDriverStatus: TextView
    private lateinit var tvLog: TextView
    private lateinit var btnToggle: Button
    private lateinit var btnAccessibility: Button
    private lateinit var btnMenuBinding: Button
    private lateinit var btnInjectionMode: Button

    private val infoWorker = java.util.concurrent.Executors.newSingleThreadExecutor()
    private var infoPending = false
    private var nextInfo = 0L
    private var networkInfo = ""
    private var deviceName = ""
    private var deviceId = ""

    private val refresh = object : Runnable {
        override fun run() { updateUi(); tvPin.postDelayed(this, 1000) }
    }
    private val logEntries = mutableListOf<String>()

    private val receiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            val type = intent?.getStringExtra(AtvService.EXTRA_EVENT_TYPE) ?: return
            val detail = intent.getStringExtra(AtvService.EXTRA_EVENT_DETAIL) ?: ""
            appendLog(if (type == "ServerStatus" && detail == "failed") getString(R.string.start_failed) else "[$type] $detail")
            if (type == "ServerStatus") updateUi()
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)

        KeyDispatcher.init(this)
        deviceName = DeviceInfo.getDeviceName(this)
        deviceId = DeviceInfo.getDeviceId(this)
        networkInfo = getString(R.string.loading)

        tvStatus = findViewById(R.id.tvStatus)
        tvIp = findViewById(R.id.tvIp)
        tvPin = findViewById(R.id.tvPin)
        tvAccessibility = findViewById(R.id.tvAccessibility)
        tvMenuBinding = findViewById(R.id.tvMenuBinding)
        tvInjectionMode = findViewById(R.id.tvInjectionMode)
        tvDriverStatus = findViewById(R.id.tvDriverStatus)
        tvLog = findViewById(R.id.tvLog)
        btnToggle = findViewById(R.id.btnToggle)
        btnAccessibility = findViewById(R.id.btnAccessibility)
        btnMenuBinding = findViewById(R.id.btnMenuBinding)
        btnInjectionMode = findViewById(R.id.btnInjectionMode)

        btnMenuBinding.setOnClickListener {
            showMenuBindingDialog()
        }

        btnInjectionMode.setOnClickListener {
            showInjectionModeDialog()
        }

        btnToggle.setOnClickListener {
            if (AtvService.isRunning || AtvService.displayCode != null) {
                val intent = Intent(this, AtvService::class.java).apply {
                    action = AtvService.ACTION_STOP
                }
                startService(intent)
            } else {
                startAtvService()
            }
        }

        // Tap the status while stopped to forget the previously enrolled owner.
        tvPin.setOnClickListener {
            if (!AtvService.isRunning && !AtvService.isShuttingDown && AtvService.displayCode == null &&
                java.io.File(noBackupFilesDir, "companion-owner").exists()) {
                AlertDialog.Builder(this).setTitle(R.string.forget_title)
                    .setMessage(R.string.forget_text)
                    .setNegativeButton(R.string.cancel, null)
                    .setPositiveButton(R.string.forget) { _, _ ->
                        val deleted = !AtvService.isShuttingDown && AtvService.displayCode == null &&
                            java.io.File(noBackupFilesDir, "companion-owner").delete()
                        Toast.makeText(this, if (deleted) R.string.forgotten else R.string.forget_failed, Toast.LENGTH_SHORT).show()
                        updateUi()
                    }.show()
            }
        }
        btnAccessibility.setOnClickListener {
            if (AtvAccessibilityService.isServiceRunning) {
                Toast.makeText(this, R.string.access_active, Toast.LENGTH_SHORT).show()
                return@setOnClickListener
            }
            try {
                val intent = Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)
                startActivity(intent)
            } catch (e: ActivityNotFoundException) {
                AlertDialog.Builder(this)
                    .setTitle(R.string.access_settings)
                    .setMessage(R.string.access_manual)
                    .setPositiveButton(android.R.string.ok, null)
                    .show()
            }
        }

    }

    override fun onResume() {
        super.onResume()
        val filter = IntentFilter(AtvService.BROADCAST_EVENT)
        androidx.core.content.ContextCompat.registerReceiver(
            this, receiver, filter, androidx.core.content.ContextCompat.RECEIVER_NOT_EXPORTED
        )
        tvPin.removeCallbacks(refresh)
        refresh.run()
    }

    override fun onPause() {
        tvPin.removeCallbacks(refresh)
        super.onPause()
        unregisterReceiver(receiver)
    }

    private fun startAtvService() {
        val deviceName = DeviceInfo.getDeviceName(this)
        val intent = Intent(this, AtvService::class.java).apply {
            action = AtvService.ACTION_START
            putExtra(AtvService.EXTRA_NAME, deviceName)
        }
        try { startForegroundService(intent) } catch (_: IllegalStateException) {
            Toast.makeText(this, R.string.start_failed, Toast.LENGTH_LONG).show()
        }
    }

    private fun updateUi() {
        val running = AtvService.isRunning
        val starting = !running && AtvService.displayCode != null
        if (!infoPending && android.os.SystemClock.elapsedRealtime() >= nextInfo) {
            infoPending = true
            nextInfo = android.os.SystemClock.elapsedRealtime() + 5_000
            infoWorker.execute {
                val result = DeviceInfo.getLocalIpAddress(applicationContext)
                runOnUiThread {
                    infoPending = false
                    if (!isDestroyed) {
                        networkInfo = result ?: getString(R.string.unknown)
                        tvIp.text = getString(R.string.network_id, networkInfo, deviceId)
                    }
                }
            }
        }
        tvStatus.text = getString(when { running -> R.string.status_on; starting -> R.string.status_starting; else -> R.string.status_off }, deviceName)
        tvStatus.setTextColor(if (running) 0xFF4CAF50.toInt() else 0xFFFF9800.toInt())
        btnToggle.setText(when { running -> R.string.stop; starting -> R.string.cancel_start; else -> R.string.start })

        tvIp.text = getString(R.string.network_id, networkInfo, deviceId)
        val ownerSaved = java.io.File(noBackupFilesDir, "companion-owner").exists()
        tvPin.isFocusable = !running && !starting && !AtvService.isShuttingDown && ownerSaved
        tvPin.text = when {
            starting -> getString(R.string.network_wait)
            !running -> getString(if (ownerSaved && !AtvService.isShuttingDown) R.string.saved_forget else R.string.pair_stopped)
            ownerSaved -> getString(R.string.saved)
            android.os.SystemClock.elapsedRealtime() >= AtvService.showCodeUntil -> getString(R.string.expired)
            else -> getString(R.string.code, AtvService.displayCode?.toString() ?: "…")
        }

        val binding = DeviceInfo.getMenuButtonBinding(this)
        btnMenuBinding.isEnabled = KeyDispatcher.supportsMenuBinding
        tvMenuBinding.text = if (KeyDispatcher.supportsMenuBinding)
            getString(R.string.menu_setting, getString(buttons.firstOrNull { it.first == binding }?.second ?: R.string.menu_none))
            else getString(R.string.menu_advanced)
        tvInjectionMode.text = getString(R.string.mode_setting, getString(KeyDispatcher.currentMode.label))
        val access = AtvAccessibilityService.isServiceRunning
        fun state(on: Boolean) = getString(if (on) R.string.ready else R.string.inactive)
        val last = when (val item = KeyDispatcher.lastUsedEngine) {
            "" -> getString(R.string.no_commands)
            "unavailable" -> getString(R.string.not_sent)
            else -> item
        }
        tvDriverStatus.text = getString(R.string.driver_status, state(RemoteController.isHardwareAvailable), state(LocalAdbDriver.isConnected.get()), state(access), last)
        tvAccessibility.setText(R.string.access_note)
        tvAccessibility.setTextColor(if (access) 0xFF4CAF50.toInt() else 0xFFFF9800.toInt())
    }

    private fun showInjectionModeDialog() {
        val modes = InjectionMode.values()
        val options = modes.map { getString(it.label) }.toTypedArray()
        AlertDialog.Builder(this).setTitle(R.string.input_mode)
            .setSingleChoiceItems(options, modes.indexOf(KeyDispatcher.currentMode)) { dialog, index ->
                KeyDispatcher.setMode(this, modes[index])
                appendLog(getString(R.string.mode_setting, options[index]))
                updateUi()
                dialog.dismiss()
            }.setNegativeButton(R.string.cancel, null).show()
    }

    private val buttons = listOf("none" to R.string.menu_none, "play_pause" to R.string.menu_play,
        "home" to R.string.menu_home, "mute" to R.string.menu_mute, "menu" to R.string.menu_back)

    private fun showMenuBindingDialog() {
        val options = buttons.map { getString(it.second) }.toTypedArray()
        val current = DeviceInfo.getMenuButtonBinding(this)
        AlertDialog.Builder(this).setTitle(R.string.menu_dialog)
            .setSingleChoiceItems(options, buttons.indexOfFirst { it.first == current }.coerceAtLeast(0)) { dialog, index ->
                val selected = buttons[index].first
                // Settings apply in-process; no reason to create a background service on a stopped TV.
                DeviceInfo.setMenuButtonBinding(this, selected)
                KeyDispatcher.menuBindingButton = selected
                RemoteController.menuBindingButton = selected
                appendLog(getString(R.string.menu_setting, options[index]))
                updateUi()
                dialog.dismiss()
            }.setNegativeButton(R.string.cancel, null).show()
    }

    private fun appendLog(line: String) {
        logEntries.add(0, line)
        if (logEntries.size > 15) {
            logEntries.removeLast()
        }
        tvLog.text = logEntries.joinToString("\n")
    }

    override fun onDestroy() {
        infoWorker.shutdownNow()
        super.onDestroy()
    }
}
