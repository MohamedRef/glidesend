package dev.glidesend.app

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.media.MediaScannerConnection
import android.net.Uri
import android.util.Log
import android.webkit.MimeTypeMap
import android.widget.Toast
import java.io.File
import java.util.concurrent.Executors

/**
 * Opens one received photo, video, song or document in the app the user has for it. Other apps
 * get it to read only: through the folder the user picked for received files, or through the
 * system's media index. Its folder opens when that does not work.
 */
object FileOpener {
    private const val TAG = "GlideSendFile"
    private val worker = Executors.newSingleThreadExecutor()

    fun open(activity: Activity, path: String, chooserTitle: String, goneMessage: String, failureMessage: String) {
        worker.execute {
            val mime = MimeTypeMap.getSingleton()
                .getMimeTypeFromExtension(File(path).extension.lowercase()) ?: "*/*"
            val document = try {
                SaveFolder.documentAt(activity, path)
            } catch (e: Exception) {
                Log.w(TAG, "no document for the file", e)
                null
            }
            when {
                document != null -> show(activity, document, mime, path, chooserTitle, failureMessage)
                !File(path).isFile -> activity.runOnUiThread {
                    Toast.makeText(activity, goneMessage, Toast.LENGTH_LONG).show()
                }
                else -> MediaScannerConnection.scanFile(
                    activity.applicationContext, arrayOf(path), arrayOf(mime),
                ) { _, uri -> show(activity, uri, mime, path, chooserTitle, failureMessage) }
            }
        }
    }

    private fun show(
        activity: Activity,
        uri: Uri?,
        mime: String,
        path: String,
        chooserTitle: String,
        failureMessage: String,
    ) = activity.runOnUiThread {
        val view = uri?.let {
            Intent(Intent.ACTION_VIEW).setDataAndType(it, mime).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        val opened = try {
            if (view != null) activity.startActivity(view)
            view != null
        } catch (e: ActivityNotFoundException) {
            Log.w(TAG, "no app for $mime", e)
            false
        } catch (e: SecurityException) {
            Log.w(TAG, "not allowed to hand out the file", e)
            false
        }
        if (!opened) {
            FolderOpener.open(activity, File(path).parent ?: path, chooserTitle, failureMessage)
        }
    }
}
