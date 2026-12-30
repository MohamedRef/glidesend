package dev.glidesend.app

import android.app.Activity
import android.app.AlertDialog
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import org.json.JSONObject

/**
 * What GlideSend shows when it is opened again after it was swiped out of Recents and a transfer
 * went on without a screen. The Rust UI cannot move to a new screen, so GlideSend has to start
 * again ([RestartActivity]), and that would end the transfer. This waits for it instead: it shows
 * the transfer, or the request with Accept and Decline, and opens GlideSend once nothing is under
 * way. Exit ends everything, as under the notification.
 *
 * Only while on screen: Android would not let GlideSend open itself from the background.
 */
class WaitingScreen(private val activity: Activity) {

    private val handler = Handler(Looper.getMainLooper())
    private val look = Runnable { look() }
    private var dialog: AlertDialog? = null
    private var buttons = ""
    private var waited = false
    private var answered = -1L
    private var answeredAt = 0L

    init {
        open++
    }

    fun resume() {
        handler.removeCallbacks(look)
        look()
    }

    fun pause() = handler.removeCallbacks(look)

    fun close() {
        pause()
        dialog?.dismiss()
        dialog = null
    }

    /** Its activity is destroyed. */
    fun end() {
        close()
        open--
    }

    private fun look() {
        val holding = Notifier.holding()
        if (holding == null) {
            if (waited) {
                // It ended just now: its last answer goes out and the chat is saved first.
                waited = false
                handler.postDelayed(look, SETTLE_MS)
            } else {
                close()
                RestartActivity.restart(activity) // ends this process: does not return
            }
            return
        }
        waited = true
        show(JSONObject(holding))
        handler.postDelayed(look, LOOK_EVERY_MS)
    }

    private fun show(holding: JSONObject) {
        val request = holding.optLong("request", -1L)
        val asks = request >= 0
        // Answered here, and Rust has not taken the answer yet.
        if (asks && request == answered && SystemClock.elapsedRealtime() - answeredAt < SETTLE_MS) return
        val title = holding.optString("title")
        val text = holding.optString("text")
        val accept = holding.optString("accept")
        // The words change every second, the buttons only from a request to a transfer.
        val shape = "$request $accept"
        val old = dialog
        if (old != null && old.isShowing && shape == buttons) {
            old.setTitle(title)
            old.setMessage(text)
            return
        }
        old?.dismiss()
        buttons = shape
        val builder = AlertDialog.Builder(activity)
            .setTitle(title)
            .setMessage(text)
            .setOnCancelListener { activity.finish() }
        if (asks) {
            if (accept.isNotEmpty()) {
                builder.setPositiveButton(accept) { _, _ -> answer(request, true) }
            }
            builder.setNegativeButton(holding.optString("decline")) { _, _ -> answer(request, false) }
        } else {
            builder.setPositiveButton(holding.optString("close")) { _, _ -> activity.finish() }
            builder.setNegativeButton(holding.optString("exit")) { _, _ ->
                TransferForegroundService.exitFrom(activity)
            }
        }
        dialog = builder.show().apply { setCanceledOnTouchOutside(false) }
    }

    private fun answer(request: Long, accept: Boolean) {
        answered = request
        answeredAt = SystemClock.elapsedRealtime()
        Notifier.answer(request, accept)
    }

    companion object {
        private const val LOOK_EVERY_MS = 500L
        private const val SETTLE_MS = 1500L

        // Screens not destroyed yet; main thread only.
        private var open = 0

        /** Whether one waits for the UI's work: that must not end with the UI's own screen. */
        fun isOpen(): Boolean = open > 0
    }
}
