package dev.glidesend.app

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.media.ExifInterface
import android.media.MediaMetadataRetriever
import android.os.Build
import android.os.ParcelFileDescriptor
import android.system.Os
import android.system.OsConstants
import android.util.Base64
import android.util.Log
import java.io.ByteArrayOutputStream
import java.io.FileDescriptor

/**
 * Thumbnails for the chat (Rust, thumbs.rs), made with the phone's own decoders: photos of every
 * kind it opens (HEIC on Android 9+), read at a fraction of their size so a big photo takes little
 * memory, and a frame of each video. Called from Rust's worker threads with a descriptor Rust
 * opened; that descriptor stays Rust's.
 */
object Thumbnails {
    private const val TAG = "GlideSend"

    /** The thumbnail as a base64 JPEG, `size` pixels on its longer side; "" when none. */
    fun make(fd: Int, video: Boolean, size: Int): String {
        if (fd < 0) return ""
        // Our own copy of the descriptor, closed here; Rust closes its own.
        val own = try {
            ParcelFileDescriptor.fromFd(fd)
        } catch (e: Exception) {
            Log.w(TAG, "Could not read a file for its thumbnail", e)
            return ""
        }
        return own.use { pfd ->
            try {
                val bitmap = if (video) videoFrame(pfd.fileDescriptor, size) else photo(pfd.fileDescriptor, size)
                bitmap?.let(::jpeg) ?: ""
            } catch (e: Exception) {
                Log.w(TAG, "Could not make a thumbnail", e)
                ""
            } catch (e: OutOfMemoryError) {
                Log.w(TAG, "No memory for a thumbnail", e)
                ""
            }
        }
    }

    private fun jpeg(bitmap: Bitmap): String {
        val out = ByteArrayOutputStream()
        bitmap.compress(Bitmap.CompressFormat.JPEG, 80, out)
        bitmap.recycle()
        return Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP)
    }

    /** The largest power of two that keeps both sides at least `size` (BitmapFactory's step). */
    internal fun sampleSize(width: Int, height: Int, size: Int): Int {
        var sample = 1
        while (width / (sample * 2) >= size && height / (sample * 2) >= size) sample *= 2
        return sample
    }

    private fun photo(fd: FileDescriptor, size: Int): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        rewind(fd)
        BitmapFactory.decodeFileDescriptor(fd, null, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
        val options = BitmapFactory.Options().apply {
            inSampleSize = sampleSize(bounds.outWidth, bounds.outHeight, size)
        }
        rewind(fd)
        val decoded = BitmapFactory.decodeFileDescriptor(fd, null, options) ?: return null
        rewind(fd)
        val turn = try {
            when (ExifInterface(fd).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)) {
                ExifInterface.ORIENTATION_ROTATE_90 -> 90f
                ExifInterface.ORIENTATION_ROTATE_180 -> 180f
                ExifInterface.ORIENTATION_ROTATE_270 -> 270f
                else -> 0f
            }
        } catch (e: Exception) {
            0f
        }
        return fit(decoded, size, turn)
    }

    private fun videoFrame(fd: FileDescriptor, size: Int): Bitmap? {
        val retriever = MediaMetadataRetriever()
        try {
            retriever.setDataSource(fd)
            val frame = if (Build.VERSION.SDK_INT >= 27) {
                retriever.getScaledFrameAtTime(1_000_000, MediaMetadataRetriever.OPTION_CLOSEST_SYNC, size, size)
            } else {
                retriever.getFrameAtTime(1_000_000, MediaMetadataRetriever.OPTION_CLOSEST_SYNC)
            } ?: retriever.frameAtTime ?: return null
            return fit(frame, size, 0f)
        } finally {
            try {
                retriever.release()
            } catch (e: Exception) {
                // Nothing to do: it is let go either way.
            }
        }
    }

    /** `bitmap` made `size` on its longer side (never larger) and turned by `degrees`. */
    private fun fit(bitmap: Bitmap, size: Int, degrees: Float): Bitmap {
        val longer = maxOf(bitmap.width, bitmap.height)
        val scale = if (longer > size) size.toFloat() / longer else 1f
        if (scale == 1f && degrees == 0f) return bitmap
        val matrix = Matrix().apply {
            postScale(scale, scale)
            postRotate(degrees)
        }
        val made = Bitmap.createBitmap(bitmap, 0, 0, bitmap.width, bitmap.height, matrix, true)
        if (made !== bitmap) bitmap.recycle()
        return made
    }

    private fun rewind(fd: FileDescriptor) {
        try {
            Os.lseek(fd, 0, OsConstants.SEEK_SET)
        } catch (e: Exception) {
            // A descriptor that cannot seek is read once only; the decoder then says it failed.
        }
    }
}
