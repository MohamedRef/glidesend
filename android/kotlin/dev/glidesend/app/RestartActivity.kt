package dev.glidesend.app

import android.app.Activity
import android.content.ComponentName
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.Process
import android.util.Log
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Opens GlideSend again in a fresh process.
 *
 * tao and wry start the Rust UI once per process, for the first MainActivity. Android can create
 * a second MainActivity while the first still holds the UI: a launch that clears the task (Samsung
 * relaunches an app that way after an update) makes the new one before it destroys the old one.
 * Or the first is gone and the UI runs on without a screen: GlideSend was swiped out of Recents
 * while its service kept it receiving (MainActivity.onDestroy). While that has something under
 * way, [WaitingScreen] holds the restart back.
 * Or Android re-creates the first one, for a change that MainActivity does not handle itself
 * (integers.xml).
 * The second activity cannot show anything, and starting the UI again aborts the process
 * (`ndk_context` asserts no activity is set). So that activity calls [restart] instead: it opens
 * this activity, which runs in its own `:restart` process, and ends its own process. This activity
 * waits until that process is gone, opens MainActivity again with the same intent, and ends too.
 *
 * Not exported: only GlideSend itself can start it, so the intent it forwards is always its own.
 */
class RestartActivity : Activity() {

    private val handler = Handler(Looper.getMainLooper())
    private var waitedMs = 0L

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        relaunchWhenGone(intent.getIntExtra(EXTRA_PID, -1))
    }

    private fun relaunchWhenGone(pid: Int) {
        // A new MainActivity must not be sent to the old process while Android still counts it.
        if (pid > 0 && File("/proc/$pid").exists() && waitedMs < MAX_WAIT_MS) {
            waitedMs += STEP_MS
            handler.postDelayed({ relaunchWhenGone(pid) }, STEP_MS)
            return
        }
        val next = forwardedIntent()
        if (next != null) {
            startWithAccess(this, next)
        }
        finish()
        Process.killProcess(Process.myPid())
    }

    private fun forwardedIntent(): Intent? {
        val next = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            intent.getParcelableExtra(EXTRA_INTENT, Intent::class.java)
        } else {
            @Suppress("DEPRECATION")
            intent.getParcelableExtra(EXTRA_INTENT)
        }
        val target = intent.getStringExtra(EXTRA_ACTIVITY) ?: return null
        // Always this app's own activity, whatever the forwarded intent named.
        return next?.setComponent(ComponentName(packageName, target))
            ?.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
    }

    companion object {
        private const val EXTRA_PID = "dev.glidesend.app.restart.PID"
        private const val EXTRA_INTENT = "dev.glidesend.app.restart.INTENT"
        private const val EXTRA_ACTIVITY = "dev.glidesend.app.restart.ACTIVITY"
        private const val STEP_MS = 20L
        private const val MAX_WAIT_MS = 2000L

        private val uiClaimed = AtomicBoolean(false)

        /** True only for the first MainActivity in this process, the one the Rust UI belongs to. */
        @JvmStatic
        fun claimUi(): Boolean = uiClaimed.compareAndSet(false, true)

        /** Starts [intent], without the shared files it carries if this app may not pass them on. */
        private fun startWithAccess(activity: Activity, intent: Intent) {
            try {
                activity.startActivity(intent)
            } catch (e: SecurityException) {
                Log.w("GlideSend", "The shared files do not go along", e)
                intent.clipData = null
                val access = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
                intent.flags = intent.flags and access.inv()
                activity.startActivity(intent)
            }
        }

        /** Opens [activity] again in a fresh process and ends this one: it does not return.
         *  Called from `onCreate` before `super.onCreate`, which would start the Rust UI. */
        @JvmStatic
        fun restart(activity: Activity) {
            val restart = Intent(activity, RestartActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION)
                .putExtra(EXTRA_PID, Process.myPid())
                .putExtra(EXTRA_ACTIVITY, activity.javaClass.name)
                .putExtra(EXTRA_INTENT, Intent(activity.intent))
            // Files shared to GlideSend are open to the activity they were shared to, which ends
            // here: this one holds the access meanwhile.
            activity.intent.clipData?.let {
                restart.clipData = it
                restart.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            startWithAccess(activity, restart)
            // SIGKILL to this process: it ends here, before onCreate returns.
            Process.killProcess(Process.myPid())
        }
    }
}
