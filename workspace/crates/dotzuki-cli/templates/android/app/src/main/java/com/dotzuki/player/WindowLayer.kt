package com.dotzuki.player

import android.app.Activity
import android.app.AlertDialog
import android.content.pm.ActivityInfo
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.RectF
import android.os.SystemClock
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.InputDevice
import android.view.MotionEvent
import android.view.WindowManager
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.TextView
import org.json.JSONArray
import org.json.JSONObject
import java.nio.ByteBuffer
import kotlin.math.ceil
import kotlin.math.roundToInt

/** Native-resolution sibling of the game surface. Noninteractive HUD pixels
 * pass through to the existing gamepad or scrolling menu underneath. */
class WindowLayer(private val activity: Activity) : FrameLayout(activity) {
    private val density get() = resources.displayMetrics.density
    private var revision = 0
    private var modal = false
    private val targets = mutableListOf<RectF>()
    private var touching = false
    private val scene = RectF()
    private val controls = RectF()
    private var editor: AlertDialog? = null
    private var surfaceWidth = 0
    private var surfaceHeight = 0

    fun send(type: String, data: JSONObject = JSONObject()): Boolean =
        NativeBridge.hostEvent(data.put("type", type).toString().toByteArray())

    fun configure(r: FloatArray, w: Int, h: Int) {
        val d = density
        val scale = d.coerceIn(.25f, 4f)
        fun pane(i: Int) = JSONArray((i until i + 4).map { r[it] / d })
        surfaceWidth = ceil(w / d * scale).toInt()
        surfaceHeight = ceil(h / d * scale).toInt()
        touching = false
        scene.set(r[0],r[1],r[0]+r[2],r[1]+r[3])
        controls.set(r[4],r[5],r[4]+r[6],r[5]+r[7])
        // In overlay mode the virtual controller must arbitrate its own presses.
        if (RectF.intersects(controls,scene) || controls.top > scene.bottom + .5f*d) scene.setEmpty()
        placeEditor()
        send("viewport", JSONObject().put("value", JSONObject()
            .put("width", w/d).put("height", h/d).put("density", scale)
            .put("scene", pane(0)).put("controls", pane(4)).put("details", pane(8))
            .put("tabletop", r[5] > r[1] + r[3] + .5f*d)
            .put("ui_scale", resources.configuration.fontScale.coerceIn(.5f, 4f))))
    }

    fun capabilities() {
        val features = JSONObject()
        for (key in listOf("orientation","haptics","back","keyboard","mouse","gamepad","text_input","audio_focus"))
            features.put(key, true)
        send("capabilities", JSONObject().put("value", features))
    }

    private fun rect(array: JSONArray): RectF {
        val x = array.getDouble(0).toFloat() * density
        val y = array.getDouble(1).toFloat() * density
        return RectF(x, y, x + array.getDouble(2).toFloat()*density, y + array.getDouble(3).toFloat()*density)
    }

    private fun params(r: RectF) = LayoutParams(r.width().roundToInt(), r.height().roundToInt(), Gravity.LEFT or Gravity.TOP).apply {
        leftMargin = r.left.roundToInt()
        topMargin = r.top.roundToInt()
    }

    private fun color(s: String, fallback: Int): Int = try {
        if (s.isEmpty()) fallback else Color.parseColor(if (s.length == 9) "#" + s.takeLast(2) + s.substring(1,7) else s)
    } catch (_: IllegalArgumentException) { fallback }

