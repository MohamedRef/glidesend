package dev.glidesend.app

import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.ParcelFileDescriptor
import android.provider.OpenableColumns
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import java.io.File
import java.io.FileOutputStream
import java.util.UUID
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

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

    private val pickMultipleMedia: ActivityResultLauncher<PickVisualMediaRequest> =
        activity.registerForActivityResult(
            ActivityResultContracts.PickMultipleVisualMedia(200)
        ) { uris ->
            if (uris.isNotEmpty()) {
                ioExecutor.execute {
                    uris.forEach { uri -> handOffUriZeroCopyWorker(uri) }
                }
            }
        }

    init {
        val privateDir = activity.filesDir.absolutePath
        ioExecutor.execute {
            ensureNativeLoaded()
            nativeInitPrivateDir(privateDir)
        }
    }

    fun launchMediaPicker() {
        activity.runOnUiThread {
            pickMultipleMedia.launch(
                PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageAndVideo)
            )
        }
    }

    fun handleIncomingShareIntent(intent: Intent?) {
        if (intent == null) return
        when (intent.action) {
            Intent.ACTION_SEND -> {
                val uri = extractSingleUri(intent) ?: return
                ioExecutor.execute { handOffUriZeroCopyWorker(uri) }
            }
            Intent.ACTION_SEND_MULTIPLE -> {
                val uris = extractMultipleUris(intent)
                if (uris.isNotEmpty()) {
                    ioExecutor.execute {
                        uris.forEach { uri -> handOffUriZeroCopyWorker(uri) }
                    }
                }
            }
        }
    }

    private fun handOffUriZeroCopyWorker(uri: Uri) {
        val resolver = activity.contentResolver
        var displayName = "media_${System.currentTimeMillis()}"
        var sizeBytes = -1L

        resolver.query(
            uri,
            arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE),
            null,
            null,
            null
        )?.use { cursor ->
            if (cursor.moveToFirst()) {
                val nameIdx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                val sizeIdx = cursor.getColumnIndex(OpenableColumns.SIZE)
                if (nameIdx >= 0 && !cursor.isNull(nameIdx)) {
                    displayName = cursor.getString(nameIdx)
                }
                if (sizeIdx >= 0 && !cursor.isNull(sizeIdx)) {
                    sizeBytes = cursor.getLong(sizeIdx)
                }
            }
        }

        val mimeType = resolver.getType(uri) ?: "application/octet-stream"
        val rawPfd = resolver.openFileDescriptor(uri, "r") ?: return

        val seekablePfd = if (isSeekableDescriptor(rawPfd)) {
            if (sizeBytes < 0L && rawPfd.statSize >= 0L) {
                sizeBytes = rawPfd.statSize
            }
            rawPfd
        } else {
            // Rare virtual/pipe provider (`statSize == -1` or `ESPIPE`): copy on background thread
            // to an immediately-unlinked cache file so storage reclaims automatically on close.
            rawPfd.use { pipePfd ->
                val staged = File(activity.cacheDir, "pipe_${UUID.randomUUID()}.tmp")
                ParcelFileDescriptor.AutoCloseInputStream(pipePfd).use { input ->
                    FileOutputStream(staged).use { output ->
                        input.copyTo(output, 128 * 1024)
                    }
                }
                sizeBytes = staged.length()
                val reopened =
                    ParcelFileDescriptor.open(staged, ParcelFileDescriptor.MODE_READ_ONLY)
                staged.delete()
                reopened
            }
        }

        if (sizeBytes < 0L) {
            seekablePfd.close()
            return
        }

        val detachedFd = seekablePfd.detachFd()
        ensureNativeLoaded()
        nativeOnMediaPicked(detachedFd, displayName, sizeBytes, mimeType)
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
        @Volatile
        private var nativeLoaded = false

        private fun ensureNativeLoaded() {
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
        external fun nativeOnMediaPicked(
            rawFd: Int,
            displayName: String,
            sizeBytes: Long,
            mimeType: String
        )
    }
}
