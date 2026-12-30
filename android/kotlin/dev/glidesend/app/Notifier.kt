package dev.glidesend.app

import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.RemoteInput
import android.content.Context
import android.content.Intent
import android.graphics.drawable.Icon
import android.os.Build
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicInteger

/**
 * Posts the news of something received while GlideSend is not on screen. Rust composes the words
 * in the style chosen in Settings, and says how it goes out.
 */
object Notifier {
    // High importance, so that each one pops up on screen. A channel's importance cannot change
    // once made: 0.5.23's quieter channel (status bar only) is removed and this one replaces it.
    private const val CHANNEL_ID = "glidesend_arrivals"
    private const val OLD_CHANNEL_ID = "glidesend_received"

    // With "Pop up with sound" off: into the list only, without a sound.
    private const val QUIET_CHANNEL_ID = "glidesend_arrivals_quiet"

    /** The device whose chat a tap on the notification opens, in the intent that opens the app. */
    private const val EXTRA_CHAT = "dev.glidesend.app.OPEN_CHAT"

    // The tap's own action. With the launcher's (MAIN) Android may only bring a running GlideSend
    // forward and drop the intent, chat and all; another action always reaches onNewIntent.
    private const val ACTION_OPEN_CHAT = "dev.glidesend.app.action.OPEN_CHAT"

    // Accept and Decline under a request's notification. They go to the transfer service, not to
    // the app's screen, so answering does not open GlideSend.
    const val ACTION_ACCEPT_REQUEST = "dev.glidesend.app.action.ACCEPT_REQUEST"
    const val ACTION_DECLINE_REQUEST = "dev.glidesend.app.action.DECLINE_REQUEST"
    private const val EXTRA_REQUEST = "dev.glidesend.app.REQUEST"
    private const val EXTRA_NOTIFICATION = "dev.glidesend.app.NOTIFICATION"

    // This run of GlideSend. Requests are numbered from 1 in every run, so an answer to a request
    // of an earlier one must not reach the request that has its number now.
    private const val EXTRA_RUN = "dev.glidesend.app.RUN"
    private val run = UUID.randomUUID().toString()

    // Requests go out under this tag, which tells them from the news of what arrived: a request
    // ends with its run, the news stays.
    private const val REQUEST_TAG = "request"

    /** The notification of each request still open, by the request's number. */
    private val requests = ConcurrentHashMap<Long, Int>()

    // Reply under the news of something received: a text typed in the notification goes back to
    // that device through the transfer service, without opening the app.
    const val ACTION_REPLY = "dev.glidesend.app.action.REPLY"
    private const val EXTRA_PEER = "dev.glidesend.app.PEER"
    private const val REPLY_KEY = "dev.glidesend.app.REPLY_TEXT"

    /** A reply that could not be sent, in the intent that opens its chat. */
    private const val EXTRA_UNSENT = "dev.glidesend.app.UNSENT_REPLY"

    // Clear of the transfer service's own notification id, and of an earlier run's: a
    // notification of that run (a reply that was not sent among them) stays until it is seen. The
    // seconds since 1970 move on faster than notifications come; halved range, as the buttons'
    // codes are twice the id.
    private val nextId = AtomicInteger(2000 + (System.currentTimeMillis() / 1000 % 500_000_000).toInt())

