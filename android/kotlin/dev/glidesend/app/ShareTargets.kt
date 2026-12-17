package dev.glidesend.app

import android.content.Context
import android.content.Intent
import android.content.pm.ShortcutInfo
import android.content.pm.ShortcutManager
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Typeface
import android.graphics.drawable.Icon
import android.os.Build
import android.util.Log

/**
 * The devices GlideSend sends to most, as Android shortcuts (Rust picks them, see
 * `AppState::share_targets`):
 * - in the system share sheet (Direct Share, Android 10+): a share sent to one goes straight to
 *   that device, without stopping on the Devices page;
 * - when the app icon is held (Android 7.1+): a tap opens the chat with that device.
 *
 * The share sheet finds them through `res/xml/glidesend_share_targets.xml`, which the launcher
 * entries name in their `android.app.shortcuts` meta-data (scripts/patch_android_project.py).
 */
object ShareTargets {
    private const val TAG = "GlideSend"

    /** The category the share sheet looks for; the same as in glidesend_share_targets.xml. */
    const val CATEGORY = "dev.glidesend.app.category.SHARE_TARGET"

    /** A shortcut's id is this followed by the device's key (its certificate fingerprint). */
    private const val PREFIX = "device:"

    /** The most devices offered: the share sheet shows about four of an app's in its top row. */
    private const val MOST = 4

    // The last list from Rust, to skip a call that changes nothing (Android limits how often an
    // app in the background may set its shortcuts) and to set it again after the icon's color
    // changes: shortcuts belong to the launcher entry that was enabled when they were set.
    @Volatile private var lastLines: String? = null
    @Volatile private var lastComponent: String? = null

    /**
     * Sets the devices offered, the first first. `lines` holds one device per line: its key and
     * its name, separated by a tab. An empty list takes them all away.
     */
    fun publish(context: Context, lines: String) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.N_MR1) return
        val manager = context.getSystemService(ShortcutManager::class.java) ?: return
        val component = context.packageManager.getLaunchIntentForPackage(context.packageName)?.component
        val componentName = component?.flattenToString()
        if (lines == lastLines && componentName == lastComponent) return
        val shortcuts = parse(lines).mapIndexedNotNull { rank, device ->
            val open = Notifier.openChat(context, device.key) ?: return@mapIndexedNotNull null
            val builder = ShortcutInfo.Builder(context, PREFIX + device.key)
                .setShortLabel(device.name.ifBlank { "?" })
                .setLongLabel(device.name.ifBlank { "?" })
                .setIcon(avatar(device))
                .setIntent(open)
                .setRank(rank)
            if (component != null) builder.setActivity(component)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                builder.setCategories(setOf(CATEGORY)).setLongLived(true)
            }
            builder.build()
        }
        try {
            if (manager.setDynamicShortcuts(shortcuts)) {
                lastLines = lines
                lastComponent = componentName
            }
        } catch (e: RuntimeException) {
            // Rate limited in the background, or the launcher entry is being switched.
            Log.w(TAG, "Could not set the device shortcuts", e)
        }
    }

    /**
     * Sets the last list again when the launcher entry enabled now is another one (after a
     * color change); otherwise nothing is done.
     */
    fun republish(context: Context) {
        val lines = lastLines ?: return
        publish(context, lines)
    }

    /**
     * The device a share was sent to from the share sheet, or "" when the app itself was picked.
     * Android tells which shortcut it was by its id.
     */
    fun peerOf(intent: Intent): String {
        val id = intent.getStringExtra(Intent.EXTRA_SHORTCUT_ID) ?: return ""
        return keyOf(id)
    }

    /** The device key in a shortcut id, or "" when the id is not a device's. */
    internal fun keyOf(id: String): String =
        if (id.startsWith(PREFIX)) id.substring(PREFIX.length).trim() else ""

    internal data class Device(val key: String, val name: String)

    internal fun parse(lines: String): List<Device> =
        lines.lineSequence()
            .map { it.split('\t') }
            .filter { it.isNotEmpty() && it[0].isNotBlank() }
            .map { Device(it[0].trim(), it.getOrElse(1) { "" }.trim()) }
            .distinctBy { it.key }
            .take(MOST)
            .toList()

    // The colors of the device avatars, picked by the device's key so each keeps its own.
    private val COLORS = intArrayOf(
        0xFF4F46E5.toInt(), // indigo
        0xFF0D9488.toInt(), // teal
        0xFFE76F51.toInt(), // coral
        0xFF7C3AED.toInt(), // violet
        0xFF2563EB.toInt(), // blue
        0xFF16A34A.toInt(), // green
    )

    internal fun colorIndex(key: String): Int = Math.floorMod(key.hashCode(), COLORS.size)

    /** The first letter of the name, as a person would read it (a whole emoji or letter). */
    internal fun initial(name: String): String {
        val trimmed = name.trim()
        if (trimmed.isEmpty()) return "?"
        val end = trimmed.offsetByCodePoints(0, 1)
        return trimmed.substring(0, end).uppercase()
    }

    /** A round avatar with the device's first letter, as the device list draws it. */
    private fun avatar(device: Device): Icon {
        // Adaptive icons are drawn at 108 dp, of which the middle 72 dp show.
        val size = 216
        val bitmap = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        val adaptive = Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
        val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = COLORS[colorIndex(device.key)] }
        if (adaptive) {
            canvas.drawColor(fill.color)
        } else {
            canvas.drawCircle(size / 2f, size / 2f, size / 2f, fill)
        }
        val letter = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Color.WHITE
            textAlign = Paint.Align.CENTER
            typeface = Typeface.create(Typeface.DEFAULT, Typeface.BOLD)
            textSize = if (adaptive) size * 0.30f else size * 0.45f
        }
        val y = size / 2f - (letter.descent() + letter.ascent()) / 2f
        canvas.drawText(initial(device.name), size / 2f, y, letter)
        return if (adaptive) Icon.createWithAdaptiveBitmap(bitmap) else Icon.createWithBitmap(bitmap)
    }
}
