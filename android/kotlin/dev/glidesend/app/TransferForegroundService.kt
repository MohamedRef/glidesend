package dev.glidesend.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.IBinder
import android.os.PowerManager

/**
 * Started ONLY while an incoming or outgoing transfer session is active, and stopped immediately
 * once the transfer completes or cancels. Implements `onTimeout` for Android 15 `dataSync` limits.
 */
class TransferForegroundService : Service() {
    private var wakeLock: PowerManager.WakeLock? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        startAsForeground()
        acquireTransferWakeLock()
        return START_NOT_STICKY
    }

    private fun acquireTransferWakeLock() {
        if (wakeLock?.isHeld == true) return
        val pm = applicationContext.getSystemService(Context.POWER_SERVICE) as PowerManager
        wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "GlideSend::ActiveTransfer")
            .apply {
                setReferenceCounted(false)
                acquire(30 * 60 * 1000L)
            }
    }

    private fun startAsForeground() {
        val channelId = "glidesend_active_transfer"
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val channel = NotificationChannel(
                channelId,
                "GlideSend Active Transfer",
                NotificationManager.IMPORTANCE_LOW
            )
            val nm = getSystemService(NotificationManager::class.java)
            nm.createNotificationChannel(channel)
            val notification = Notification.Builder(this, channelId)
                .setContentTitle("GlideSend Transferring Files")
                .setContentText("Keeping Wi-Fi transfer active in background")
                .setSmallIcon(android.R.drawable.stat_sys_upload)
                .build()
            startForeground(53317, notification)
        }
    }

    override fun onTimeout(startId: Int, fgsType: Int) {
        stopSelf(startId)
    }

    override fun onDestroy() {
        wakeLock?.let { if (it.isHeld) it.release() }
        wakeLock = null
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    companion object {
        fun startForTransfer(context: Context) {
            val intent = Intent(context, TransferForegroundService::class.java)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                context.startForegroundService(intent)
            } else {
                context.startService(intent)
            }
        }

        fun stopForTransfer(context: Context) {
            context.stopService(Intent(context, TransferForegroundService::class.java))
        }
    }
}