    /**
     * `how` lists words: "expand" lets a long body open up to several lines, "popup" sends it on
     * the channel that pops up with a sound. An empty `body` shows the title alone. `answer`,
     * "<request>\n<accept>\n<decline>", puts the request's own buttons under it, and
     * "<request>" alone only says which request it is about; empty for none.
     * `reply`, "<label>\n<hint>", puts Reply under it, with a text field; empty for none.
     */
    @android.annotation.TargetApi(Build.VERSION_CODES.O)
    fun post(activity: Activity, title: String, body: String, peer: String, how: String, answer: String, reply: String): String {
        if (activity.hasWindowFocus()) return "in-front"
        // Channels came with Android 8, as for the transfer notification.
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return "old"
        return try {
            val manager = activity.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
            if (manager.getNotificationChannel(OLD_CHANNEL_ID) != null) {
                manager.deleteNotificationChannel(OLD_CHANNEL_ID)
            }
            val words = how.split(',')
            val popup = "popup" in words
            val channel = if (popup) CHANNEL_ID else QUIET_CHANNEL_ID
            if (manager.getNotificationChannel(channel) == null) {
                manager.createNotificationChannel(
                    if (popup) {
                        NotificationChannel(CHANNEL_ID, activity.getString(R.string.received_channel), NotificationManager.IMPORTANCE_HIGH).apply {
                            description = activity.getString(R.string.received_channel_description)
                        }
                    } else {
                        NotificationChannel(QUIET_CHANNEL_ID, activity.getString(R.string.quiet_channel), NotificationManager.IMPORTANCE_LOW).apply {
                            description = activity.getString(R.string.quiet_channel_description)
                        }
                    },
                )
            }
            val builder = Notification.Builder(activity, channel)
                .setSmallIcon(R.drawable.ic_stat_glidesend)
                .setContentTitle(title)
                .setAutoCancel(true)
                .setCategory(Notification.CATEGORY_MESSAGE)
            if (body.isNotEmpty()) {
                builder.setContentText(body)
                if ("expand" in words) builder.setStyle(Notification.BigTextStyle().bigText(body))
            }
            val id = nextId.getAndIncrement()
            openChatIntent(activity, id, peer)?.let { builder.setContentIntent(it) }
            answerButtons(activity, id, answer).forEach { builder.addAction(it) }
            replyButton(activity, id, peer, reply)?.let { builder.addAction(it) }
            val request = answer.substringBefore('\n').toLongOrNull()
            if (request == null) {
                manager.notify(id, builder.build())
            } else {
                manager.notify(REQUEST_TAG, id, builder.build())
                requests.put(request, id)?.let { manager.cancel(REQUEST_TAG, it) }
            }
            "ok"
        } catch (e: Exception) {
            android.util.Log.w("GlideSend", "Could not post a notification", e)
            "error"
        }
    }

    /** `request` was answered, taken back or ran out of time: its notification goes. */
    fun requestEnded(context: Context, request: Long) {
        val id = requests.remove(request) ?: return
        (context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager).cancel(REQUEST_TAG, id)
    }

    /** As GlideSend starts: the requests of an earlier run ended with it. */
    fun clearOldRequests(context: Context) {
        try {
            val manager = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
            manager.activeNotifications
                .filter { it.tag == REQUEST_TAG && it.id !in requests.values }
                .forEach { manager.cancel(it.tag, it.id) }
        } catch (e: RuntimeException) {
            android.util.Log.w("GlideSend", "Could not clear old requests", e)
        }
    }

