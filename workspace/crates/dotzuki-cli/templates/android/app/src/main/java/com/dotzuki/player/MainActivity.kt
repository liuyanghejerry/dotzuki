package com.dotzuki.player

import android.app.Activity
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.KeyEvent
import android.view.View
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.widget.FrameLayout
import android.widget.Toast
import androidx.core.content.ContextCompat
import androidx.core.util.Consumer
import androidx.window.java.layout.WindowInfoTrackerCallbackAdapter
import androidx.window.layout.FoldingFeature
import androidx.window.layout.WindowInfoTracker
import androidx.window.layout.WindowLayoutInfo
import java.nio.charset.StandardCharsets

class MainActivity : Activity() {
    private lateinit var gameView: GameSurfaceView
    private lateinit var gamepad: GamepadView
    private lateinit var panel: CommandPanel
    private val tracker by lazy { WindowInfoTrackerCallbackAdapter(WindowInfoTracker.getOrCreate(this)) }
    private val windowListener = Consumer<WindowLayoutInfo> { info ->
        gamepad.creases = info.displayFeatures.filterIsInstance<FoldingFeature>()
            .filter { it.isSeparating || it.occlusionType == FoldingFeature.OcclusionType.FULL }
            .take(2).map { it.bounds }
    }
    private var windowFocused = false
    private var resumed = false
    private var editingControls = false
    private val audio = DotzukiAudio()
    private val handler = Handler(Looper.getMainLooper())
    private var runtimeReady = false
    private var lastSave = ""
    private var touchBits = 0
    private var hardwareBits = 0
    private val savePoll = object : Runnable {
        override fun run() {
            persistSave()
            handler.postDelayed(this, SAVE_POLL_MS)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val preferences = getSharedPreferences(SAVE_STORE, MODE_PRIVATE)
        lastSave = preferences.getString(SAVE_KEY, "") ?: ""
        val pack = resources.openRawResource(R.raw.game).use { it.readBytes() }
        val save = lastSave.takeIf { it.isNotEmpty() }?.toByteArray(StandardCharsets.UTF_8)
        if (!NativeBridge.create(pack, save)) {
            Toast.makeText(this, "Game failed to start: ${NativeBridge.lastError()}", Toast.LENGTH_LONG).show()
            finish()
            return
        }
        runtimeReady = true

        gameView = GameSurfaceView(this)
        gamepad = GamepadView(this).apply {
            onInputChanged = {
                touchBits = it
                updateInput()
            }
        }
        panel = CommandPanel(this)
        gamepad.onGameTap = { x, y -> gameView.clickToMove(x - gameView.left, y - gameView.top) }
        gamepad.onRegions = { panel.place(gameView, it) }
        gameView.onFrame = { panel.refresh(gamepad) }
        gamepad.onSettingsChanged = {
            editingControls = it
            updatePlayback()
        }
        setContentView(FrameLayout(this).apply {
            setBackgroundColor(android.graphics.Color.BLACK)
            addView(gameView, FrameLayout.LayoutParams(-1, -1))
            addView(gamepad, FrameLayout.LayoutParams(-1, -1))
            addView(panel.details)
            addView(panel)
        })
        enterImmersiveMode()
        panel.refresh(gamepad)
        handler.postDelayed(savePoll, SAVE_POLL_MS)
    }

    override fun onStart() {
        super.onStart()
        if (runtimeReady) tracker.addWindowLayoutInfoListener(this, ContextCompat.getMainExecutor(this), windowListener)
    }

    override fun onStop() {
        if (runtimeReady) tracker.removeWindowLayoutInfoListener(windowListener)
        super.onStop()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        windowFocused = hasFocus
        if (hasFocus) enterImmersiveMode()
        if (runtimeReady) updatePlayback()
    }

    override fun onResume() {
        super.onResume()
        if (!runtimeReady) return
        resumed = true
        updatePlayback()
    }

    override fun onPause() {
        resumed = false
        if (runtimeReady) {
            updatePlayback()
            persistSave()
        }
        super.onPause()
    }

    override fun onDestroy() {
        handler.removeCallbacks(savePoll)
        if (runtimeReady) {
            audio.stop()
            persistSave()
            NativeBridge.destroy()
            runtimeReady = false
        }
        super.onDestroy()
    }

    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        val bit = inputBit(keyCode) ?: return super.onKeyDown(keyCode, event)
        if (editingControls || !resumed) return true
        hardwareBits = hardwareBits or (1 shl bit)
        updateInput()
        return true
    }

    override fun onKeyUp(keyCode: Int, event: KeyEvent): Boolean {
        val bit = inputBit(keyCode) ?: return super.onKeyUp(keyCode, event)
        hardwareBits = hardwareBits and (1 shl bit).inv()
        updateInput()
        return true
    }

    private fun updatePlayback() {
        if (resumed && windowFocused && !editingControls) {
            gameView.resumeFrames()
            audio.start()
        } else {
            panel.cancelPress()
            gamepad.releaseAll()
            touchBits = 0
            hardwareBits = 0
            gameView.pauseFrames()
            audio.stop()
        }
    }

    private fun updateInput() {
        if (runtimeReady) gameView.inputBits = touchBits or hardwareBits
    }

    private fun enterImmersiveMode() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            @Suppress("DEPRECATION")
            window.setDecorFitsSystemWindows(false)
            window.insetsController?.let {
                it.hide(WindowInsets.Type.systemBars())
                it.systemBarsBehavior = WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            }
        } else {
            @Suppress("DEPRECATION")
            window.decorView.systemUiVisibility = (
                View.SYSTEM_UI_FLAG_FULLSCREEN or
                    View.SYSTEM_UI_FLAG_HIDE_NAVIGATION or
                    View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                )
        }
    }

    private fun persistSave() {
        if (!runtimeReady) return
        val bytes = NativeBridge.exportSave() ?: return
        val save = String(bytes, StandardCharsets.UTF_8)
        if (save.isEmpty() || save == lastSave) return
        getSharedPreferences(SAVE_STORE, MODE_PRIVATE)
            .edit()
            .putString(SAVE_KEY, save)
            .apply()
        lastSave = save
    }

    private companion object {
        const val SAVE_STORE = "dotzuki-game"
        const val SAVE_KEY = "save-v1"
        const val SAVE_POLL_MS = 500L

        fun inputBit(keyCode: Int): Int? = when (keyCode) {
            KeyEvent.KEYCODE_BUTTON_A, KeyEvent.KEYCODE_BUTTON_X, KeyEvent.KEYCODE_ENTER -> 0
            KeyEvent.KEYCODE_BUTTON_B, KeyEvent.KEYCODE_BUTTON_Y, KeyEvent.KEYCODE_ESCAPE -> 1
            KeyEvent.KEYCODE_BUTTON_SELECT -> 2
            KeyEvent.KEYCODE_BUTTON_START -> 3
            KeyEvent.KEYCODE_DPAD_RIGHT -> 4
            KeyEvent.KEYCODE_DPAD_LEFT -> 5
            KeyEvent.KEYCODE_DPAD_UP -> 6
            KeyEvent.KEYCODE_DPAD_DOWN -> 7
            else -> null
        }
    }
}
