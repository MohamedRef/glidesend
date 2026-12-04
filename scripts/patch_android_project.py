#!/usr/bin/env python3
"""
Automatically patches Dioxus's generated Android Gradle project (`MainActivity.kt` and
`AndroidManifest.xml`) with:
- Background-threaded `ZeroCopyPickerBridge` (`launchGlideSendMediaPicker`, `ACTION_SEND`)
- Foreground-only `WifiManager.MulticastLock` (`onResume` / `onPause`)
- Android 13+ (`API 33`) runtime `POST_NOTIFICATIONS` request
- On-demand `TransferForegroundService` (`startGlideSendTransferService` / `stop...`)
"""

from pathlib import Path
import shutil
import sys


PERMISSIONS = [
    "android.permission.INTERNET",
    "android.permission.ACCESS_NETWORK_STATE",
    "android.permission.ACCESS_WIFI_STATE",
    "android.permission.CHANGE_WIFI_MULTICAST_STATE",
    "android.permission.WAKE_LOCK",
    "android.permission.FOREGROUND_SERVICE",
    "android.permission.FOREGROUND_SERVICE_DATA_SYNC",
    "android.permission.POST_NOTIFICATIONS",
]

SHARE_INTENT_FILTERS = """
            <intent-filter>
                <action android:name="android.intent.action.SEND" />
                <category android:name="android.intent.category.DEFAULT" />
                <data android:mimeType="*/*" />
            </intent-filter>
            <intent-filter>
                <action android:name="android.intent.action.SEND_MULTIPLE" />
                <category android:name="android.intent.category.DEFAULT" />
                <data android:mimeType="*/*" />
            </intent-filter>"""

SERVICE_DECL = """
        <service
            android:name="dev.glidesend.app.TransferForegroundService"
            android:exported="false"
            android:foregroundServiceType="dataSync" />"""


def patch_manifest(manifest_path: Path) -> None:
    xml = manifest_path.read_text(encoding="utf-8")
    for perm in PERMISSIONS:
        tag = f'<uses-permission android:name="{perm}" />'
        if perm not in xml:
            xml = xml.replace("<application", f"    {tag}\n    <application", 1)

    if "android:usesCleartextTraffic=" not in xml:
        xml = xml.replace("<application", '<application android:usesCleartextTraffic="true"', 1)

    if "android.intent.action.SEND" not in xml and "</activity>" in xml:
        xml = xml.replace("</activity>", f"{SHARE_INTENT_FILTERS}\n        </activity>", 1)

    if "TransferForegroundService" not in xml and "</application>" in xml:
        xml = xml.replace("</application>", f"{SERVICE_DECL}\n    </application>", 1)

    manifest_path.write_text(xml, encoding="utf-8")


def patch_main_activity(main_kt_path: Path) -> None:
    src = main_kt_path.read_text(encoding="utf-8")
    if "launchGlideSendMediaPicker" in src:
        return

    needed_imports = [
        "import android.Manifest",
        "import android.content.Context",
        "import android.content.Intent",
        "import android.content.pm.PackageManager",
        "import android.net.wifi.WifiManager",
        "import android.os.Build",
        "import android.os.Bundle",
        "import dev.glidesend.app.TransferForegroundService",
        "import dev.glidesend.app.ZeroCopyPickerBridge",
    ]
    lines = src.splitlines()
    pkg_idx = next((i for i, l in enumerate(lines) if l.startswith("package ")), 0)
    for imp in reversed(needed_imports):
        if imp not in src:
            lines.insert(pkg_idx + 1, imp)
    src = "\n".join(lines)

    hook_methods = """
    private lateinit var glideSendBridge: ZeroCopyPickerBridge
    private var multicastLock: WifiManager.MulticastLock? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (Build.VERSION.SDK_INT >= 33) {
            if (checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
                requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 53317)
            }
        }
        glideSendBridge = ZeroCopyPickerBridge(this)
        glideSendBridge.handleIncomingShareIntent(intent)
    }

    override fun onResume() {
        super.onResume()
        val wifi = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
        if (multicastLock == null) {
            multicastLock = wifi.createMulticastLock("glidesend_fg_multicast").apply {
                setReferenceCounted(false)
            }
        }
        multicastLock?.let { if (!it.isHeld) it.acquire() }
    }

    override fun onPause() {
        multicastLock?.let { if (it.isHeld) it.release() }
        super.onPause()
    }

    override fun onDestroy() {
        multicastLock?.let { if (it.isHeld) it.release() }
        if (::glideSendBridge.isInitialized) {
            glideSendBridge.shutdown()
        }
        super.onDestroy()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        if (::glideSendBridge.isInitialized) {
            glideSendBridge.handleIncomingShareIntent(intent)
        }
    }

    fun launchGlideSendMediaPicker() {
        if (::glideSendBridge.isInitialized) {
            glideSendBridge.launchMediaPicker()
        }
    }

    fun startGlideSendTransferService() {
        runOnUiThread { TransferForegroundService.startForTransfer(this) }
    }

    fun stopGlideSendTransferService() {
        runOnUiThread { TransferForegroundService.stopForTransfer(this) }
    }
"""
    if "{" not in src[src.find("class MainActivity") :]:
        src = src.rstrip() + " {\n" + hook_methods + "}\n"
    else:
        last_brace = src.rfind("}")
        src = src[:last_brace] + hook_methods + "\n}\n"

    main_kt_path.write_text(src, encoding="utf-8")


def main() -> None:
    if len(sys.argv) != 3:
        print("Usage: patch_android_project.py <repo_root> <generated_src_main_or_gradle_dir>")
        sys.exit(1)

    repo_root = Path(sys.argv[1]).resolve()
    target_dir = Path(sys.argv[2]).resolve()

    if (target_dir / "AndroidManifest.xml").exists():
        src_main = target_dir
    elif (target_dir / "app/src/main/AndroidManifest.xml").exists():
        src_main = target_dir / "app/src/main"
    elif (target_dir / "src/main/AndroidManifest.xml").exists():
        src_main = target_dir / "src/main"
    else:
        raise FileNotFoundError(f"Could not locate src/main/AndroidManifest.xml under {target_dir}")

    kotlin_dst = src_main / "kotlin/dev/glidesend/app"
    kotlin_dst.mkdir(parents=True, exist_ok=True)
    for kt_file in (repo_root / "android/kotlin/dev/glidesend/app").glob("*.kt"):
        shutil.copy2(kt_file, kotlin_dst / kt_file.name)

    patch_manifest(src_main / "AndroidManifest.xml")

    for main_kt in list(src_main.rglob("MainActivity.kt")):
        patch_main_activity(main_kt)

    print(f"[OK] Patched Android src/main at {src_main}")


if __name__ == "__main__":
    main()
