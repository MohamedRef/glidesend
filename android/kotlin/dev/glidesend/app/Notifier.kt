package dev.glidesend.app

import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Build
import java.util.concurrent.atomic.AtomicInteger

/** Posts the news of something received while GlideSend is not on screen. Rust composes the words. */
object Notifier {
    // High importance, so that each one pops up on screen. A channel's importance cannot change
    // once made: 0.5.23's quieter channel (status bar only) is removed and this one replaces it.
    private const val CHANNEL_ID = "glidesend_arrivals"
    private const val OLD_CHANNEL_ID = "glidesend_received"

    /** The device whose chat a tap on the notification opens, in the intent that opens the app. */
    private const val EXTRA_CHAT = "dev.glidesend.app.OPEN_CHAT"

    // Clear of the transfer service's own notification id.
    private val nextId = AtomicInteger(2000)

    @android.annotation.TargetApi(Build.VERSION_CODES.O)
    fun post(activity: Activity, title: String, body: String, peer: String): String {
        if (activity.hasWindowFocus()) return "in-front"
        // Channels came with Android 8, as for the transfer notification.
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return "old"
        return try {
            val manager = activity.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
            if (manager.getNotificationChannel(OLD_CHANNEL_ID) != null) {
                manager.deleteNotificationChannel(OLD_CHANNEL_ID)
            }
            if (manager.getNotificationChannel(CHANNEL_ID) == null) {
                manager.createNotificationChannel(
                    NotificationChannel(CHANNEL_ID, "Received", NotificationManager.IMPORTANCE_HIGH).apply {
                        description = "Requests, files and texts that arrive while GlideSend is in the background"
                    },
                )
            }
            val builder = Notification.Builder(activity, CHANNEL_ID)
                .setSmallIcon(R.drawable.ic_stat_glidesend)
                .setContentTitle(title)
                .setContentText(body)
                .setStyle(Notification.BigTextStyle().bigText(body))
                .setAutoCancel(true)
                .setCategory(Notification.CATEGORY_MESSAGE)
            val id = nextId.getAndIncrement()
            openChat(activity, id, peer)?.let { builder.setContentIntent(it) }
            manager.notify(id, builder.build())
            "ok"
        } catch (e: Exception) {
            android.util.Log.w("GlideSend", "Could not post a notification", e)
            "error"
        }
    }

    /** Opens GlideSend on the chat with `peer`. Each notification has its own (its id). */
    private fun openChat(context: Context, id: Int, peer: String): PendingIntent? {
        val launch = context.packageManager.getLaunchIntentForPackage(context.packageName) ?: return null
        launch.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
        launch.putExtra(EXTRA_CHAT, peer)
        return PendingIntent.getActivity(
            context,
            id,
            launch,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
    }

    /** Hands Rust the chat that a tapped notification opens, once: the extra is taken off. */
    fun openChatFrom(intent: Intent?) {
        val peer = intent?.getStringExtra(EXTRA_CHAT) ?: return
        intent.removeExtra(EXTRA_CHAT)
        try {
            nativeOnOpenChat(peer)
        } catch (e: UnsatisfiedLinkError) {
            android.util.Log.w("GlideSend", "Could not open the chat of a notification", e)
        }
    }

    @JvmStatic
    external fun nativeOnOpenChat(peer: String)
}
