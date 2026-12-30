package dev.glidesend.app

import android.app.ActivityManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import android.util.Log

/**
 * Runs while a transfer is active, and all the time Receive is on: without a service of its own
 * Android freezes GlideSend in the background within seconds, and a frozen app takes no
 * connections. Stopped by Rust once neither holds. Implements `onTimeout` for Android 15 `dataSync`
 * limits. The wake lock is held only while bytes move, and let go a minute after they stop (a
 * timer does it, so it never waits for a next update that may not come), so staying ready costs
 * no battery. How long it was held in all is kept for the battery log ([wakeLockMillis]).
 *
 * Its notification shows the transfer: Rust sends what to show about once a second (title,
 * one line, the expanded details and the progress), see [update]. Under it, "Turn off Receive"
 * (while Receive is on) and "Exit", which turns Receive off and closes GlideSend altogether, every
 * process of it; Rust gives their labels.
 *
 * Android may refuse a foreground service (Android 12+ when the app is in the background, or once
 * the `dataSync` time is used up). Every such refusal is caught: the transfer itself keeps going,
 * only the background guarantee is lost, and the app never closes because of it.
 */
class TransferForegroundService : Service() {

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_TURN_OFF_RECEIVE -> {
                // Rust turns Receive off and stops this service once nothing else needs it. The
                // button goes at once, so the tap shows it was taken before Rust answers.
                if (Notifier.turnOffReceive()) {
                    latest?.let { update(applicationContext, it.copy(turnOff = "")) }
                } else {
                    stopSelf()
                }
                return START_NOT_STICKY
            }
            ACTION_EXIT -> {
                exitApp()
                return START_NOT_STICKY
            }
            Notifier.ACTION_ACCEPT_REQUEST, Notifier.ACTION_DECLINE_REQUEST -> {
                // Answered without opening the app. A service started only for this tap ends.
                if (intent != null) Notifier.answerFrom(applicationContext, intent)
                if (!running) stopSelf(startId)
                return START_NOT_STICKY
            }
            Notifier.ACTION_REPLY -> {
                // A text typed under Reply goes back without opening the app; it is sent while
                // GlideSend runs, as it does while Receive is on.
                if (intent != null) Notifier.replyFrom(applicationContext, intent)
                if (!running) stopSelf(startId)
                return START_NOT_STICKY
            }
        }
        try {
            startAsForeground()
        } catch (e: Exception) {
            Log.w(TAG, "Could not start the transfer foreground service", e)
            startPending = false
            stopOnceStarted = false
            stopSelf(startId)
            return START_NOT_STICKY
        }
        running = true
        startPending = false
        if (stopOnceStarted) {
            // Let go before it had started (see [stopForTransfer]).
            stopOnceStarted = false
            stopSelf()
            return START_NOT_STICKY
        }
        if (latest?.moving == true) acquireWakeLock(applicationContext)
        return START_NOT_STICKY
    }

    private fun startAsForeground() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val notification = buildNotification(this, latest)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    /**
     * Closes GlideSend altogether: Receive is saved as off, the notification goes, the app's
     * screens leave Recents, and every process of the app ends, so nothing of it runs, and no other
     * device finds it, until it is opened again. It then opens with Receive off.
     */
    private fun exitApp() {
        Notifier.beforeExit()
        running = false
        releaseWakeLock()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            stopForeground(STOP_FOREGROUND_REMOVE)
        }
        stopSelf()
        try {
            getSystemService(ActivityManager::class.java)?.appTasks?.forEach { it.finishAndRemoveTask() }
        } catch (e: Exception) {
            Log.w(TAG, "Could not close GlideSend's screens", e)
        }
        main.postDelayed({ endAllProcesses() }, 300)
    }

    /** Ends GlideSend's other processes (`:restart`, while it relaunches), then this one. */
    private fun endAllProcesses() {
        val me = android.os.Process.myPid()
        try {
            getSystemService(ActivityManager::class.java)?.runningAppProcesses
                ?.filter { it.uid == android.os.Process.myUid() && it.pid != me }
                ?.forEach { android.os.Process.killProcess(it.pid) }
        } catch (e: Exception) {
            Log.w(TAG, "Could not end GlideSend's other processes", e)
        }
        android.os.Process.killProcess(me)
    }

    override fun onTimeout(startId: Int, fgsType: Int) {
        stopSelf(startId)
    }

    override fun onDestroy() {
        running = false
        latest = null
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            stopForeground(STOP_FOREGROUND_REMOVE)
        }
        releaseWakeLock()
        wakeLock = null
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    /** What the notification shows. `permille` is 0–1000, -1 for a moving bar, -2 for none. */
    data class Notice(
        val sending: Boolean,
        /** Bytes are on their way: the status bar shows Android's moving arrow. */
        val moving: Boolean,
        val title: String,
        val text: String,
        val details: String,
        val permille: Int,
        /** The labels of the notification's buttons; an empty one shows no button. */
        val turnOff: String = "",
        val exit: String = "",
        /** The device whose chat a tap opens; empty opens the app where it was. */
        val chat: String = "",
    )

    companion object {
        private const val TAG = "GlideSend"
        private const val NOTIFICATION_ID = 53317
        private const val CHANNEL_ID = "glidesend_active_transfer"
        private const val ACTION_TURN_OFF_RECEIVE = "dev.glidesend.app.TURN_OFF_RECEIVE"
        private const val ACTION_EXIT = "dev.glidesend.app.EXIT"

        /**
         * How long the wake lock holds without news; renewed once a minute while bytes move
         * ([update]). Short, so that a stalled transfer can't keep the phone awake for long.
         */
        private const val WAKE_LOCK_FOR = 3 * 60 * 1000L

        /** How long after the bytes stop the wake lock is let go: a short pause keeps it. */
        private const val IDLE_RELEASE = 60_000L

        // Set on the main thread (the service's callbacks and [update] run there); [isRunning]
        // reads it from Rust's thread.
        @Volatile
        private var running = false
        private var latest: Notice? = null

        // Started, and onStartCommand has not run yet; both are set on the main thread.
        private var startPending = false
        private var stopOnceStarted = false
        private var wakeLock: PowerManager.WakeLock? = null
        private var wakeLockRenewed = 0L

        // The battery log's account of the wake lock: when it was taken (elapsed realtime, 0 when
        // not held) and how long it was held before. Read from Rust's thread.
        @Volatile private var wakeHeldSince = 0L
        @Volatile private var wakeHeldBefore = 0L
        private val main = Handler(Looper.getMainLooper())
        private var releasePending = false
        private val releaseIdle = Runnable {
            releasePending = false
            releaseWakeLock()
        }

        /** How long the wake lock was held since the app started, in milliseconds. */
        fun wakeLockMillis(): Long {
            val since = wakeHeldSince
            if (since == 0L) return wakeHeldBefore
            val end = minOf(SystemClock.elapsedRealtime(), wakeLockRenewed + WAKE_LOCK_FOR)
            return wakeHeldBefore + (end - since).coerceAtLeast(0)
        }

        private fun releaseWakeLock() {
            main.removeCallbacks(releaseIdle)
            releasePending = false
            wakeLock?.let { if (it.isHeld) it.release() }
            noteReleased()
        }

        private fun noteReleased() {
            val since = wakeHeldSince
            if (since > 0) {
                // Not past the time it runs out on its own, had that come first.
                val end = minOf(SystemClock.elapsedRealtime(), wakeLockRenewed + WAKE_LOCK_FOR)
                wakeHeldBefore += (end - since).coerceAtLeast(0)
                wakeHeldSince = 0
            }
        }

        /**
         * Whether the service runs in the foreground now. Android may have refused the start
         * (the app was in the background), so Rust asks and starts it again when it can.
         */
        fun isRunning(): Boolean = running

        /**
         * Whether Android keeps this process once its screen is gone (GlideSend swiped out of
         * Recents): it does for a foreground service, which this is from Android 8 on, also one
         * about to start. Asked on the main thread.
         */
        fun outlivesScreen(): Boolean =
            Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && (running || startPending) && !stopOnceStarted

        /** Exit, as the button under the notification does it. */
        fun exitFrom(context: Context) {
            context.startService(Intent(context, TransferForegroundService::class.java).setAction(ACTION_EXIT))
        }

        private fun acquireWakeLock(context: Context) {
            if (wakeLock?.isHeld == true) return
            // It ran out on its own (WAKE_LOCK_FOR) since it was last taken.
            if (wakeHeldSince > 0) {
                wakeHeldBefore += (wakeLockRenewed + WAKE_LOCK_FOR - wakeHeldSince).coerceAtLeast(0)
                wakeHeldSince = 0
            }
            val pm = context.applicationContext.getSystemService(Context.POWER_SERVICE) as PowerManager
            wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "GlideSend::ActiveTransfer")
                .apply {
                    setReferenceCounted(false)
                    acquire(WAKE_LOCK_FOR)
                }
            wakeLockRenewed = SystemClock.elapsedRealtime()
            wakeHeldSince = wakeLockRenewed
        }

        fun startForTransfer(context: Context) {
            val intent = Intent(context, TransferForegroundService::class.java)
            stopOnceStarted = false
            try {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    context.startForegroundService(intent)
                } else {
                    context.startService(intent)
                }
                startPending = true
            } catch (e: Exception) {
                // ForegroundServiceStartNotAllowedException or IllegalStateException.
                Log.w(TAG, "Could not start the transfer service", e)
            }
        }

        /**
         * Stops the service. One whose start is still on its way stops itself once it has shown
         * its notification: Android closes an app that stops a service it started with
         * `startForegroundService` before that ("did not then call startForeground").
         */
        fun stopForTransfer(context: Context) {
            if (startPending) {
                stopOnceStarted = true
                return
            }
            try {
                context.stopService(Intent(context, TransferForegroundService::class.java))
            } catch (e: Exception) {
                Log.w(TAG, "Could not stop the transfer service", e)
            }
        }

        /**
         * Shows `notice` in the running service's notification. Without a running service it is
         * only kept for the next start: posting it would leave a notification nothing removes.
         */
        fun update(context: Context, notice: Notice) {
            latest = notice
            if (!running) return
            // Held while bytes move, and renewed once a minute so that a transfer longer than the
            // wake lock's time keeps it (acquiring again restarts its time). Once the bytes stop,
            // a timer lets it go a minute later, unless they move again first: updates stop
            // coming when nothing changes, so the release must not wait for one. Waiting for the
            // next transfer holds none.
            val now = SystemClock.elapsedRealtime()
            if (notice.moving) {
                main.removeCallbacks(releaseIdle)
                releasePending = false
                if (wakeLock?.isHeld != true) {
                    acquireWakeLock(context)
                } else if (now - wakeLockRenewed > 60_000L) {
                    wakeLock?.acquire(WAKE_LOCK_FOR)
                    wakeLockRenewed = now
                }
            } else if (wakeLock?.isHeld == true && !releasePending) {
                releasePending = true
                main.postDelayed(releaseIdle, IDLE_RELEASE)
            }
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
            try {
                val nm = context.getSystemService(NotificationManager::class.java)
                nm.notify(NOTIFICATION_ID, buildNotification(context, notice))
            } catch (e: Exception) {
                Log.w(TAG, "Could not update the transfer notification", e)
            }
        }

        // Called only on Android 8+ (channels): both callers check the version first.
        @android.annotation.TargetApi(Build.VERSION_CODES.O)
        private fun buildNotification(context: Context, notice: Notice?): Notification {
            val nm = context.getSystemService(NotificationManager::class.java)
            nm.createNotificationChannel(
                NotificationChannel(CHANNEL_ID, "GlideSend", NotificationManager.IMPORTANCE_LOW),
            )
            val builder = Notification.Builder(context, CHANNEL_ID)
                .setSmallIcon(
                    when {
                        notice == null || !notice.moving -> R.drawable.ic_stat_glidesend
                        notice.sending -> android.R.drawable.stat_sys_upload
                        else -> android.R.drawable.stat_sys_download
                    },
                )
                .setContentTitle(notice?.title ?: "GlideSend")
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setShowWhen(false)
                .setCategory(Notification.CATEGORY_PROGRESS)
            val tap = if (!notice?.chat.isNullOrEmpty()) {
                Notifier.openChatIntent(context, NOTIFICATION_ID, notice!!.chat)
            } else {
                openAppIntent(context)
            }
            tap?.let { builder.setContentIntent(it) }
            if (notice != null) {
                builder.setContentText(notice.text)
                if (notice.details.isNotEmpty()) {
                    builder.setStyle(Notification.BigTextStyle().bigText(notice.details))
                }
                when {
                    notice.permille >= 0 -> builder.setProgress(1000, notice.permille.coerceAtMost(1000), false)
                    notice.permille == -1 -> builder.setProgress(0, 0, true)
                }
                if (notice.turnOff.isNotEmpty()) {
                    builder.addAction(button(context, notice.turnOff, ACTION_TURN_OFF_RECEIVE, 1))
                }
                if (notice.exit.isNotEmpty()) {
                    builder.addAction(button(context, notice.exit, ACTION_EXIT, 2))
                }
            }
            return builder.build()
        }

        /** A button under the notification that sends `action` to this service. */
        @android.annotation.TargetApi(Build.VERSION_CODES.O)
        private fun button(context: Context, label: String, action: String, request: Int): Notification.Action {
            val intent = Intent(context, TransferForegroundService::class.java).setAction(action)
            val pending = PendingIntent.getService(
                context,
                request,
                intent,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
            return Notification.Action.Builder(
                Icon.createWithResource(context, R.drawable.ic_stat_glidesend),
                label,
                pending,
            ).build()
        }

        private fun openAppIntent(context: Context): PendingIntent? {
            val launch = context.packageManager.getLaunchIntentForPackage(context.packageName) ?: return null
            launch.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
            return PendingIntent.getActivity(
                context,
                0,
                launch,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
        }
    }
}
