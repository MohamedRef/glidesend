package dev.glidesend.app

import android.app.Activity
import android.content.ClipData
import android.content.Intent
import android.util.Log
import androidx.core.content.FileProvider
import java.io.File
import java.io.IOException

/**
 * Gives GlideSend itself to a phone that does not have it: the system share sheet (Quick Share,
 * Bluetooth, a chat app, ...) with this app's own APK.
 *
 * The installed APK (`applicationInfo.sourceDir`) is copied to `cache/app/` under the name Rust
 * picks ("GlideSend_0.5.0+2.apk"), and handed out through the FileProvider declared by
 * scripts/patch_android_project.py, which serves only that folder. The copy runs off the UI
 * thread; Rust polls [answer] for how it went.
 */
object AppSharer {
    private const val TAG = "GlideSendAppSharer"
    private const val APK_TYPE = "application/vnd.android.package-archive"

    /** "" (not asked), "copying", "shown", or "failed: <why>". */
    @Volatile
    var answer = ""
        private set

    @Synchronized
    fun share(activity: Activity, fileName: String, chooserTitle: String) {
        // One at a time: a second copy would write the same file under the first.
        if (answer == "copying") return
        answer = "copying"
        Thread({
            try {
                val apk = copyOwnApk(activity, fileName)
                val uri = FileProvider.getUriForFile(activity, "${activity.packageName}.files", apk)
                val send = Intent(Intent.ACTION_SEND)
                    .setType(APK_TYPE)
                    .putExtra(Intent.EXTRA_STREAM, uri)
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                // The share sheet reads the name and size for its preview through ClipData.
                send.clipData = ClipData.newRawUri(apk.name, uri)
                activity.runOnUiThread {
                    answer = try {
                        activity.startActivity(Intent.createChooser(send, chooserTitle))
                        "shown"
                    } catch (e: Exception) {
                        Log.w(TAG, "No share sheet", e)
                        "failed: ${e.javaClass.simpleName}"
                    }
                }
            } catch (e: Exception) {
                Log.w(TAG, "Could not share the app", e)
                answer = "failed: ${e.javaClass.simpleName}"
            }
        }, "glidesend-share-app").start()
    }

    private fun copyOwnApk(activity: Activity, fileName: String): File {
        if (fileName.isEmpty() || File(fileName).name != fileName || !fileName.endsWith(".apk")) {
            throw IOException("bad file name")
        }
        val info = activity.applicationInfo
        // An app installed in parts (Play's split APKs) cannot be given as one file.
        if (!info.splitSourceDirs.isNullOrEmpty()) throw IOException("installed in parts")
        val source = File(info.sourceDir)
        val dir = File(activity.cacheDir, "app")
        if (!dir.isDirectory && !dir.mkdirs()) throw IOException("no cache folder")
        // Only the copy of this build stays.
        dir.listFiles()?.forEach { if (it.name != fileName) it.delete() }
        val target = File(dir, fileName)
        if (target.length() == source.length() && target.lastModified() >= source.lastModified()) {
            return target
        }
        val partial = File(dir, "$fileName.part")
        source.inputStream().use { input ->
            partial.outputStream().use { output -> input.copyTo(output, 1 shl 16) }
        }
        if (!partial.renameTo(target)) throw IOException("rename failed")
        return target
    }

    /**
     * Settings › Diagnostics › Share (Rust, diag.rs): the share sheet with the copy of the log
     * Rust wrote in `files/glidesend/diag/`, the only folder of the app's files the FileProvider
     * serves. Any other path is refused.
     */
    fun shareLog(activity: Activity, path: String, chooserTitle: String) {
        activity.runOnUiThread {
            try {
                val file = File(path)
                val folder = File(activity.filesDir, "glidesend/diag")
                if (!file.isFile || file.parentFile?.canonicalPath != folder.canonicalPath) {
                    throw IOException("not the log's copy")
                }
                val uri = FileProvider.getUriForFile(activity, "${activity.packageName}.files", file)
                val send = Intent(Intent.ACTION_SEND)
                    .setType("text/plain")
                    .putExtra(Intent.EXTRA_STREAM, uri)
                    .putExtra(Intent.EXTRA_SUBJECT, file.name)
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                send.clipData = ClipData.newRawUri(file.name, uri)
                activity.startActivity(Intent.createChooser(send, chooserTitle))
            } catch (e: Exception) {
                Log.w(TAG, "Could not share the log", e)
            }
        }
    }
}
