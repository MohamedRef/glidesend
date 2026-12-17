package dev.glidesend.app

import android.app.PendingIntent
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import android.util.Log

/**
 * The Receive tile in Quick Settings: lit while GlideSend is receiving.
 *
 * - Lit, a tap turns Receive off where it is, as "Turn off Receive" under the notification does.
 * - Dark, a tap opens GlideSend with Receive on: Android lets the app keep receiving in the
 *   background (its foreground service) only when that starts with the app on screen.
 */
class ReceiveTile : TileService() {
    override fun onStartListening() {
        super.onStartListening()
        show()
    }

    override fun onClick() {
        super.onClick()
        if (receivingNow == true) {
            if (Notifier.turnOffReceive()) {
                receivingNow = false
                show()
            }
            return
        }
        if (isLocked) unlockAndRun { openWithReceiveOn() } else openWithReceiveOn()
    }

    private fun openWithReceiveOn() {
        val launch = packageManager.getLaunchIntentForPackage(packageName) ?: return
        val open = Intent(ACTION_RECEIVE_ON)
            .setComponent(launch.component)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        try {
            if (Build.VERSION.SDK_INT >= 34) {
                startActivityAndCollapse(
                    PendingIntent.getActivity(this, 0, open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT),
                )
            } else {
                @Suppress("DEPRECATION")
                startActivityAndCollapse(open)
            }
        } catch (e: RuntimeException) {
            Log.w("GlideSend", "Could not open GlideSend from the Receive tile", e)
        }
    }

    private fun show() {
        val tile = qsTile ?: return
        tile.state = if (receivingNow == true) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            tile.subtitle = getString(R.string.app_name)
        }
        tile.updateTile()
    }

    companion object {
        /** Opens GlideSend and turns Receive on (MainActivity hands it to Rust). */
        private const val ACTION_RECEIVE_ON = "dev.glidesend.app.action.RECEIVE_ON"

        /** Whether this process is receiving now; null until the app has started in it. */
        @Volatile private var receivingNow: Boolean? = null

        /** Receive was turned on or off (Rust, through MainActivity.setGlideSendReceiving). */
        fun noteReceiving(context: Context, on: Boolean) {
            if (receivingNow == on) return
            receivingNow = on
            try {
                requestListeningState(context, ComponentName(context, ReceiveTile::class.java))
            } catch (e: RuntimeException) {
                // No tile added, or the system's Quick Settings are not up.
            }
        }

        /** A tap on the dark tile opened the app: Rust turns Receive on. */
        fun turnOnFrom(intent: Intent?) {
            if (intent?.action != ACTION_RECEIVE_ON) return
            intent.action = Intent.ACTION_MAIN
            try {
                nativeTurnOnReceive()
            } catch (e: UnsatisfiedLinkError) {
                Log.w("GlideSend", "Could not turn Receive on from the tile", e)
            }
        }

        @JvmStatic
        external fun nativeTurnOnReceive()
    }
}
