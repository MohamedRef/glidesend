package dev.glidesend.app

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.util.Log
import androidx.core.content.FileProvider
import java.io.File

/**
 * Puts a text too long for Android's clipboard (which carries a text in one message to the
 * system, about 1 MB) there as a link to a file holding it. An app pasting text reads the file
 * through the link (`ClipData.Item.coerceToText`); the clipboard lets the app that pastes read
 * it. The file is in the cache under clip/, which the FileProvider shares.
 */
object ClipText {
    private const val TAG = "GlideSendClip"

    fun copyAsFile(activity: Activity, text: String): String = try {
        val dir = File(activity.cacheDir, "clip").apply { mkdirs() }
        // Only the text on the clipboard now is kept.
        dir.listFiles()?.forEach { it.delete() }
        val file = File(dir, "text-${System.currentTimeMillis()}.txt")
        file.writeText(text)
        val uri = FileProvider.getUriForFile(activity, "${activity.packageName}.files", file)
        val clip = ClipData.newUri(activity.contentResolver, "GlideSend", uri)
        val clipboard = activity.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        clipboard.setPrimaryClip(clip)
        "ok"
    } catch (e: Exception) {
        Log.w(TAG, "could not put the text on the clipboard", e)
        "error"
    }
}
