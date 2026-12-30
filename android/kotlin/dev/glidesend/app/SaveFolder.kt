package dev.glidesend.app

import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Environment
import android.os.StatFs
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import java.io.File

/**
 * The folder received files are saved to, when the user picks one (Settings → Receive → Save
 * to). Android lets apps write by path only into Download and Documents, so a folder picked with
 * the system folder picker is written through its document provider: the functions below
 * create, name, list and delete the files there, and hand Rust an ordinary read-write file
 * descriptor for each file, so the bytes still go straight to the file.
 *
 * Only folders on the device's own storage or an SD card / USB drive are taken (the
 * `com.android.externalstorage.documents` provider): their document ids are paths
 * ("primary:Movies/From phone", "1A2B-3C4D:Backup"), so Rust keeps working with paths and the
 * chat can still show and open where a file went.
 *
 * Every path Rust passes must lie inside the picked folder; anything else is refused. Every
 * function answers with a string, "" when it failed.
 */
class SaveFolder(private val activity: ComponentActivity) {

    /** "" (not asked), "asking", "none" (closed without a pick), "unsupported", or "picked\t<tree>\t<path>". */
    @Volatile
    var answer: String = ""
        private set

    private val pickTree: ActivityResultLauncher<Uri?> =
        activity.registerForActivityResult(ActivityResultContracts.OpenDocumentTree()) { tree ->
            answer = if (tree == null) "none" else take(activity.contentResolver, tree)
        }

    fun pick() {
        answer = "asking"
        activity.runOnUiThread {
            try {
                pickTree.launch(null)
            } catch (e: Exception) {
                Log.w(TAG, "Folder picker failed", e)
                answer = "none"
            }
        }
    }

