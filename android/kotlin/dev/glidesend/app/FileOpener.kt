package dev.glidesend.app

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.media.MediaScannerConnection
import android.net.Uri
import android.util.Log
import android.webkit.MimeTypeMap
import android.widget.Toast
import androidx.core.content.FileProvider
import java.io.File
import java.util.concurrent.Executors

/**
 * Opens one file of a chat in the app the user has for it. Other apps get it to read only:
 * - a received file through the folder the user picked for received files, or through the
 *   system's media index;
 * - a sent one through the item kept open to the app where it was picked (`content://…`);
 * - GlideSend's own copies (pasted pictures, voice messages, opened.rs) through its FileProvider.
 *
 * The folder of a received file opens when no app opens the file. Android asks the user before it
 * installs an APK opened here.
 */
object FileOpener {
    private const val TAG = "GlideSendFile"
    private const val ANY = "*/*"
    private const val TEXT = "text/plain"

    /** Written as text, whatever type Android gives them; most text apps take only text/plain. */
    private val TEXT_ENDINGS = setOf(
        "md", "markdown", "log", "json", "xml", "yaml", "yml", "toml", "ini", "conf", "csv", "tsv",
        "srt", "vtt", "tex",
    )
    private val worker = Executors.newSingleThreadExecutor()

    fun open(
        activity: Activity,
        path: String,
        name: String,
        chooserTitle: String,
        goneMessage: String,
        failureMessage: String,
    ) {
        worker.execute {
            val ending = name.substringAfterLast('.', "").lowercase()
            val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ending)
            if (path.startsWith("content://")) {
                val item = Uri.parse(path)
                if (KeptFiles.here(activity, path) != "yes") {
                    say(activity, goneMessage)
                } else {
                    val type = mime ?: typeOf(activity, item)
                    show(activity, item, types(type, ending, last = ANY)) { say(activity, failureMessage) }
                }
                return@execute
            }
            val openFolder = {
                FolderOpener.open(activity, File(path).parent ?: path, chooserTitle, failureMessage)
            }
            val document = try {
                SaveFolder.documentAt(activity, path)
            } catch (e: Exception) {
                Log.w(TAG, "no document for the file", e)
                null
            }
            when {
                document != null -> show(activity, document, types(mime, ending), openFolder)
                !File(path).isFile -> say(activity, goneMessage)
                path.startsWith("${activity.filesDir.absolutePath}/") -> {
                    val own = try {
                        FileProvider.getUriForFile(activity, "${activity.packageName}.files", File(path))
                    } catch (e: IllegalArgumentException) {
                        Log.w(TAG, "not in a shared folder", e)
                        null
                    }
                    show(activity, own, types(mime, ending, last = ANY)) { say(activity, failureMessage) }
                }
                else -> MediaScannerConnection.scanFile(
                    activity.applicationContext, arrayOf(path), arrayOf(mime ?: ANY),
                ) { _, uri -> show(activity, uri, types(mime, ending), openFolder) }
            }
        }
    }

    private fun typeOf(activity: Activity, item: Uri): String? = try {
        activity.contentResolver.getType(item)
    } catch (e: Exception) {
        null
    }

    /** The types to offer a file as, one after the other until an app takes it. */
    private fun types(mime: String?, ending: String, last: String? = null): List<String> {
        val text = ending in TEXT_ENDINGS || mime?.startsWith("text/") == true
        return listOfNotNull(mime ?: ANY.takeIf { !text }, TEXT.takeIf { text }, last).distinct()
    }

    private fun say(activity: Activity, message: String) = activity.runOnUiThread {
        Toast.makeText(activity, message, Toast.LENGTH_LONG).show()
    }

    private fun show(activity: Activity, uri: Uri?, types: List<String>, otherwise: () -> Unit) =
        activity.runOnUiThread {
            if (uri == null || types.none { start(activity, uri, it) }) otherwise()
        }

    private fun start(activity: Activity, uri: Uri, mime: String): Boolean = try {
        activity.startActivity(
            Intent(Intent.ACTION_VIEW).setDataAndType(uri, mime).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION),
        )
        true
    } catch (e: ActivityNotFoundException) {
        Log.w(TAG, "no app for $mime", e)
        false
    } catch (e: SecurityException) {
        Log.w(TAG, "not allowed to hand out the file", e)
        false
    }
}
