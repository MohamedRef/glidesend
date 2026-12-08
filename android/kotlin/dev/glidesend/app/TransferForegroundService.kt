package dev.glidesend.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.util.Log

/**
 * Runs while a transfer is active, and all the time Receive is on: without a service of its own
 * Android freezes GlideSend in the background within seconds, and a frozen app takes no
 * connections. Stopped by Rust once neither holds. Implements `onTimeout` for Android 15 `dataSync`
 * limits. The wake lock is held only while bytes move, so staying ready costs no battery.
 *
 * Its notification shows the transfer: Rust sends what to show about once a second (title,
 * one line, the expanded details and the progress), see [update].
 *
 * Android may refuse a foreground service (Android 12+ when the app is in the background, or once
 * the `dataSync` time is used up). Every such refusal is caught: the transfer itself keeps going,
 * only the background guarantee is lost, and the app never closes because of it.
 */
class TransferForegroundService : Service() {

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        try {
            startAsForeground()
        } catch (e: Exception) {
            Log.w(TAG, "Could not start the transfer foreground service", e)
            stopSelf(startId)
            return START_NOT_STICKY
        }
        running = true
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

    override fun onTimeout(startId: Int, fgsType: Int) {
        stopSelf(startId)
    }

    override fun onDestroy() {
        running = false
        latest = null
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            stopForeground(STOP_FOREGROUND_REMOVE)
        }
        wakeLock?.let { if (it.isHeld) it.release() }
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
    )

    companion object {
        private const val TAG = "GlideSend"
        private const val NOTIFICATION_ID = 53317
        private const val CHANNEL_ID = "glidesend_active_transfer"

        /** How long the wake lock holds without news; renewed while bytes move ([update]). */
        private const val WAKE_LOCK_FOR = 30 * 60 * 1000L

        // Set on the main thread (the service's callbacks and [update] run there); [isRunning]
        // reads it from Rust's thread.
        @Volatile
        private var running = false
        private var latest: Notice? = null
        private var wakeLock: PowerManager.WakeLock? = null
        private var wakeLockRenewed = 0L

        /**
         * Whether the service runs in the foreground now. Android may have refused the start
         * (the app was in the background), so Rust asks and starts it again when it can.
         */
        fun isRunning(): Boolean = running

        private fun acquireWakeLock(context: Context) {
            if (wakeLock?.isHeld == true) return
            val pm = context.applicationContext.getSystemService(Context.POWER_SERVICE) as PowerManager
            wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "GlideSend::ActiveTransfer")
                .apply {
                    setReferenceCounted(false)
                    acquire(WAKE_LOCK_FOR)
                }
            wakeLockRenewed = System.currentTimeMillis()
        }

        fun startForTransfer(context: Context) {
            val intent = Intent(context, TransferForegroundService::class.java)
            try {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    context.startForegroundService(intent)
                } else {
                    context.startService(intent)
                }
            } catch (e: Exception) {
                // ForegroundServiceStartNotAllowedException or IllegalStateException.
                Log.w(TAG, "Could not start the transfer service", e)
            }
        }

        fun stopForTransfer(context: Context) {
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
            // wake lock's time keeps it (acquiring again restarts its time). Waiting for the next
            // transfer holds none.
            val now = System.currentTimeMillis()
            if (notice.moving) {
                if (wakeLock?.isHeld != true) {
                    acquireWakeLock(context)
                } else if (now - wakeLockRenewed > 60_000L) {
                    wakeLock?.acquire(WAKE_LOCK_FOR)
                    wakeLockRenewed = now
                }
            } else if (wakeLock?.isHeld == true && now - wakeLockRenewed > 60_000L) {
                // A minute without bytes moving: the transfer ended, or waits for an answer.
                wakeLock?.release()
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
            openAppIntent(context)?.let { builder.setContentIntent(it) }
            if (notice != null) {
                builder.setContentText(notice.text)
                if (notice.details.isNotEmpty()) {
                    builder.setStyle(Notification.BigTextStyle().bigText(notice.details))
                }
                when {
                    notice.permille >= 0 -> builder.setProgress(1000, notice.permille.coerceAtMost(1000), false)
                    notice.permille == -1 -> builder.setProgress(0, 0, true)
                }
            }
            return builder.build()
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
