package dev.glidesend.app

import android.content.Intent
import android.content.pm.ApplicationInfo
import android.graphics.Bitmap
import android.graphics.Canvas
import android.util.Base64
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import android.content.res.Configuration
import android.net.Uri
import android.os.Build
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.util.UUID
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException

/**
 * Zero-Copy Android Media Picker & Share Sheet Bridge for GlideSend.
 *
 * - Runs ContentResolver queries and `openFileDescriptor` on a background executor (`ioExecutor`)
 *   so cloud-backed items (Google Photos / Photo Picker cloud providers) never cause an ANR.
 * - Detects rare non-seekable pipe descriptors (`statSize < 0` or `lseek` `ESPIPE`) and stages
 *   only those items into an unlinked private cache file so Rust's positional `pread` succeeds.
 * - Passes `activity.filesDir` to Rust so the TLS private key stays strictly in private storage.
 */
class ZeroCopyPickerBridge(private val activity: ComponentActivity) {

    private val ioExecutor: ExecutorService = Executors.newSingleThreadExecutor()

    // No item limit is passed: the system Photo Picker refuses (IllegalArgumentException) any
    // limit above MediaStore.getPickImagesMaxLimit(), and the default constructor uses that limit.
    private val pickMultipleMedia: ActivityResultLauncher<PickVisualMediaRequest> =
        activity.registerForActivityResult(
            ActivityResultContracts.PickMultipleVisualMedia()
        ) { uris -> handOffUris(uris, fromPicker = true) }

    // Any file type, through the system document picker (Files, Downloads, Drive, ...).
    private val openDocuments: ActivityResultLauncher<Array<String>> =
        activity.registerForActivityResult(
            ActivityResultContracts.OpenMultipleDocuments()
        ) { uris -> handOffUris(uris, fromPicker = true) }

    // A folder, through the system folder picker. Its files go with their path inside it
    // ("Trip/day 1/a.jpg"), as LocalSend sends folders, so the receiver rebuilds it.
    private val openTree: ActivityResultLauncher<Uri?> =
        activity.registerForActivityResult(ActivityResultContracts.OpenDocumentTree()) { tree ->
            if (tree == null) handOffUris(emptyList(), fromPicker = true) else handOffTree(tree)
        }

    init {
        val privateDir = activity.filesDir.absolutePath
        runOnIo {
            ensureNativeLoaded()
            nativeInitPrivateDir(privateDir)
        }
    }

