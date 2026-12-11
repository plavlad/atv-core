package com.corvofeng.fakeatv

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.content.Context
import android.graphics.Path
import android.os.Build
import android.os.Bundle
import android.util.DisplayMetrics
import android.util.Log
import android.view.WindowManager
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo

class AtvAccessibilityService : AccessibilityService() {

    companion object {
        private const val TAG = "AtvAccessibility"
        @Volatile var instance: AtvAccessibilityService? = null
            private set

        val isServiceRunning: Boolean
            get() = instance != null
    }

    private var screenWidth = 1920
    private var screenHeight = 1080
    private var pointerX = 960f
    private var pointerY = 540f

    override fun onServiceConnected() {
        super.onServiceConnected()
        instance = this
        Log.i(TAG, "Accessibility connected")

        val wm = getSystemService(Context.WINDOW_SERVICE) as? WindowManager
        if (wm != null) {
            val metrics = DisplayMetrics()
            @Suppress("DEPRECATION")
            wm.defaultDisplay.getMetrics(metrics)
            screenWidth = metrics.widthPixels
            screenHeight = metrics.heightPixels
            pointerX = screenWidth / 2f
            pointerY = screenHeight / 2f
            Log.i(TAG, "Screen resolution: ${screenWidth}x${screenHeight}")
        }

    }

    // Resolve the current focus only at dispatch time, never retain a previous app’s field.
    override fun onAccessibilityEvent(event: AccessibilityEvent?) = Unit

    override fun onInterrupt() {
        Log.w(TAG, "AtvAccessibilityService interrupted")
    }

    override fun onDestroy() {
        super.onDestroy()
        instance = null
        Log.i(TAG, "AtvAccessibilityService destroyed")
    }

    private fun eligible(node: AccessibilityNodeInfo): Boolean =
        node.isFocused && node.isEnabled && node.isEditable && node.isVisibleToUser &&
            !node.isPassword && TextEdit.acceptsType(node.inputType) &&
            (Build.VERSION.SDK_INT < 34 || !node.isAccessibilityDataSensitive) &&
            node.actionList.any { it.id == AccessibilityNodeInfo.ACTION_SET_TEXT }

    @Synchronized
    fun setFocusedText(text: String, insert: Boolean): Boolean {
        val node = findFocus(AccessibilityNodeInfo.FOCUS_INPUT) ?: return false
        try {
            if (!node.refresh() || !eligible(node)) return false
            val edit = (if (!insert) TextEdit.snapshot(text) else {
                val before = if (node.isShowingHintText) "" else node.text ?: ""
                TextEdit.insert(before, node.textSelectionStart, node.textSelectionEnd, text)
            }) ?: return false
            val args = Bundle().apply {
                putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, edit.value)
            }
            if (!node.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, args)) return false
            // Some editors filter/transcode input. Never reposition in another or changed field.
            if (insert && node.refresh() && eligible(node) && node.text?.toString() == edit.value) {
                val selection = Bundle().apply {
                    putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, edit.cursor)
                    putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, edit.cursor)
                }
                node.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION, selection)
            }
            return true
        } finally {
            @Suppress("DEPRECATION")
            node.recycle()
        }
    }

    fun sendKey(name: String): Boolean {
        return try {
            when (name.lowercase().trim()) {
                "menu" -> performGlobalAction(GLOBAL_ACTION_BACK)
                "home" -> performGlobalAction(GLOBAL_ACTION_HOME)
                "power" -> performGlobalAction(GLOBAL_ACTION_POWER_DIALOG)
                "select" -> {
                    if (Build.VERSION.SDK_INT >= 33 && performGlobalAction(GLOBAL_ACTION_DPAD_CENTER)) return true
                    val focused = findFocus(AccessibilityNodeInfo.FOCUS_INPUT)
                        ?: findFocus(AccessibilityNodeInfo.FOCUS_ACCESSIBILITY)
                    try { focused?.performAction(AccessibilityNodeInfo.ACTION_CLICK) == true }
                    finally { @Suppress("DEPRECATION") focused?.recycle() }
                }
                "up" -> navigateDpad(android.view.View.FOCUS_UP, if (Build.VERSION.SDK_INT >= 33) GLOBAL_ACTION_DPAD_UP else null)
                "down" -> navigateDpad(android.view.View.FOCUS_DOWN, if (Build.VERSION.SDK_INT >= 33) GLOBAL_ACTION_DPAD_DOWN else null)
                "left" -> navigateDpad(android.view.View.FOCUS_LEFT, if (Build.VERSION.SDK_INT >= 33) GLOBAL_ACTION_DPAD_LEFT else null)
                "right" -> navigateDpad(android.view.View.FOCUS_RIGHT, if (Build.VERSION.SDK_INT >= 33) GLOBAL_ACTION_DPAD_RIGHT else null)
                "play_pause" -> AtvMediaManager.handleMediaCommand(this, "play_pause", 0)
                "volume_up", "volume_down", "mute" -> {
                    val audio = getSystemService(android.media.AudioManager::class.java) ?: return false
                    if (audio.isVolumeFixed) return false
                    val adjust = when (name) {
                        "volume_up" -> android.media.AudioManager.ADJUST_RAISE
                        "volume_down" -> android.media.AudioManager.ADJUST_LOWER
                        else -> android.media.AudioManager.ADJUST_TOGGLE_MUTE
                    }
                    audio.adjustVolume(adjust, android.media.AudioManager.FLAG_SHOW_UI)
                    true
                }
                else -> false
            }
        } catch (_: RuntimeException) { false }
    }

    private fun navigateDpad(direction: Int, global: Int?): Boolean {
        // Prefer Android TV's real system D-pad action when the OEM provides it.
        if (global != null && performGlobalAction(global)) return true
        val focused = findFocus(AccessibilityNodeInfo.FOCUS_INPUT) ?: return false
        try {
            val next = focused.focusSearch(direction)
            try { return next?.performAction(AccessibilityNodeInfo.ACTION_FOCUS) == true }
            finally { @Suppress("DEPRECATION") next?.recycle() }
        } finally { @Suppress("DEPRECATION") focused.recycle() }
    }

    fun handleTouch(dx: Double, dy: Double, phase: Int) {
        if (phase == 2 && dx.isFinite() && dy.isFinite()) { // Moved
            val sensitivity = 1.5f
            pointerX = (pointerX + dx.toFloat() * sensitivity).coerceIn(0f, screenWidth.toFloat())
            pointerY = (pointerY + dy.toFloat() * sensitivity).coerceIn(0f, screenHeight.toFloat())
        }
    }

    fun handleMouseClick() {
        tap(pointerX, pointerY)
    }

    private fun tap(x: Float, y: Float) {
        val path = Path().apply {
            moveTo(x, y)
        }
        val stroke = GestureDescription.StrokeDescription(path, 0, 50)
        val gesture = GestureDescription.Builder().addStroke(stroke).build()
        dispatchGesture(gesture, null, null)
    }

}