    companion object {
        private const val TAG = "GlideSendSaveFolder"
        private const val EXTERNAL_STORAGE = "com.android.externalstorage.documents"
        private const val OCTET_STREAM = "application/octet-stream"
        private const val PRIMARY = "primary"
        private const val HOME = "home"
        private const val READ_WRITE = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION

        /** Folders are made one at a time, so two files bound for a new folder do not make two. */
        private val folderLock = Any()

        /** Keeps the right to write to `tree` across restarts, and says where it is. */
        private fun take(resolver: ContentResolver, tree: Uri): String {
            if (tree.authority != EXTERNAL_STORAGE) return "unsupported"
            val path = pathOf(DocumentsContract.getTreeDocumentId(tree)) ?: return "unsupported"
            return try {
                resolver.takePersistableUriPermission(tree, READ_WRITE)
                "picked\t$tree\t$path"
            } catch (e: SecurityException) {
                Log.w(TAG, "No lasting access to $tree", e)
                "unsupported"
            }
        }

        /** "yes" while GlideSend still may write to `tree` (the user can take that back). */
        fun usable(context: Context, tree: String): String = attempt("check") {
            val uri = Uri.parse(tree)
            val kept = context.contentResolver.persistedUriPermissions.any { it.uri == uri && it.isWritePermission }
            val there = kept && isFolder(context.contentResolver, uri, DocumentsContract.getTreeDocumentId(uri)) == true
            if (there) "yes" else "no"
        }

        /**
         * Gives back the lasting access to every folder picked to save into except `trees` (one
         * per line). Called at start, while nothing is being received into them. Files and
         * folders picked to send are open only for reading ([KeptFiles]) and stay as they are.
         */
        fun keepOnly(context: Context, trees: String): String = attempt("release") {
            val resolver = context.contentResolver
            val needed = trees.split('\n').toSet()
            for (grant in resolver.persistedUriPermissions) {
                val saves = grant.uri.authority == EXTERNAL_STORAGE && grant.isWritePermission
                if (saves && grant.uri.toString() !in needed) {
                    resolver.releasePersistableUriPermission(grant.uri, READ_WRITE)
                }
            }
            "ok"
        }

        /**
         * Makes a new empty file at `path` (and the folders above it) and returns a read-write
         * descriptor for it, which Rust then owns.
         */
        fun create(context: Context, tree: String, path: String): String = attempt("create $path") {
            val resolver = context.contentResolver
            val uri = Uri.parse(tree)
            val parent = folder(resolver, uri, path.substringBeforeLast('/'), make = true) ?: return@attempt ""
            val made = DocumentsContract.createDocument(resolver, parent, OCTET_STREAM, path.substringAfterLast('/'))
                ?: return@attempt ""
            // A name already taken gets " (1)", and one the drive cannot hold is changed: either
            // way it is not the file asked for.
            if (DocumentsContract.getDocumentId(made) != docId(uri, path)) {
                DocumentsContract.deleteDocument(resolver, made)
                return@attempt ""
            }
            val pfd = resolver.openFileDescriptor(made, "rw") ?: return@attempt ""
            pfd.detachFd().toString()
        }

        /**
         * Moves the file at `from` to `to`, making the folders above it, under `to`'s name or
         * the provider's next free one ("name (1).ext"). Returns the path it ended at.
         */
        fun rename(context: Context, tree: String, from: String, to: String): String = attempt("rename $from") {
            val resolver = context.contentResolver
            val uri = Uri.parse(tree)
            var doc = DocumentsContract.buildDocumentUriUsingTree(uri, docId(uri, from) ?: return@attempt "")
            val fromParent = from.substringBeforeLast('/')
            val toParent = to.substringBeforeLast('/')
            if (fromParent != toParent) {
                val source = folder(resolver, uri, fromParent, make = false) ?: return@attempt ""
                val target = folder(resolver, uri, toParent, make = true) ?: return@attempt ""
                doc = DocumentsContract.moveDocument(resolver, doc, source, target) ?: return@attempt ""
            }
            val named = DocumentsContract.renameDocument(resolver, doc, to.substringAfterLast('/'))
            if (named == null) {
                // Not named: the file is not saved. Moved already, it would stay under its temp
                // name where nothing looks for it.
                if (fromParent != toParent) DocumentsContract.deleteDocument(resolver, doc)
                return@attempt ""
            }
            pathOf(DocumentsContract.getDocumentId(named)) ?: ""
        }

        /** A read-only descriptor for the file at `path`, which Rust then owns. */
        fun open(context: Context, tree: String, path: String): String = attempt("open $path") {
            val uri = Uri.parse(tree)
            val doc = DocumentsContract.buildDocumentUriUsingTree(uri, docId(uri, path) ?: return@attempt "")
            val pfd = context.contentResolver.openFileDescriptor(doc, "r") ?: return@attempt ""
            pfd.detachFd().toString()
        }

        fun remove(context: Context, tree: String, path: String): String = attempt("remove $path") {
            val uri = Uri.parse(tree)
            val doc = DocumentsContract.buildDocumentUriUsingTree(uri, docId(uri, path) ?: return@attempt "")
            if (DocumentsContract.deleteDocument(context.contentResolver, doc)) "ok" else ""
        }

        /** The files directly in the picked folder, one per line: "<last change, ms>\t<path>". */
        fun list(context: Context, tree: String): String = attempt("list") {
            val uri = Uri.parse(tree)
            val children = DocumentsContract.buildChildDocumentsUriUsingTree(uri, DocumentsContract.getTreeDocumentId(uri))
            val columns = arrayOf(Document.COLUMN_DOCUMENT_ID, Document.COLUMN_MIME_TYPE, Document.COLUMN_LAST_MODIFIED)
            val lines = StringBuilder()
            context.contentResolver.query(children, columns, null, null, null)?.use { c ->
                while (c.moveToNext()) {
                    val id = c.getString(0) ?: continue
                    if (c.getString(1) == Document.MIME_TYPE_DIR) continue
                    val path = pathOf(id) ?: continue
                    lines.append(if (c.isNull(2)) 0L else c.getLong(2)).append('\t').append(path).append('\n')
                }
            }
            // Not "", which would read as a failure.
            if (lines.isEmpty()) "\n" else lines.toString()
        }

        /** Free bytes on the drive holding the picked folder. */
        fun freeSpace(context: Context, tree: String): String = attempt("free space") {
            val tag = DocumentsContract.getTreeDocumentId(Uri.parse(tree)).substringBefore(':', "")
            val volume = rootPath(if (tag == HOME) PRIMARY else tag) ?: return@attempt ""
            // This app's own folder on that drive can always be read; the drive's root may not be.
            val probe = context.getExternalFilesDirs(null).filterNotNull()
                .firstOrNull { it.absolutePath.startsWith("$volume/") }
                ?: File(volume)
            StatFs(probe.absolutePath).availableBytes.toString()
        }

        /**
         * The document of folder `path` in `tree`, made (with the folders above it) when `make`
         * and missing. Null when it cannot be had, or a file stands where a folder should be.
         */
        private fun folder(resolver: ContentResolver, tree: Uri, path: String, make: Boolean): Uri? =
            synchronized(folderLock) {
                val id = docId(tree, path) ?: return null
                when (isFolder(resolver, tree, id)) {
                    true -> return DocumentsContract.buildDocumentUriUsingTree(tree, id)
                    false -> return null
                    null -> if (!make) return null
                }
                val parent = folder(resolver, tree, path.substringBeforeLast('/'), make = true) ?: return null
                val made = DocumentsContract.createDocument(
                    resolver, parent, Document.MIME_TYPE_DIR, path.substringAfterLast('/'),
                ) ?: return null
                // A name the drive cannot hold is changed: not the folder asked for.
                if (DocumentsContract.getDocumentId(made) == id) made else null
            }

        /** True for a folder, false for a file, null when nothing is there. */
        private fun isFolder(resolver: ContentResolver, tree: Uri, id: String): Boolean? = try {
            val doc = DocumentsContract.buildDocumentUriUsingTree(tree, id)
            resolver.query(doc, arrayOf(Document.COLUMN_MIME_TYPE), null, null, null)?.use { c ->
                if (c.moveToFirst()) c.getString(0) == Document.MIME_TYPE_DIR else null
            }
        } catch (e: Exception) {
            null
        }

        /**
         * The document of the file at `path` in a storage folder the user picked, or null: `path`
         * is in none of them, or there is no such file.
         */
        fun documentAt(context: Context, path: String): Uri? {
            val resolver = context.contentResolver
            for (grant in resolver.persistedUriPermissions) {
                // A single picked file is no tree, and asking it for its tree's id throws.
                if (grant.uri.authority != EXTERNAL_STORAGE || !DocumentsContract.isTreeUri(grant.uri)) continue
                val id = docId(grant.uri, path) ?: continue
                if (isFolder(resolver, grant.uri, id) == false) {
                    return DocumentsContract.buildDocumentUriUsingTree(grant.uri, id)
                }
            }
            return null
        }

        /** The document id of `path`, which must be the picked folder or lie inside it. */
        private fun docId(tree: Uri, path: String): String? {
            val rootId = DocumentsContract.getTreeDocumentId(tree)
            val rootPath = pathOf(rootId) ?: return null
            val rel = when {
                path == rootPath -> return rootId
                path.startsWith("$rootPath/") -> path.removePrefix("$rootPath/")
                else -> return null
            }
            if (rel.split('/').any { it.isEmpty() || it == "." || it == ".." }) return null
            return if (rootId.endsWith(":")) rootId + rel else "$rootId/$rel"
        }

        /**
         * The folder a root of the storage provider stands for: "primary" the device's storage
         * ("/storage/emulated/0"), "home" its Documents folder (offered as Documents in the
         * picker), any other an SD card or USB drive ("1A2B-3C4D" is "/storage/1A2B-3C4D").
         */
        private fun rootPath(tag: String): String? {
            if (tag.isEmpty() || tag.contains('/')) return null
            @Suppress("DEPRECATION")
            val primary = Environment.getExternalStorageDirectory().absolutePath
            return when (tag) {
                PRIMARY -> primary
                HOME -> "$primary/${Environment.DIRECTORY_DOCUMENTS}"
                else -> "/storage/$tag"
            }
        }

        /** The path a document id of the storage provider stands for. */
        private fun pathOf(docId: String): String? {
            val root = rootPath(docId.substringBefore(':', "")) ?: return null
            val rel = docId.substringAfter(':').trim('/')
            return if (rel.isEmpty()) root else "$root/$rel"
        }

        private inline fun attempt(what: String, block: () -> String): String = try {
            block()
        } catch (e: Exception) {
            Log.w(TAG, "Save folder: $what failed", e)
            ""
        }
    }
}
