package dev.glidesend.app

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.Context
import android.os.Build
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * Crashes for the diagnostic log (diag.rs). Rust's own panics are written by Rust; what only
 * the Java side sees is written here: an exception nothing caught, and the reasons Android kept
 * for the app's earlier ends (Android 11 and later), native crashes and "not responding" included.
 */
object CrashNote {
    private const val LOG_FILE = "diagnostic-log.txt"
    private const val CRASH_MARK = "crashed.txt"

    @Volatile private var installed = false

    /** From now on an exception nothing caught is written to the log before the app ends. */
    fun install(context: Context) {
        if (installed) return
        installed = true
        val dir = File(context.filesDir, "glidesend")
        val earlier = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { thread, error ->
            try {
                val trace = error.stackTraceToString().trim().replace("\r", "").replace("\n", " | ")
                val line = "${stamp()} E app: Java crash in thread ${thread.name}: $trace"
                dir.mkdirs()
                File(dir, LOG_FILE).appendText(line + "\n")
                File(dir, CRASH_MARK).writeText(line)
            } catch (_: Throwable) {
                // The app ends either way; the log is a help, not a need.
            }
            earlier?.uncaughtException(thread, error)
        }
    }

    /**
     * The app's ends that Android kept, newer than `since` (milliseconds since 1970), oldest
     * first: one line each, "time|reason|process|description". Empty before Android 11.
     */
    fun earlierExits(context: Context, since: Long): String {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return ""
        val manager = context.getSystemService(ActivityManager::class.java) ?: return ""
        val exits = try {
            manager.getHistoricalProcessExitReasons(null, 0, 16)
        } catch (_: Exception) {
            return ""
        }
        return exits.filter { it.timestamp > since }.sortedBy { it.timestamp }.joinToString("\n") { exit ->
            val what = (exit.description ?: "").replace('\n', ' ').replace('|', '/')
            "${exit.timestamp}|${reason(exit.reason)}|${exit.processName}|$what"
        }
    }

    private fun reason(code: Int): String = when (code) {
        ApplicationExitInfo.REASON_CRASH -> "crash"
        ApplicationExitInfo.REASON_CRASH_NATIVE -> "native-crash"
        ApplicationExitInfo.REASON_ANR -> "not-responding"
        ApplicationExitInfo.REASON_LOW_MEMORY -> "low-memory"
        ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE -> "too-much-use"
        ApplicationExitInfo.REASON_INITIALIZATION_FAILURE -> "start-failed"
        ApplicationExitInfo.REASON_EXIT_SELF -> "exit"
        ApplicationExitInfo.REASON_SIGNALED -> "signal"
        ApplicationExitInfo.REASON_USER_REQUESTED -> "user"
        ApplicationExitInfo.REASON_USER_STOPPED -> "user-stopped"
        ApplicationExitInfo.REASON_PERMISSION_CHANGE -> "permission-change"
        ApplicationExitInfo.REASON_DEPENDENCY_DIED -> "dependency"
        ApplicationExitInfo.REASON_OTHER -> "other"
        else -> "reason-$code"
    }

    /** As diag.rs writes it: "2026-12-09 23:01:31.123", local time. */
    private fun stamp(): String = SimpleDateFormat("yyyy-MM-dd HH:mm:ss.SSS", Locale.ROOT).format(Date())
}
