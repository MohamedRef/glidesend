package dev.glidesend.app

import android.app.Activity
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.core.content.FileProvider
import java.io.File

/**
 * Hands an update that update.rs downloaded (and checked against GitHub's SHA-256) to Android's
 * installer. Before that it checks that the APK is GlideSend signed with the same key as this
 * app: Android would refuse anything else at the end anyway, after the user had been asked.
 * Returns "ok", "permission" (the user is asked to allow GlideSend to install apps first),
 * "package", "signature", "unreadable" or "error:<what>".
 */
object Updater {
    fun install(activity: Activity, path: String): String {
        return try {
            val apk = File(path)
            val pm = activity.packageManager
            val archive = archiveInfo(pm, apk) ?: return "unreadable"
            if (archive.packageName != activity.packageName) return "package"
            val installed = installedInfo(pm, activity.packageName) ?: return "error:no package info"
            val theirs = signers(archive)
            if (theirs.isNotEmpty() && theirs != signers(installed)) return "signature"
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !pm.canRequestPackageInstalls()) {
                val ask = Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${activity.packageName}"))
                activity.runOnUiThread { activity.startActivity(ask) }
                return "permission"
            }
            val uri = FileProvider.getUriForFile(activity, "${activity.packageName}.files", apk)
            val open = Intent(Intent.ACTION_VIEW)
                .setDataAndType(uri, "application/vnd.android.package-archive")
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
            activity.runOnUiThread { activity.startActivity(open) }
            "ok"
        } catch (e: Exception) {
            "error:${e.javaClass.simpleName}"
        }
    }

    /**
     * The app that installed GlideSend ("org.fdroid.fdroid", "com.android.packageinstaller", …),
     * or "" when Android does not say. update.rs hides its own updater when a store installed it.
     */
    @Suppress("DEPRECATION")
    fun installer(activity: Activity): String {
        return try {
            val pm = activity.packageManager
            val name = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                pm.getInstallSourceInfo(activity.packageName).installingPackageName
            } else {
                pm.getInstallerPackageName(activity.packageName)
            }
            name ?: ""
        } catch (e: Exception) {
            ""
        }
    }

    @Suppress("DEPRECATION")
    private fun archiveInfo(pm: PackageManager, apk: File): PackageInfo? {
        val flags = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            PackageManager.GET_SIGNING_CERTIFICATES
        } else {
            PackageManager.GET_SIGNATURES
        }
        return pm.getPackageArchiveInfo(apk.path, flags)
    }

    @Suppress("DEPRECATION")
    private fun installedInfo(pm: PackageManager, name: String): PackageInfo? {
        val flags = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            PackageManager.GET_SIGNING_CERTIFICATES
        } else {
            PackageManager.GET_SIGNATURES
        }
        return pm.getPackageInfo(name, flags)
    }

    /** The signing certificates, as a set of their bytes in hex; empty when Android gave none. */
    @Suppress("DEPRECATION")
    private fun signers(info: PackageInfo): Set<String> {
        val signatures = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            info.signingInfo?.let { if (it.hasMultipleSigners()) it.apkContentsSigners else it.signingCertificateHistory }
        } else {
            info.signatures
        }
        return signatures?.map { it.toCharsString() }?.toSet() ?: emptySet()
    }
}