    /**
     * Opens GlideSend on the chat with `peer`, also from the transfer service's notification.
     * Each notification has its own (`id`).
     */
    fun openChatIntent(context: Context, id: Int, peer: String): PendingIntent? {
        val open = openChat(context, peer) ?: return null
        return PendingIntent.getActivity(
            context,
            id,
            open,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
    }

    /**
     * The intent that opens GlideSend on the chat with `peer`, through the launcher entry in the
     * app's color (also for the share sheet's and the launcher's device shortcuts).
     */
    fun openChat(context: Context, peer: String): Intent? {
        val launch = context.packageManager.getLaunchIntentForPackage(context.packageName) ?: return null
        return Intent(ACTION_OPEN_CHAT)
            .setComponent(launch.component)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            .putExtra(EXTRA_CHAT, peer)
    }

    /** Decline and Accept for the request in `answer` ("<request>\n<accept>\n<decline>"). */
    @android.annotation.TargetApi(Build.VERSION_CODES.O)
    private fun answerButtons(context: Context, notification: Int, answer: String): List<Notification.Action> {
        val parts = answer.split('\n')
        val request = parts.firstOrNull()?.toLongOrNull() ?: return emptyList()
        if (parts.size < 3) return emptyList()
        return listOf(
            answerButton(context, notification, request, parts[2], ACTION_DECLINE_REQUEST, 0),
            answerButton(context, notification, request, parts[1], ACTION_ACCEPT_REQUEST, 1),
        )
    }

    @android.annotation.TargetApi(Build.VERSION_CODES.O)
    private fun answerButton(
        context: Context,
        notification: Int,
        request: Long,
        label: String,
        action: String,
        slot: Int,
    ): Notification.Action {
        val intent = Intent(context, TransferForegroundService::class.java)
            .setAction(action)
            .putExtra(EXTRA_REQUEST, request)
            .putExtra(EXTRA_RUN, run)
            .putExtra(EXTRA_NOTIFICATION, notification)
        val pending = PendingIntent.getService(
            context,
            notification * 2 + slot,
            intent,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val button = Notification.Action.Builder(
            Icon.createWithResource(context, R.drawable.ic_stat_glidesend),
            label,
            pending,
        )
        // Accepting from the lock screen asks to unlock the phone first (Android 12 and later).
        if (action == ACTION_ACCEPT_REQUEST && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            button.setAuthenticationRequired(true)
        }
        return button.build()
    }

    /**
     * Reply with a text field ("<label>\n<hint>" in `reply`), for the device `peer`. The intent
     * must stay mutable: Android writes the typed text into it.
     */
    @android.annotation.TargetApi(Build.VERSION_CODES.O)
    private fun replyButton(context: Context, notification: Int, peer: String, reply: String): Notification.Action? {
        val parts = reply.split('\n')
        val label = parts.firstOrNull()?.takeIf { it.isNotEmpty() } ?: return null
        if (peer.isEmpty()) return null
        val intent = Intent(context, TransferForegroundService::class.java)
            .setAction(ACTION_REPLY)
            .putExtra(EXTRA_PEER, peer)
            .putExtra(EXTRA_NOTIFICATION, notification)
        val mutable = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0
        val pending = PendingIntent.getService(
            context,
            // Clear of the request buttons' codes (notification * 2 + 0 or 1).
            -notification,
            intent,
            mutable or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val input = RemoteInput.Builder(REPLY_KEY)
            .setLabel(parts.getOrNull(1)?.takeIf { it.isNotEmpty() } ?: label)
            .build()
        val button = Notification.Action.Builder(
            Icon.createWithResource(context, R.drawable.ic_stat_glidesend),
            label,
            pending,
        )
            .addRemoteInput(input)
            .setAllowGeneratedReplies(false)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            button.setSemanticAction(Notification.Action.SEMANTIC_ACTION_REPLY)
        }
        return button.build()
    }

    /**
     * A text was typed under Reply: the notification goes, and Rust sends the text back. When
     * GlideSend no longer runs, a note with the text takes its place and opens its chat.
     */
    fun replyFrom(context: Context, intent: Intent) {
        val manager = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        val id = intent.getIntExtra(EXTRA_NOTIFICATION, 0)
        val peer = intent.getStringExtra(EXTRA_PEER)
        val text = RemoteInput.getResultsFromIntent(intent)?.getCharSequence(REPLY_KEY)?.toString()
        if (peer != null && !text.isNullOrBlank()) {
            try {
                nativeReply(peer, text)
            } catch (e: UnsatisfiedLinkError) {
                android.util.Log.w("GlideSend", "GlideSend does not run: a reply is kept", e)
                if (keepReply(context, manager, id, peer, text)) return
            }
        }
        // Taken off, else Android keeps it spinning as if the reply were still on its way.
        manager.cancel(id)
    }

    /** Shows `text` as not sent, in place of notification `id`; a tap puts it in its chat. */
    private fun keepReply(context: Context, manager: NotificationManager, id: Int, peer: String, text: String): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return false
        val open = openChat(context, peer)?.putExtra(EXTRA_UNSENT, text) ?: return false
        // The channel the notification came on: made before it was posted.
        val channel = listOf(CHANNEL_ID, QUIET_CHANNEL_ID).firstOrNull { manager.getNotificationChannel(it) != null }
            ?: return false
        return try {
            val tap = PendingIntent.getActivity(
                context,
                id,
                open,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
            val note = Notification.Builder(context, channel)
                .setSmallIcon(R.drawable.ic_stat_glidesend)
                .setContentTitle(context.getString(R.string.reply_not_sent))
                .setContentText(text)
                .setStyle(Notification.BigTextStyle().bigText(text))
                .setCategory(Notification.CATEGORY_ERROR)
                .setOnlyAlertOnce(true)
                .setAutoCancel(true)
                .setContentIntent(tap)
                .build()
            manager.notify(id, note)
            true
        } catch (e: Exception) {
            android.util.Log.w("GlideSend", "Could not show a reply that was not sent", e)
            false
        }
    }

    @JvmStatic
    external fun nativeReply(peer: String, text: String)

    /** Accept or Decline was tapped: the notification goes, and Rust answers the request. */
    fun answerFrom(context: Context, intent: Intent) {
        val manager = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        val id = intent.getIntExtra(EXTRA_NOTIFICATION, 0)
        manager.cancel(REQUEST_TAG, id)
        val request = intent.getLongExtra(EXTRA_REQUEST, -1)
        if (request < 0) return
        if (intent.getStringExtra(EXTRA_RUN) != run) {
            // Its request ended with the run that asked. An older version gave it no tag.
            manager.cancel(id)
            return
        }
        answer(request, intent.action == ACTION_ACCEPT_REQUEST)
    }

    /** Answers `request`, from its notification or from [WaitingScreen]. */
    fun answer(request: Long, accept: Boolean) {
        try {
            nativeAnswerRequest(request, accept)
        } catch (e: UnsatisfiedLinkError) {
            android.util.Log.w("GlideSend", "Could not answer a request from its notification", e)
        }
    }

    @JvmStatic
    external fun nativeAnswerRequest(request: Long, accept: Boolean)

    /**
     * What GlideSend would lose if it started again now (notice.rs `Holding`), as JSON; null when
     * nothing is under way.
     */
    fun holding(): String? =
        try {
            nativeHolding().ifEmpty { null }
        } catch (e: UnsatisfiedLinkError) {
            null
        }

    @JvmStatic
    external fun nativeHolding(): String

    /** Hands Rust the chat that a tapped notification opens, once: the extra is taken off. */
    fun openChatFrom(intent: Intent?) {
        val peer = intent?.getStringExtra(EXTRA_CHAT) ?: return
        intent.removeExtra(EXTRA_CHAT)
        val unsent = intent.getStringExtra(EXTRA_UNSENT)
        intent.removeExtra(EXTRA_UNSENT)
        try {
            if (unsent != null) nativeUnsentReply(peer, unsent)
            nativeOnOpenChat(peer)
        } catch (e: UnsatisfiedLinkError) {
            android.util.Log.w("GlideSend", "Could not open the chat of a notification", e)
        }
    }

    @JvmStatic
    external fun nativeOnOpenChat(peer: String)

    @JvmStatic
    external fun nativeUnsentReply(peer: String, text: String)

    /** "Turn off Receive" under the transfer service's notification: Rust turns Receive off. */
    fun turnOffReceive(): Boolean =
        try {
            nativeTurnOffReceive()
            true
        } catch (e: UnsatisfiedLinkError) {
            android.util.Log.w("GlideSend", "Could not turn Receive off from the notification", e)
            false
        }

    @JvmStatic
    external fun nativeTurnOffReceive()

    /** GlideSend's screen is in front again: Rust looks at the network at once. */
    fun onScreen() {
        try {
            nativeOnScreen()
        } catch (e: UnsatisfiedLinkError) {
            // The app is only starting: it looks at the network by itself.
        }
    }

    @JvmStatic
    external fun nativeOnScreen()

    /** Before Exit ends GlideSend: Rust saves Receive as off. */
    fun beforeExit() {
        try {
            nativeBeforeExit()
        } catch (e: UnsatisfiedLinkError) {
            android.util.Log.w("GlideSend", "Could not save Receive as off before Exit", e)
        }
    }

    @JvmStatic
    external fun nativeBeforeExit()
}
