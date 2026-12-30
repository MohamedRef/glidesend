package dev.glidesend.app

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.ParcelFileDescriptor
import android.provider.OpenableColumns
import android.util.Log
import java.io.File
import java.io.FileOutputStream
import java.util.UUID

/**
 * Keeps the files GlideSend sends open to it where they were picked, so that one can still be
 * forwarded after the app started again: Android keeps a picked item open to an app only until
 * then, unless the app asks to keep it.
 *
 * Android keeps at most 512 such items for an app (128 before Android 11) and lets go of the
 * oldest past that, the save folder among them. So GlideSend keeps only the latest [MAX_ITEMS]
 * files and folders it sent, and lets go of older ones itself, but never of a folder it also
 * saves into.
 */
object KeptFiles {
    private const val TAG = "GlideSend"
    private const val PREFS = "glidesend_kept_files"
    private const val KEY = "files"
    private val MAX_ITEMS = if (Build.VERSION.SDK_INT >= 30) 200 else 80

    /**
     * Asks Android to keep `uri` open to the app: "" when it does, else why not (for the log).
     */
    @Synchronized
    fun keep(context: Context, uri: Uri): String {
        try {
            context.contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
        } catch (e: Exception) {
            Log.w(TAG, "Could not keep a picked item open", e)
            return "${e.javaClass.simpleName}: ${e.message.orEmpty().take(200)} (${uri.authority})"
        }
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val kept = prefs.getString(KEY, "").orEmpty().split('\n').filter { it.isNotEmpty() }.toMutableList()
        val item = uri.toString()
        kept.remove(item)
        kept.add(item)
        while (kept.size > MAX_ITEMS) {
            release(context, kept.removeAt(0))
        }
        prefs.edit().putString(KEY, kept.joinToString("\n")).apply()
        return ""
    }

    private fun release(context: Context, item: String) {
        try {
            val uri = Uri.parse(item)
            // Also a folder files are saved in: that access goes with it (SaveFolder.keepOnly).
            if (context.contentResolver.persistedUriPermissions.any { it.uri == uri && it.isWritePermission }) return
            context.contentResolver.releasePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
        } catch (e: Exception) {
            // Already let go of, or gone with its file.
        }
    }

    /** "yes" while the kept item `item` is still there and open to the app, else "no". */
    fun here(context: Context, item: String): String {
        return try {
            context.contentResolver.query(Uri.parse(item), arrayOf(OpenableColumns.SIZE), null, null, null)
                ?.use { if (it.moveToFirst()) "yes" else "no" } ?: "no"
        } catch (e: Exception) {
            "no"
        }
    }

    /**
     * Opens the kept item `item` again: "<descriptor>\t<size>\t<type>", the descriptor detached
     * for Rust to own; "" where it is gone or no longer open to the app.
     */
    fun open(context: Context, item: String): String {
        return try {
            val uri = Uri.parse(item)
            val resolver = context.contentResolver
            val mime = resolver.getType(uri) ?: "application/octet-stream"
            var pfd = resolver.openFileDescriptor(uri, "r") ?: return ""
            var size = pfd.statSize
            if (size < 0L) {
                // A provider that only streams: copied to a cache file that is unlinked at once,
                // as when it was picked.
                pfd = pfd.use { pipe ->
                    val staged = File(context.cacheDir, "pipe_${UUID.randomUUID()}.tmp")
                    ParcelFileDescriptor.AutoCloseInputStream(pipe).use { input ->
                        FileOutputStream(staged).use { output -> input.copyTo(output, 128 * 1024) }
                    }
                    size = staged.length()
                    val reopened = ParcelFileDescriptor.open(staged, ParcelFileDescriptor.MODE_READ_ONLY)
                    staged.delete()
                    reopened
                }
            }
            "${pfd.detachFd()}\t$size\t$mime"
        } catch (e: Exception) {
            Log.w(TAG, "Could not open a kept item again", e)
            ""
        }
    }
}