    private fun drawOverlay(snapshot: JSONObject) {
        revision = snapshot.getInt("revision")
        targets.clear()
        removeAllViews()
        modal = false
        val widgets = snapshot.getJSONArray("widgets")
        val rows = (0 until widgets.length()).map { widgets.getJSONObject(it) }
        for (row in rows) {
            if (row.getBoolean("modal")) modal = true
            if (row.getBoolean("interactive")) targets.add(rect(row.getJSONArray("bounds")))
        }
        if (rows.any { it.getString("font") !in listOf("", "system") }) {
            val rgba = NativeBridge.hostData(2, 0)
            if (rgba != null && rgba.size == surfaceWidth * surfaceHeight * 4) {
                val bitmap = Bitmap.createBitmap(surfaceWidth, surfaceHeight, Bitmap.Config.ARGB_8888)
                bitmap.copyPixelsFromBuffer(ByteBuffer.wrap(rgba))
                addView(ImageView(activity).apply { setImageBitmap(bitmap); scaleType = ImageView.ScaleType.FIT_XY }, LayoutParams(-1,-1))
                return
            }
        }
        for (row in rows) {
            val bounds = rect(row.getJSONArray("bounds"))
            val content = rect(row.getJSONArray("content"))
            addView(TextView(activity).apply {
                text = row.getString("text")
                setPadding((content.left-bounds.left).roundToInt(), (content.top-bounds.top).roundToInt(),
                    (bounds.right-content.right).roundToInt(), (bounds.bottom-content.bottom).roundToInt())
                setTextSize(android.util.TypedValue.COMPLEX_UNIT_DIP, row.getDouble("size").toFloat())
                setLineSpacing(row.getDouble("spacing").toFloat()*density, 1f)
                gravity = Gravity.TOP or when (row.getString("align")) {
                    "center" -> Gravity.CENTER_HORIZONTAL
                    "right" -> Gravity.RIGHT
                    else -> Gravity.LEFT
                }
                includeFontPadding = false
                setTextColor(color(row.getString("color"), Color.BLACK))
                setBackgroundColor(color(row.getString("background"), Color.TRANSPARENT))
            }, params(bounds))
        }
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (event.actionMasked == MotionEvent.ACTION_DOWN && !modal && !scene.contains(event.x,event.y)
            && targets.none { it.contains(event.x,event.y) }) return false
        val source = if (event.isFromSource(InputDevice.SOURCE_MOUSE)) "mouse" else "touch"
        fun sample(i: Int, phase: String) {
            send("pointer", JSONObject().put("source", source).put("phase", phase)
                .put("x", event.getX(i)/density).put("y", event.getY(i)/density)
                .put("ms", event.eventTime).put("id", event.getPointerId(i)))
        }
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> { touching=true; sample(event.actionIndex,"down") }
            MotionEvent.ACTION_MOVE -> for (i in 0 until event.pointerCount) sample(i,"move")
            MotionEvent.ACTION_POINTER_UP, MotionEvent.ACTION_UP -> {
                sample(event.actionIndex,"up")
                touching=event.actionMasked != MotionEvent.ACTION_UP
            }
            MotionEvent.ACTION_CANCEL -> { touching=false; send("cancel") }
        }
        return true
    }

    private fun placeEditor() {
        val window = editor?.window ?: return
        if (controls.isEmpty) return
        window.setGravity(Gravity.TOP or Gravity.LEFT)
        window.attributes = window.attributes.apply {
            val w = minOf(controls.width(), 420 * density)
            x = (controls.centerX() - w / 2).roundToInt()
            y = controls.top.roundToInt()
            width = w.roundToInt()
        }
    }

    private fun edit(req: JSONObject) {
        val field = EditText(activity).apply { setText(req.getString("initial")); setSingleLine() }
        fun finish(value: String?) { send("text", JSONObject().put("value", value ?: JSONObject.NULL)) }
        val dlg = AlertDialog.Builder(activity).setView(field)
            .setNegativeButton(android.R.string.cancel) { _,_ -> finish(null) }
            .setPositiveButton(android.R.string.ok) { _,_ -> finish(field.text.toString()) }
            .setOnCancelListener { finish(null) }.create()
        editor = dlg
        dlg.setOnDismissListener { editor=null }
        dlg.window?.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE)
        dlg.show()
        placeEditor()
        field.requestFocus()
    }

    fun release() { touching=false; editor?.dismiss(); editor=null }

    fun refresh() {
        if (touching) send("clock",JSONObject().put("ms",SystemClock.uptimeMillis()))
        NativeBridge.hostData(1, revision)?.let { drawOverlay(JSONObject(it.toString(Charsets.UTF_8))) }
        val req = NativeBridge.hostData(0,0)?.let { JSONObject(it.toString(Charsets.UTF_8)) } ?: return
        when (req.getString("type")) {
            "haptic" -> performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            "text_input" -> edit(req)
            "dismiss_keyboard" -> release()
            "orientation" -> activity.requestedOrientation = when (req.getString("value")) {
                "portrait" -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
                "landscape" -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
                else -> ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
            }
        }
    }
}
