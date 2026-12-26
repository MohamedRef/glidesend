package dev.glidesend.app

import android.content.ClipboardManager
import android.content.Context
import android.net.Uri
import android.os.Build
import android.util.Log
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.webkit.MimeTypeMap
import androidx.core.view.inputmethod.EditorInfoCompat
import androidx.core.view.inputmethod.InputConnectionCompat
import androidx.core.view.inputmethod.InputContentInfoCompat
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlin.concurrent.thread

/**
 * Pictures from the keyboard (its clipboard, stickers, GIFs) into the message field. The
 * WebView does not tell keyboards it takes pictures, so they grey them out; GlideSend's
 * WebView (`RustWebView`, patched by scripts/patch_android_project.py) asks [wrap] for its
 * input connection instead, which says it takes images and hands each one it is given to Rust:
 * a copy is kept in files/pasted, and the picture goes to the chat on screen. Rust lets the
 * oldest copies go (paste.rs).
 */
object ImagePaste {
    /** Adds picture types to what the field takes, and catches the pictures it is given. */
    @JvmStatic
    fun wrap(context: Context, outAttrs: EditorInfo, base: InputConnection?): InputConnection? {
        if (base == null) return null
        val types = EditorInfoCompat.getContentMimeTypes(outAttrs).toMutableSet()
        types.add("image/*")
        EditorInfoCompat.setContentMimeTypes(outAttrs, types.toTypedArray())
        val app = context.applicationContext
        return InputConnectionCompat.createWrapper(base, outAttrs) { info, flags, _ ->
            take(app, info, flags)
        }
    }

    private fun take(context: Context, info: InputContentInfoCompat, flags: Int): Boolean {
        val description = info.description
        val mime = (0 until description.mimeTypeCount)
            .map { description.getMimeType(it) }
            .firstOrNull { it.startsWith("image/") } ?: return false
        val wantsPermission = Build.VERSION.SDK_INT >= 25 &&
            (flags and InputConnectionCompat.INPUT_CONTENT_GRANT_READ_URI_PERMISSION) != 0
        if (wantsPermission) {
            try {
                info.requestPermission()
            } catch (_: Exception) {
                return false
            }
        }
        val uri = info.contentUri
        // Read off the keyboard's thread; the permission goes once the copy is made.
        thread(name = "glidesend-paste") {
            try {
                val kept = keep(context, uri, mime)
                if (kept != null) {
                    ZeroCopyPickerBridge.ensureNativeLoaded()
                    nativeOnImagePasted(kept.absolutePath, mime)
                }
            } catch (e: Exception) {
                try {
                    ZeroCopyPickerBridge.nativeNote("paste failed: ${e.javaClass.simpleName}")
                } catch (_: Throwable) {
                }
            } finally {
                if (wantsPermission) info.releasePermission()
            }
        }
        return true
    }

    /**
     * The picture on the clipboard, for Paste on the Devices page: its type and the copy made of
     * it, a line each, or "" when what was copied is not a picture.
     */
    fun copied(context: Context): String = try {
        val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        val uri = clipboard.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.uri
        val mime = uri?.let { context.contentResolver.getType(it) }
        if (uri != null && mime != null && mime.startsWith("image/")) {
            keep(context, uri, mime)?.let { "$mime\n${it.absolutePath}" } ?: ""
        } else {
            ""
        }
    } catch (e: Exception) {
        Log.w("GlideSendPaste", "could not read the copied picture", e)
        ""
    }

    private fun keep(context: Context, uri: Uri, mime: String): File? {
        val dir = File(context.filesDir, "pasted")
        if (!dir.isDirectory && !dir.mkdirs()) return null
        val ext = MimeTypeMap.getSingleton().getExtensionFromMimeType(mime) ?: "png"
        val stamp = SimpleDateFormat("yyyy-MM-dd HH.mm.ss", Locale.US).format(Date())
        var file = File(dir, "Pasted image $stamp.$ext")
        var n = 2
        while (file.exists()) {
            file = File(dir, "Pasted image $stamp ($n).$ext")
            n++
        }
        context.contentResolver.openInputStream(uri)?.use { input ->
            file.outputStream().use { input.copyTo(it) }
        } ?: return null
        return file
    }

    @JvmStatic
    external fun nativeOnImagePasted(path: String, mimeType: String)
}
