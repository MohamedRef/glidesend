package dev.glidesend.app

import android.app.Activity
import android.app.DownloadManager
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Environment
import android.provider.DocumentsContract
import android.util.Log
import android.widget.Toast
import java.io.File

/**
 * Opens a folder of received files in a file manager.
 *
 * File managers register for folders in different ways: the system Files app takes the
 * document type `vnd.android.document/directory`, MiXplorer and others take `resource/folder`.
 * The folder is offered both ways with the same document URI, one entry per app. With one app
 * it opens directly; with several the user picks one. Without any, the system's Downloads view
 * is the fallback.
 */
object FolderOpener {
    private const val TAG = "GlideSendFolder"
    private const val EXTERNAL_STORAGE_DOCUMENTS = "com.android.externalstorage.documents"
    private val FOLDER_TYPES = listOf(DocumentsContract.Document.MIME_TYPE_DIR, "resource/folder")

    fun open(activity: Activity, path: String, chooserTitle: String, failureMessage: String) {
        val targets = folderUri(path)?.let { appsThatOpen(activity, it) }.orEmpty()
        val opened = when (targets.size) {
            0 -> false
            1 -> start(activity, targets[0])
            else -> start(
                activity,
                Intent.createChooser(targets[0], chooserTitle)
                    .putExtra(Intent.EXTRA_INITIAL_INTENTS, targets.drop(1).toTypedArray()),
            )
        }
        if (!opened && !start(activity, Intent(DownloadManager.ACTION_VIEW_DOWNLOADS))) {
            Toast.makeText(activity, failureMessage, Toast.LENGTH_LONG).show()
        }
    }

    /** One explicit intent per app that opens `uri` as a folder, in the order of FOLDER_TYPES. */
    private fun appsThatOpen(activity: Activity, uri: android.net.Uri): List<Intent> {
        val pm = activity.packageManager
        val byPackage = LinkedHashMap<String, Intent>()
        for (type in FOLDER_TYPES) {
            val intent = Intent(Intent.ACTION_VIEW).setDataAndType(uri, type)
            val handlers = if (Build.VERSION.SDK_INT >= 33) {
                pm.queryIntentActivities(intent, PackageManager.ResolveInfoFlags.of(PackageManager.MATCH_DEFAULT_ONLY.toLong()))
            } else {
                @Suppress("DEPRECATION")
                pm.queryIntentActivities(intent, PackageManager.MATCH_DEFAULT_ONLY)
            }
            for (info in handlers) {
                val app = info.activityInfo ?: continue
                if (app.packageName == activity.packageName || app.packageName in byPackage) continue
                byPackage[app.packageName] = Intent(intent).setClassName(app.packageName, app.name)
            }
        }
        return byPackage.values.toList()
    }

    private fun start(activity: Activity, intent: Intent): Boolean = try {
        activity.startActivity(intent)
        true
    } catch (e: ActivityNotFoundException) {
        Log.w(TAG, "no app for ${intent.action}", e)
        false
    } catch (e: SecurityException) {
        Log.w(TAG, "not allowed to open ${intent.data}", e)
        false
    }

    /**
     * The document URI of `path` on the device's storage or an SD card / USB drive
     * ("/storage/1A2B-3C4D/..."), or null when it lies elsewhere.
     */
    private fun folderUri(path: String): android.net.Uri? {
        @Suppress("DEPRECATION")
        val primary = Environment.getExternalStorageDirectory().absolutePath
        val folder = File(path).absolutePath
        val (volume, root) = when {
            folder == primary || folder.startsWith("$primary/") -> "primary" to primary
            else -> {
                val id = folder.removePrefix("/storage/").substringBefore('/')
                if (!folder.startsWith("/storage/") || id.isEmpty() || id == "emulated" || id == "self") return null
                id to "/storage/$id"
            }
        }
        val relative = folder.removePrefix(root).trimStart('/')
        return DocumentsContract.buildDocumentUri(EXTERNAL_STORAGE_DOCUMENTS, "$volume:$relative")
    }
}
