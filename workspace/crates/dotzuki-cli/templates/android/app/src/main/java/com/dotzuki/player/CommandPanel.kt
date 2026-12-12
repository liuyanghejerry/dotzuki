package com.dotzuki.player

import android.content.Context
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.widget.Button
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import org.json.JSONObject
import kotlin.math.hypot
import kotlin.math.roundToInt

/** Scrollable rows and a fixed Back/Continue action. The runner owns all state. */
class CommandPanel(context: Context) : LinearLayout(context) {
    private val density get() = resources.displayMetrics.density
    private val paper = Color.rgb(251, 244, 223)
    private val ink = Color.rgb(33, 62, 55)
    private val rows = LinearLayout(context).apply { orientation = VERTICAL }
    private val scroll = ScrollView(context).apply { addView(rows) }
    private val description = label()
    val details = ScrollView(context).apply {
        setBackgroundColor(paper)
        addView(description)
        visibility = GONE
    }
    private var prompt: TextView? = null
    private var separate = false
    private var revision = 0
    private var pressedRow: View? = null

    init {
        orientation = VERTICAL
        setBackgroundColor(paper)
        visibility = GONE
        val inset = (8 * density).roundToInt()
        setPadding(inset, inset, inset, inset)
        addView(scroll, LayoutParams(-1, 0, 1f))
    }

    fun cancelPress() {
        pressedRow?.isPressed = false
        pressedRow = null
    }

    fun place(scene: View, bounds: FloatArray) {
        cancelPress()
        fun position(view: View, i: Int) {
            val x = bounds[i].roundToInt()
            val y = bounds[i+1].roundToInt()
            val w = (bounds[i] + bounds[i+2]).roundToInt() - x
            val h = (bounds[i+1] + bounds[i+3]).roundToInt() - y
            val old = view.layoutParams as FrameLayout.LayoutParams
            if (old.width == w && old.height == h && old.leftMargin == x && old.topMargin == y) return
            view.layoutParams = FrameLayout.LayoutParams(w, h, Gravity.TOP or Gravity.LEFT).apply {
                leftMargin = x
                topMargin = y
            }
        }
        position(scene, 0)
        position(this, 4)
        position(details, 8)
        separate = bounds[10] > 0
        showDescription()
    }

    private fun showDescription() {
        details.visibility = if (separate && description.text.isNotEmpty()) VISIBLE else GONE
        prompt?.visibility = if (separate || description.text.isEmpty()) GONE else VISIBLE
    }

    private fun label() = TextView(context).apply {
        textSize = 19f
        setTextColor(ink)
        val inset = (12 * density).roundToInt()
        setPadding(inset, inset, inset, inset)
    }

    private fun command(parent: LinearLayout, title: String, action: Int, selected: Boolean, enabled: Boolean = true) {
        val token = revision
        val button = Button(context).apply {
            isAllCaps = false
            text = title
            textSize = 18f
            minHeight = (48 * density).roundToInt()
            isEnabled = enabled
            setTextColor(if (selected) Color.WHITE else ink)
            background = GradientDrawable().apply {
                cornerRadius = 10 * density
                setColor(if (selected) Color.rgb(33, 104, 88) else Color.rgb(255, 253, 246))
            }
            setOnClickListener { NativeBridge.panelAction(token, action) }
            var x0 = 0f
            var y0 = 0f
            setOnTouchListener { view, event ->
                when (event.actionMasked) {
                    MotionEvent.ACTION_DOWN -> {
                        cancelPress()
                        pressedRow = view
                        x0 = event.x
                        y0 = event.y
                        view.isPressed = true
                    }
                    MotionEvent.ACTION_MOVE, MotionEvent.ACTION_UP -> {
                        if (event.x < 0 || event.y < 0 || event.x >= width || event.y >= height ||
                            hypot(event.x - x0, event.y - y0) > 8 * density) cancelPress()
                        if (event.actionMasked == MotionEvent.ACTION_UP && view === pressedRow) {
                            cancelPress()
                            view.performClick()
                        }
                    }
                    else -> cancelPress()
                }
                true
            }
        }
        parent.addView(button, LayoutParams(-1, -2).apply { topMargin = (6 * density).roundToInt() })
    }

    fun refresh(gamepad: GamepadView) {
        val bytes = NativeBridge.panel(revision) ?: return
        val snapshot = JSONObject(bytes.toString(Charsets.UTF_8))
        revision = snapshot.getInt("revision")
        val p = snapshot.getJSONObject("panel")
        val pad = p.getString("kind") in listOf("map", "idle")
        val zh = resources.configuration.locales[0].language == "zh"
        cancelPress()
        visibility = if (pad) GONE else VISIBLE
        gamepad.showPad = pad
        description.text = p.getString("text")
        if (childCount > 1) removeViewAt(1)
        rows.removeAllViews()
        prompt = null
        if (p.getBoolean("advance")) {
            command(rows, description.text.toString(), -1, false)
            command(this, if (zh) "继续  ▸" else "Continue  ▸", -1, true)
        } else if (!pad) {
            prompt = label().also { it.text = description.text; rows.addView(it) }
            val items = p.getJSONArray("rows")
            val enabled = p.getBoolean("enabled")
            for (i in 0 until items.length()) {
                command(rows, items.getString(i), i, enabled && i == p.getInt("selected"), enabled)
            }
            if (!p.isNull("extra")) command(rows, p.getString("extra"), -3, false)
            if (p.getBoolean("back")) command(this, if (zh) "返回" else "Back", -2, true)
            else if (p.getString("kind") == "choice") addView(View(context), LayoutParams(-1, (56*density).roundToInt()))
        }
        showDescription()
        scroll.scrollTo(0, 0)
        details.scrollTo(0, 0)
    }
}