    fun launchMediaPicker() {
        activity.runOnUiThread {
            try {
                pickMultipleMedia.launch(
                    PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageAndVideo)
                )
            } catch (e: Exception) {
                // No usable Photo Picker on this device: let the document picker show media.
                Log.w(TAG, "Photo Picker failed, falling back to the document picker", e)
                launchDocuments(arrayOf("image/*", "video/*"))
            }
        }
    }

    fun launchFilePicker() {
        activity.runOnUiThread { launchDocuments(arrayOf("*/*")) }
    }

    fun launchFolderPicker() {
        activity.runOnUiThread {
            try {
                openTree.launch(null)
            } catch (e: Exception) {
                Log.w(TAG, "Folder picker failed", e)
            }
        }
    }

    /**
     * The apps with a launcher icon, as JSON for the App button: name, package, the path of
     * the installed APK (readable by every app), its size and a small PNG icon. Split APKs
     * send their base APK, as LocalSend does. GlideSend itself is listed too (as in LocalSend),
     * so it can be sent to another device.
     */
    @Suppress("DEPRECATION")
    fun listInstalledApps(): String {
        val pm = activity.packageManager
        val launcher = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
        val seen = HashSet<String>()
        val apps = JSONArray()
        for (entry in pm.queryIntentActivities(launcher, 0)) {
            val info = entry.activityInfo?.applicationInfo ?: continue
            if (!seen.add(info.packageName)) continue
            val apk = File(info.sourceDir ?: continue)
            if (!apk.canRead()) continue
            val app = JSONObject()
            app.put("label", info.loadLabel(pm).toString())
            app.put("package", info.packageName)
            app.put("path", apk.absolutePath)
            app.put("size", apk.length())
            app.put("system", (info.flags and ApplicationInfo.FLAG_SYSTEM) != 0)
            try {
                app.put("icon", iconPng(info, pm))
            } catch (e: Exception) {
                Log.w(TAG, "No icon for ${info.packageName}", e)
            }
            apps.put(app)
        }
        return apps.toString()
    }

    private fun iconPng(info: ApplicationInfo, pm: android.content.pm.PackageManager): String {
        val size = 96
        val bitmap = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
        val drawable = info.loadIcon(pm)
        drawable.setBounds(0, 0, size, size)
        drawable.draw(Canvas(bitmap))
        val out = ByteArrayOutputStream()
        bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)
        bitmap.recycle()
        return Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP)
    }

    /** Opens every file under `tree` on the IO thread, then reports the batch as done. */
    private fun handOffTree(tree: Uri) {
        runOnIo {
            val walked = Walked()
            try {
                walkTree(tree, walked)
            } catch (e: Exception) {
                Log.w(TAG, "Could not read the folder $tree", e)
                walked.failed++
            }
            try {
                nativeOnBatchDone(true, "", walked.failed, if (walked.cut) MAX_FOLDER_FILES else 0)
            } catch (e: UnsatisfiedLinkError) {
                Log.w(TAG, "Native library missing", e)
            }
        }
    }

    /** How reading a picked folder went. */
    private class Walked {
        var files = 0
        /** Files, and folders, that could not be opened. */
        var failed = 0
        /** It holds more than [MAX_FOLDER_FILES] files: the rest was left out. */
        var cut = false
    }

    private fun walkTree(tree: Uri, walked: Walked) {
        val resolver = activity.contentResolver
        // The picked folder kept open to the app keeps every file in it open too.
        val kept = keep(tree, folder = true)
        val rootId = DocumentsContract.getTreeDocumentId(tree)
        val rootName = queryDisplayName(DocumentsContract.buildDocumentUriUsingTree(tree, rootId))
        val columns = arrayOf(
            DocumentsContract.Document.COLUMN_DOCUMENT_ID,
            DocumentsContract.Document.COLUMN_DISPLAY_NAME,
            DocumentsContract.Document.COLUMN_MIME_TYPE,
        )
        // Folders still to read: (document id, path from the picked folder's name).
        val pending = ArrayDeque<Pair<String, String>>()
        pending.addLast(rootId to safeName(rootName ?: "Folder"))
        while (pending.isNotEmpty() && !walked.cut) {
            val (dirId, dirPath) = pending.removeLast()
            val children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, dirId)
            val listed = try {
                resolver.query(children, columns, null, null, null)
            } catch (e: Exception) {
                Log.w(TAG, "Could not list $dirPath", e)
                null
            }
            if (listed == null) {
                walked.failed++
                continue
            }
            listed.use { cursor ->
                while (cursor.moveToNext()) {
                    val id = cursor.getString(0)
                    val name = cursor.getString(1)
                    if (id == null || name == null) {
                        // A provider row without an id or a name cannot be opened.
                        walked.failed++
                    } else if (cursor.getString(2) == DocumentsContract.Document.MIME_TYPE_DIR) {
                        if (dirPath.count { it == '/' } < MAX_FOLDER_DEPTH) {
                            pending.addLast(id to "$dirPath/${safeName(name)}")
                        } else {
                            walked.failed++
                        }
                    } else if (walked.files >= MAX_FOLDER_FILES) {
                        walked.cut = true
                        break
                    } else {
                        try {
                            val uri = DocumentsContract.buildDocumentUriUsingTree(tree, id)
                            handOffUriZeroCopyWorker(
                                uri,
                                "$dirPath/${safeName(name)}",
                                origin = if (kept) uri.toString() else "",
                            )
                            walked.files++
                        } catch (e: Exception) {
                            Log.w(TAG, "Could not open $name", e)
                            walked.failed++
                        }
                    }
                }
            }
        }
    }

    private fun queryDisplayName(uri: Uri): String? =
        activity.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst() && !c.isNull(0)) c.getString(0) else null
        }

    /** One path part: no separators, and never "." or "..". */
    private fun safeName(name: String): String {
        val cleaned = name.replace('/', '_').replace('\\', '_').trim()
        return if (cleaned.isEmpty() || cleaned == "." || cleaned == "..") "_" else cleaned
    }

    private fun launchDocuments(mimeTypes: Array<String>) {
        try {
            openDocuments.launch(mimeTypes)
        } catch (e: Exception) {
            Log.w(TAG, "Document picker failed", e)
        }
    }

    fun handleIncomingShareIntent(intent: Intent?) {
        if (intent == null) return
        // A device picked in the system share sheet itself (Direct Share, Android 10+): the
        // items go straight to it instead of waiting on the Devices page.
        val target = ShareTargets.peerOf(intent)
        when (intent.action) {
            Intent.ACTION_SEND -> {
                val uri = extractSingleUri(intent)
                if (uri != null) {
                    uri.takeIf(::sharable)?.let { handOffUris(listOf(it), fromPicker = false, target = target) }
                } else {
                    // A text or a link shared from another app: it waits for a device as a message.
                    intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()
                        ?.takeIf { it.isNotBlank() && it.length <= SHARED_TEXT_MAX }
                        ?.let { text ->
                            try {
                                nativeOnSharedText(text, target)
                            } catch (e: UnsatisfiedLinkError) {
                                Log.w(TAG, "Native library missing", e)
                            }
                        }
                }
            }
            Intent.ACTION_SEND_MULTIPLE -> handOffUris(extractMultipleUris(intent).filter(::sharable), fromPicker = false, target = target)
        }
    }

    /**
     * Whether another app may hand this item to GlideSend. GlideSend opens what is shared with
     * its own rights, so a `file://` path into its private folder (its key, its history) or its
     * own FileProvider's items would let any app queue GlideSend's private files to be sent.
     * Apps share through their own `content://` providers.
     */
    private fun sharable(uri: Uri): Boolean =
        uri.scheme == "content" && uri.authority?.startsWith(activity.packageName) != true

    /**
     * Opens every item on the IO thread, then tells Rust the batch is complete, so the files of
     * one pick are sent together. A picker closed without a choice still reports an empty
     * batch, so the chat that opened it stops waiting for it. `target` is the device a share
     * was sent to from the share sheet ("" when none was picked there).
     */
    private fun handOffUris(uris: List<Uri>, fromPicker: Boolean, target: String = "") {
        if (uris.isEmpty() && !fromPicker) return
        runOnIo {
            var failed = 0
            uris.forEach { uri ->
                // One unreadable item (revoked grant, deleted file, cloud error) must not stop
                // the others, and an exception escaping an executor task would close the app.
                try {
                    // A picked item is kept open to the app where Android allows it, so that it
                    // can be forwarded after a restart; one shared from another app cannot be.
                    val kept = fromPicker && keep(uri, folder = false)
                    handOffUriZeroCopyWorker(uri, origin = if (kept) uri.toString() else "")
                } catch (e: Exception) {
                    Log.w(TAG, "Could not open $uri", e)
                    failed++
                }
            }
            try {
                nativeOnBatchDone(fromPicker, target, failed, 0)
            } catch (e: UnsatisfiedLinkError) {
                Log.w(TAG, "Native library missing", e)
            }
        }
    }

    /** [KeptFiles.keep], with why not in the app's log. */
    private fun keep(uri: Uri, folder: Boolean): Boolean {
        val why = KeptFiles.keep(activity, uri, folder)
        if (why.isNotEmpty()) {
            try {
                nativeNote("not kept open to forward later: $why")
            } catch (e: UnsatisfiedLinkError) {
                Log.w(TAG, "Native library missing", e)
            }
        }
        return why.isEmpty()
    }

    private fun runOnIo(task: () -> Unit) {
        try {
            ioExecutor.execute(task)
        } catch (e: RejectedExecutionException) {
            Log.w(TAG, "Bridge already shut down", e)
        }
    }

    /** `origin`: the item kept open to the app, for Rust to open it again later; "" for none.
     *  Throws when the item cannot be opened. */
    private fun handOffUriZeroCopyWorker(uri: Uri, pathInFolder: String? = null, origin: String = "") {
        val resolver = activity.contentResolver
        var displayName = "media_${System.currentTimeMillis()}"

        resolver.query(
            uri,
            arrayOf(OpenableColumns.DISPLAY_NAME),
            null,
            null,
            null
        )?.use { cursor ->
            if (cursor.moveToFirst()) {
                val nameIdx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                if (nameIdx >= 0 && !cursor.isNull(nameIdx)) {
                    displayName = cursor.getString(nameIdx)
                }
            }
        }

        if (pathInFolder != null) {
            displayName = pathInFolder
        }
        val mimeType = resolver.getType(uri) ?: "application/octet-stream"
        val rawPfd = resolver.openFileDescriptor(uri, "r") ?: throw IOException("the provider gave no file")

        val sizeBytes: Long
        val seekablePfd = if (isSeekableDescriptor(rawPfd)) {
            // The opened file knows its size. The provider's SIZE may be of an earlier version of
            // it (an edited photo not indexed again), and a size too small cuts the file short.
            sizeBytes = rawPfd.statSize
            rawPfd
        } else {
            // Rare virtual/pipe provider (`statSize == -1` or `ESPIPE`): copy on background thread
            // to an immediately-unlinked cache file so storage reclaims automatically on close.
            rawPfd.use { pipePfd ->
                val staged = File(activity.cacheDir, "pipe_${UUID.randomUUID()}.tmp")
                try {
                    ParcelFileDescriptor.AutoCloseInputStream(pipePfd).use { input ->
                        FileOutputStream(staged).use { output ->
                            input.copyTo(output, 128 * 1024)
                        }
                    }
                    sizeBytes = staged.length()
                    ParcelFileDescriptor.open(staged, ParcelFileDescriptor.MODE_READ_ONLY)
                } finally {
                    // Also when the copy failed (no room, a provider that stopped): the opened
                    // file stays readable without its name.
                    staged.delete()
                }
            }
        }

        val detachedFd = seekablePfd.detachFd()
        ensureNativeLoaded()
        nativeOnMediaPicked(detachedFd, displayName, sizeBytes, mimeType, origin)
    }

    private fun isSeekableDescriptor(pfd: ParcelFileDescriptor): Boolean {
        if (pfd.statSize < 0L) return false
        return try {
            Os.lseek(pfd.fileDescriptor, 0L, OsConstants.SEEK_CUR)
            true
        } catch (e: ErrnoException) {
            e.errno != OsConstants.ESPIPE
        }
    }

    private fun extractSingleUri(intent: Intent): Uri? {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
        } else {
            @Suppress("DEPRECATION")
            intent.getParcelableExtra(Intent.EXTRA_STREAM)
        }
    }

    private fun extractMultipleUris(intent: Intent): List<Uri> {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java)
                ?: emptyList()
        } else {
            @Suppress("DEPRECATION")
            intent.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM) ?: emptyList()
        }
    }

    fun shutdown() {
        ioExecutor.shutdown()
    }

    companion object {
        private const val TAG = "GlideSend"

        /** A picked folder sends at most this many files, from at most this many levels down. */
        private const val MAX_FOLDER_FILES = 10_000
        private const val MAX_FOLDER_DEPTH = 32

        @Volatile
        private var nativeLoaded = false

        /**
         * Tells Rust whether the system is in dark mode and which language it uses, for the
         * "System" theme and language. The configuration's locale includes a per-app language
         * picked in Android's settings.
         */
        @JvmStatic
        fun reportNightMode(config: Configuration) {
            val night =
                (config.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
            ensureNativeLoaded()
            nativeOnNightModeChanged(night)
            val locales = config.locales
            if (!locales.isEmpty) {
                nativeOnLanguageChanged(locales.get(0).toLanguageTag())
            }
        }

        internal fun ensureNativeLoaded() {
            if (nativeLoaded) return
            for (candidate in listOf("glidesend_app", "dioxusmain", "main")) {
                try {
                    System.loadLibrary(candidate)
                    nativeLoaded = true
                    return
                } catch (_: UnsatisfiedLinkError) {
                }
            }
        }

        @JvmStatic
        external fun nativeInitPrivateDir(filesDir: String)

        @JvmStatic
        external fun nativeOnNightModeChanged(night: Boolean)

        @JvmStatic
        external fun nativeOnLanguageChanged(tag: String)

        /**
         * The items opened since the last batch are complete; `target` as in [handOffUris].
         * `failed` items could not be opened, and with `cutAt` above 0 only that many files of
         * the folder were taken.
         */
        @JvmStatic
        external fun nativeOnBatchDone(fromPicker: Boolean, target: String, failed: Int, cutAt: Int)

        @JvmStatic
        external fun nativeNote(text: String)

        /** A shared text longer than this (in UTF-16 units) is not taken. */
        private const val SHARED_TEXT_MAX = 1_000_000

        @JvmStatic
        external fun nativeOnSharedText(text: String, target: String)

        @JvmStatic
        external fun nativeOnMediaPicked(
            rawFd: Int,
            displayName: String,
            sizeBytes: Long,
            mimeType: String,
            origin: String,
        )
    }
}
