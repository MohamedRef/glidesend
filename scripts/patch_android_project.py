#!/usr/bin/env python3
"""
Automatically patches Dioxus's generated Android Gradle project (`MainActivity.kt` and
`AndroidManifest.xml`) with:
- Background-threaded `ZeroCopyPickerBridge` (`launchGlideSendMediaPicker`, `ACTION_SEND`)
- Foreground-only `WifiManager.MulticastLock` (`onResume` / `onPause`), whether Receive is on or
  off: off, GlideSend still listens for the devices it can send to
- Android 13+ (`API 33`) runtime `POST_NOTIFICATIONS` request
- On-demand `TransferForegroundService` (`startGlideSendTransferService` / `stop...`)
- Fast Mode's `FastModeHost` (`startGlideSendFastMode` / `queryGlideSendFastMode` / `stop...` /
  `glideSendWifiFrequency`, and for joining a scanned code `joinGlideSendFastMode` /
  `queryGlideSendFastLink` / `leaveGlideSendFastMode`) and the Wi-Fi Direct permissions it needs
- The Camera permission for scanning a code in the app, asked for by the app itself
  (`askGlideSendCamera` / `glideSendCameraAnswer`) before the page opens the camera, because
  wry takes a dismissed prompt for yes; a camera is not required to install the app
- The Microphone permission for voice messages in a chat, asked for the same way
  (`askGlideSendMic` / `glideSendMicAnswer`); a microphone is not required to install the app
- `compileSdk` raised to 35 when dx generates less: `Service.onTimeout(startId, fgsType)`, which
  the transfer service overrides for Android 15's `dataSync` limit, exists from API 35 on. The target SDK is unchanged.
- Saving received files to a folder the user picks (`SaveFolder`): `pickGlideSendSaveFolder` /
  `glideSendSaveFolderAnswer`, and the file work Rust does there through the folder's document
  provider (`glideSendSaveFolderUsable`, `keepOnlyGlideSendSaveFolders`, `glideSendDocCreate`,
  `glideSendDocRename`, `glideSendDocRemove`, `glideSendDocOpen`, `glideSendDocList`, `glideSendDocFree`)
- Sharing the app itself (`shareGlideSendApp` / `glideSendAppShareAnswer`, `AppSharer`): its own
  APK copied to the cache and offered to the system share sheet through a `FileProvider`
- `versionCode` worked out from the Gradle project’s `versionName` (MAJOR.MINOR.PATCH) and the
  APK's processor: (MAJOR * 10000 + MINOR * 100 + PATCH) * 10 + 1 for 32-bit ARM, 2 for 64-bit
  ARM, 3 for x86-64, so 1.9.1 is 109011, 109012 and 109013.
- R8 keep rules for the members Rust reaches over JNI by name (release builds minify).
- One activity for the whole process: `singleTask` (a share from another app reaches the running
  activity through `onNewIntent` instead of opening a second one), configuration changes handled
  in place, and Back moving the app to the background instead of finishing it. tao/wry start the
  Rust UI once per process (`ndk_context::initialize_android_context` asserts it is unset), so a
  second or re-created activity would close the app.
- `RestartActivity` (its own `:restart` process) for the second MainActivity Android still makes
  when a launch clears the task (Samsung does after an update): that activity opens GlideSend
  again in a fresh process instead of aborting on the assert above.
- Swiped out of Recents while the transfer service runs, GlideSend goes on without a screen: the
  activity is destroyed but tao and wry are not told (`patch_wry_activity`), so the Rust side
  neither ends nor lets go of the activity it calls. Opened again, it starts afresh as above, once
  nothing is under way (`WaitingScreen`).
- Android 10 and older: the Storage permission, asked by the app (`askGlideSendStorage`) as
  Receive goes on, to save into Download/GlideSend.
- The launcher icon in the app's color: an activity-alias per color (`glideSendShowColor`
  enables the chosen one), so MainActivity has no launcher entry of its own.
- Thumbnails of photos and videos for the chat (`glideSendThumbnail`, `Thumbnails`), made with
  the system's decoders from a descriptor Rust opened
- The devices sent to most as shortcuts (`setGlideSendShareTargets`, `ShareTargets`): in the
  system share sheet (Direct Share, `res/xml/glidesend_share_targets.xml`, named by each launcher
  entry's `android.app.shortcuts` meta-data) and when the app icon is held
- The Receive tile in Quick Settings (`ReceiveTile`): told of each Receive change through
  `setGlideSendReceiving`; a tap on it while dark opens the app with Receive on
- The page has no way to the internet (`patch_rust_webview`), and the shared folders are those of
  the profile the app runs in (`glideSendPublicFolder`).
- Photos and videos that arrived are shown to the system's gallery (`glideSendShowInGallery`).
- Resources from `android/res` (DayNight theme so the WebView follows the system dark mode,
  app name, the launcher icon as vectors only, the shared-files paths), copied over the ones dx
  generates.
"""

MIN_COMPILE_SDK = 35

PROGUARD_MARKER = "# GlideSend JNI entry points"
PROGUARD_RULES = """
# GlideSend JNI entry points: Rust calls these by name, so R8 must keep them as they are.
-keep class dev.glidesend.app.ZeroCopyPickerBridge { *; }
-keep class dev.glidesend.app.TransferForegroundService { *; }
-keep class dev.glidesend.app.FastModeHost { *; }
-keep class dev.glidesend.app.SaveFolder { *; }
-keep class dev.glidesend.app.SaveFolder$Companion { *; }
-keep class dev.glidesend.app.ImagePaste { *; }
-keepclassmembers class * extends android.app.Activity {
    public void launchGlideSendMediaPicker();
    public void launchGlideSendFilePicker();
    public void launchGlideSendFolderPicker();
    public java.lang.String listGlideSendApps();
    public void openGlideSendFolder(java.lang.String, java.lang.String, java.lang.String);
    public void openGlideSendFile(java.lang.String, java.lang.String, java.lang.String, java.lang.String, java.lang.String);
    public void startGlideSendTransferService();
    public void stopGlideSendTransferService();
    public java.lang.String glideSendTransferServiceRunning();
    public java.lang.String glideSendInFront();
    public java.lang.String glideSendWakeLockMillis();
    public java.lang.String glideSendEarlierExits(java.lang.String);
    public java.lang.String glideSendInstallUpdate(java.lang.String);
    public java.lang.String glideSendInstaller();
    public void updateGlideSendTransferNotice(java.lang.String, java.lang.String, java.lang.String, java.lang.String, java.lang.String, java.lang.String, java.lang.String, java.lang.String);
    public void startGlideSendFastMode(java.lang.String, java.lang.String, java.lang.String);
    public void queryGlideSendFastMode();
    public void stopGlideSendFastMode();
    public java.lang.String glideSendWifiFrequency();
    public void joinGlideSendFastMode(java.lang.String, java.lang.String);
    public void queryGlideSendFastLink();
    public void leaveGlideSendFastMode();
    public void setGlideSendReceiving(java.lang.String);
    public void glideSendShowColor(java.lang.String);
    public void setGlideSendShareTargets(java.lang.String);
    public void askGlideSendCamera();
    public java.lang.String glideSendCameraAnswer();
    public void askGlideSendMic();
    public java.lang.String glideSendMicAnswer();
    public void askGlideSendStorage();
    public java.lang.String glideSendStorageAnswer();
    public java.lang.String glideSendStorageAllowed();
    public java.lang.String glideSendPublicFolder(java.lang.String);
    public java.lang.String glideSendShowInGallery(java.lang.String);
    public void shareGlideSendApp(java.lang.String, java.lang.String);
    public void shareGlideSendLog(java.lang.String, java.lang.String);
    public java.lang.String glideSendAppShareAnswer();
    public void pickGlideSendSaveFolder();
    public java.lang.String glideSendSaveFolderAnswer();
    public java.lang.String glideSendSaveFolderUsable(java.lang.String);
    public java.lang.String keepOnlyGlideSendSaveFolders(java.lang.String);
    public java.lang.String glideSendKeepScreenOn(java.lang.String);
    public java.lang.String glideSendDocCreate(java.lang.String, java.lang.String);
    public java.lang.String glideSendDocRename(java.lang.String, java.lang.String, java.lang.String);
    public java.lang.String glideSendDocRemove(java.lang.String, java.lang.String);
    public java.lang.String glideSendDocOpen(java.lang.String, java.lang.String);
    public java.lang.String glideSendDocList(java.lang.String);
    public java.lang.String glideSendCopyLongText(java.lang.String);
    public java.lang.String glideSendCopiedPicture();
    public java.lang.String glideSendNotify(java.lang.String, java.lang.String, java.lang.String, java.lang.String, java.lang.String, java.lang.String);
    public void glideSendRequestEnded(java.lang.String);
    public java.lang.String glideSendDocFree(java.lang.String);
    public java.lang.String glideSendKeptHere(java.lang.String);
    public java.lang.String glideSendKeptOpen(java.lang.String);
    public java.lang.String glideSendThumbnail(java.lang.String, java.lang.String, java.lang.String);
}
"""

from pathlib import Path
import os
import re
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
    # Fast Mode: hosting a Wi-Fi Direct group.
    "android.permission.CHANGE_WIFI_STATE",
    # Fast Mode: scanning another phone's code in the app.
    "android.permission.CAMERA",
    # Voice messages in a chat (wry's page asks for both when it records).
    "android.permission.RECORD_AUDIO",
    "android.permission.MODIFY_AUDIO_SETTINGS",
    # Settings › Other › Updates: handing a downloaded update to the system installer.
    "android.permission.REQUEST_INSTALL_PACKAGES",
]

# The Camera permission implies a required camera (and autofocus); the app installs without one.
CAMERA_FEATURES = """    <uses-feature android:name="android.hardware.camera" android:required="false" />
    <uses-feature android:name="android.hardware.camera.autofocus" android:required="false" />
    <uses-feature android:name="android.hardware.microphone" android:required="false" />
"""

# Fast Mode permissions that need attributes. Android 13+ asks for "Nearby devices", declared as
# never used for location; older versions tie Wi-Fi Direct to the location permission (Android
# 12 ignores a request for the fine one without the coarse one).
PERMISSIONS_WITH_ATTRIBUTES = {
    "android.permission.NEARBY_WIFI_DEVICES":
        '<uses-permission android:name="android.permission.NEARBY_WIFI_DEVICES" android:usesPermissionFlags="neverForLocation" />',
    "android.permission.ACCESS_FINE_LOCATION":
        '<uses-permission android:name="android.permission.ACCESS_FINE_LOCATION" android:maxSdkVersion="32" />',
    "android.permission.ACCESS_COARSE_LOCATION":
        '<uses-permission android:name="android.permission.ACCESS_COARSE_LOCATION" android:maxSdkVersion="32" />',
    # Saving into Download/GlideSend on Android 10 and older; from 11 on an app needs none for it.
    "android.permission.WRITE_EXTERNAL_STORAGE":
        '<uses-permission android:name="android.permission.WRITE_EXTERNAL_STORAGE" android:maxSdkVersion="29" />',
}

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

# Every change the activity handles itself instead of being re-created, which would end the Rust
# side: a number in android/res/values/integers.xml, since these build tools do not know them all.
CONFIG_CHANGES = "@integer/glidesend_handled_changes"

SERVICE_DECL = """
        <service
            android:name="dev.glidesend.app.TransferForegroundService"
            android:exported="false"
            android:foregroundServiceType="dataSync" />"""

# Shares GlideSend's own APK with other apps (Quick Share, Bluetooth, ...): a content:// link to
# the copy in the cache, readable only by the app the user picks. Paths: android/res/xml.
PROVIDER_DECL = """
        <provider
            android:name="androidx.core.content.FileProvider"
            android:authorities="${applicationId}.files"
            android:exported="false"
            android:grantUriPermissions="true">
            <meta-data
                android:name="android.support.FILE_PROVIDER_PATHS"
                android:resource="@xml/glidesend_shared_files" />
        </provider>"""

# The Receive tile in Quick Settings (ReceiveTile.kt). Its label is translated in android/res.
TILE_DECL = """
        <service
            android:name="dev.glidesend.app.ReceiveTile"
            android:exported="true"
            android:label="@string/tile_receive"
            android:icon="@drawable/ic_stat_glidesend"
            android:permission="android.permission.BIND_QUICK_SETTINGS_TILE">
            <intent-filter>
                <action android:name="android.service.quicksettings.action.QS_TILE" />
            </intent-filter>
        </service>"""

RESTART_DECL = """
        <activity
            android:name="dev.glidesend.app.RestartActivity"
            android:exported="false"
            android:process=":restart"
            android:excludeFromRecents="true"
            android:noHistory="true"
            android:theme="@android:style/Theme.Translucent.NoTitleBar" />"""


# Android 11+ only shows an app the packages its manifest asks about. "Open folder" looks for
# every app that opens a folder: the system Files app takes the document type, MiXplorer and
# other file managers take resource/folder.
FOLDER_QUERIES = """    <queries>
        <intent>
            <action android:name="android.intent.action.VIEW" />
            <data android:scheme="content" android:mimeType="vnd.android.document/directory" />
        </intent>
        <intent>
            <action android:name="android.intent.action.VIEW" />
            <data android:scheme="content" android:mimeType="resource/folder" />
        </intent>
        <!-- The App button lists the apps that have a launcher icon, as LocalSend does. -->
        <intent>
            <action android:name="android.intent.action.MAIN" />
            <category android:name="android.intent.category.LAUNCHER" />
        </intent>
    </queries>
"""


# The launcher icon follows the app's color (Settings › General › Color). Each color has an
# activity-alias that opens MainActivity with that color's icon (android/res/mipmap*/
# ic_launcher*.xml, from scripts/icon/brand.py); MainActivity itself loses its launcher entry, and
# `glideSendShowColor` enables the chosen alias only. The first color is the default.
ICON_COLORS = ["indigo", "teal", "coral"]
LAUNCHER_FILTER = re.compile(
    r"\s*<intent-filter>\s*<action android:name=\"android.intent.action.MAIN\" />\s*"
    r"<category android:name=\"android.intent.category.LAUNCHER\" />\s*</intent-filter>"
)


def icon_aliases(target: str) -> str:
    aliases = []
    for i, color in enumerate(ICON_COLORS):
        icon = "@mipmap/ic_launcher" + ("" if i == 0 else f"_{color}")
        aliases.append(f"""
        <activity-alias
            android:name="dev.glidesend.app.Icon{color.capitalize()}"
            android:targetActivity="{target}"
            android:icon="{icon}"
            android:label="@string/app_name"
            android:enabled="{'true' if i == 0 else 'false'}"
            android:exported="true">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
            <meta-data
                android:name="android.app.shortcuts"
                android:resource="@xml/glidesend_share_targets" />
        </activity-alias>""")
    return "".join(aliases)


def patch_launcher_icons(xml: str) -> str:
    if "<activity-alias" in xml:
        return xml
    main = re.search(r'<activity\b[^>]*android:name="([^"]*MainActivity)"[^>]*>.*?</activity>', xml, re.S)
    if not main:
        raise RuntimeError("MainActivity <activity> not found in the manifest")
    block, count = LAUNCHER_FILTER.subn("", main.group(0))
    if count != 1:
        raise RuntimeError(f"expected one launcher intent-filter on MainActivity, found {count}")
    xml = xml.replace(main.group(0), block, 1)
    return xml.replace("</application>", f"{icon_aliases(main.group(1))}\n    </application>", 1)


def patch_manifest(manifest_path: Path) -> None:
    xml = manifest_path.read_text(encoding="utf-8")
    for perm in PERMISSIONS:
        tag = f'<uses-permission android:name="{perm}" />'
        if perm not in xml:
            xml = xml.replace("<application", f"    {tag}\n    <application", 1)
    for perm, tag in PERMISSIONS_WITH_ATTRIBUTES.items():
        if f'"{perm}"' in xml:
            raise RuntimeError(f"{perm} is already declared; check its attributes by hand")
        xml = xml.replace("<application", f"    {tag}\n    <application", 1)

    if "android.hardware.camera" not in xml:
        xml = xml.replace("<application", CAMERA_FEATURES.lstrip() + "    <application", 1)

    if "<queries>" not in xml:
        xml = xml.replace("<application", FOLDER_QUERIES.lstrip() + "    <application", 1)

    # The private folder holds the TLS key that is this device's identity, and the chats.
    # Neither goes to a cloud backup or to a new phone: whoever had the key would pass for this
    # device with its favorites. (allowBackup="false" alone still lets Android 12+ copy app data
    # phone to phone; the rules leave the folder out of both.)
    if "android:allowBackup=" not in xml:
        xml = xml.replace(
            "<application",
            '<application android:allowBackup="false"'
            ' android:fullBackupContent="@xml/glidesend_backup_rules"'
            ' android:dataExtractionRules="@xml/glidesend_data_extraction_rules"',
            1,
        )

    # Android 10 alone: without this it lets no app write into Download by path, whatever the
    # person allows. Later versions ignore it, and allow Download by themselves.
    if "android:requestLegacyExternalStorage=" not in xml:
        xml = xml.replace("<application", '<application android:requestLegacyExternalStorage="true"', 1)

    if "android.intent.action.SEND" not in xml and "</activity>" in xml:
        xml = xml.replace("</activity>", f"{SHARE_INTENT_FILTERS}\n        </activity>", 1)

    if "TransferForegroundService" not in xml and "</application>" in xml:
        xml = xml.replace("</application>", f"{SERVICE_DECL}\n    </application>", 1)

    if "ReceiveTile" not in xml and "</application>" in xml:
        xml = xml.replace("</application>", f"{TILE_DECL}\n    </application>", 1)

    if "RestartActivity" not in xml and "</application>" in xml:
        xml = xml.replace("</application>", f"{RESTART_DECL}\n    </application>", 1)

    if "androidx.core.content.FileProvider" not in xml and "</application>" in xml:
        xml = xml.replace("</application>", f"{PROVIDER_DECL}\n    </application>", 1)

    xml = patch_main_activity_tag(xml)
    xml = patch_launcher_icons(xml)
    manifest_path.write_text(xml, encoding="utf-8")


def patch_main_activity_tag(xml: str) -> str:
    """Sets launchMode and configChanges on the <activity> whose name ends in MainActivity."""
    for tag in re.finditer(r"<activity\b[^>]*>", xml):
        opening = tag.group(0)
        if not re.search(r'android:name="[^"]*MainActivity"', opening):
            continue
        patched = opening
        if "android:configChanges=" in patched:
            patched = re.sub(
                r'android:configChanges="[^"]*"', f'android:configChanges="{CONFIG_CHANGES}"', patched
            )
        else:
            patched = patched.replace("<activity", f'<activity android:configChanges="{CONFIG_CHANGES}"', 1)
        if "android:launchMode=" not in patched:
            patched = patched.replace("<activity", '<activity android:launchMode="singleTask"', 1)
        return xml[: tag.start()] + patched + xml[tag.end() :]
    raise RuntimeError("MainActivity <activity> tag not found in the manifest")


def copy_resources(repo_root: Path, src_main: Path) -> None:
    """Copies android/res over the generated res folder. A resource replaces dx's resource of the
    same name even when the extension differs (dx writes mipmap-*/ic_launcher.webp; two files for
    one resource name fail the Gradle resource merge).

    The launcher icon is vectors only (mipmap/ and mipmap-anydpi-v26/), so the bitmaps dx writes
    for it in the density folders (mipmap-hdpi/ic_launcher.webp, ...) are removed too: a density
    folder would win over mipmap/ on Android 7 and show dx's icon there."""
    res_src = repo_root / "android/res"
    res_dst = src_main / "res"
    copied = set()
    for item in res_src.rglob("*"):
        if item.is_file():
            dst = res_dst / item.relative_to(res_src)
            dst.parent.mkdir(parents=True, exist_ok=True)
            for generated in dst.parent.glob(f"{dst.stem}.*"):
                if generated.name != dst.name:
                    generated.unlink()
            shutil.copy2(item, dst)
            copied.add(dst)
    ours = {item.stem for item in res_src.glob("mipmap*/*") if item.is_file()}
    for generated in res_dst.glob("mipmap*/*"):
        if generated.is_file() and generated.stem in ours and generated not in copied:
            generated.unlink()


# The last digit of an APK's versionCode. One store holds the APKs of all processors, and tells
# them apart by it. A phone that runs several of them is offered the highest, so 64-bit comes after
# 32-bit. Up to 1.9.0 every APK of a version had the same code, without this digit.
ABI_DIGIT = {"armeabi-v7a": 1, "arm64-v8a": 2, "x86_64": 3}


def release_code(version_name: str) -> int:
    """The number of a MAJOR.MINOR.PATCH version: MAJOR * 10000 + MINOR * 100 + PATCH
    (0.5.1 -> 501, 1.2.3 -> 10203). It goes up with every version, and the version can be read
    back from it. MINOR and PATCH stay below 100."""
    found = re.fullmatch(r"(\d+)\.(\d+)\.(\d+)", version_name)
    if found is None:
        raise ValueError(f"versionName is not MAJOR.MINOR.PATCH: {version_name!r}")
    major, minor, patch = (int(part) for part in found.groups())
    if minor > 99 or patch > 99:
        raise ValueError(f"MINOR and PATCH must stay below 100 for the versionCode: {version_name}")
    return major * 10000 + minor * 100 + patch


def version_code(version_name: str, abi: str) -> int:
    """The versionCode of a version's APK for one processor: 1.9.1 -> 109012 for arm64-v8a."""
    if abi not in ABI_DIGIT:
        raise ValueError(f"no versionCode for the processor {abi!r} (known: {', '.join(ABI_DIGIT)})")
    code = release_code(version_name) * 10 + ABI_DIGIT[abi]
    if not 10 <= code <= 2_100_000_000:
        raise ValueError(f"versionCode out of Android's range: {code}")
    return code


def patch_gradle(app_dir: Path, abi: str) -> None:
    gradle = app_dir / "build.gradle.kts"
    if gradle.exists():
        text = gradle.read_text(encoding="utf-8")
        found = re.search(r"compileSdk\s*=\s*(\d+)", text)
        if found is None:
            raise RuntimeError(f"compileSdk not found in {gradle}")
        if int(found.group(1)) < MIN_COMPILE_SDK:
            text = text[: found.start()] + f"compileSdk = {MIN_COMPILE_SDK}" + text[found.end() :]
        # Android installs a build over another only when its versionCode is not lower, and tells
        # builds apart by it. android/gradle/app/build.gradle.kts holds the release's number
        # (scripts/release.sh moves it), where F-Droid's update check reads it; it must agree.
        name = re.search(r'versionName\s*=\s*"([^"]*)"', text)
        if name is None:
            raise RuntimeError(f"versionName not found in {gradle}")
        release = release_code(name.group(1))
        written = re.search(r"versionCode\s*=\s*(\d+)", text)
        if written is not None and int(written.group(1)) not in (1, release):
            raise RuntimeError(
                f"{gradle} has versionCode {written.group(1)}, but version {name.group(1)} needs {release}"
            )
        code = version_code(name.group(1), abi)
        text, count = re.subn(r"versionCode\s*=\s*\d+", f"versionCode = {code}", text, count=1)
        if count != 1:
            raise RuntimeError(f"versionCode not found in {gradle}")
        gradle.write_text(text, encoding="utf-8")

    rules = app_dir / "proguard-rules.pro"
    current = rules.read_text(encoding="utf-8") if rules.exists() else ""
    # The block goes last; one from an older build (a method's arguments changed) is replaced,
    # or R8 would strip what Rust now calls.
    if PROGUARD_RULES.strip() not in current:
        kept = current.split(PROGUARD_MARKER)[0]
        rules.write_text(kept.rstrip() + "\n" + PROGUARD_RULES, encoding="utf-8")


def patch_main_activity(main_kt_path: Path) -> None:
    src = main_kt_path.read_text(encoding="utf-8")
    if "launchGlideSendMediaPicker" in src:
        return

    needed_imports = [
        "import android.Manifest",
        "import android.content.Context",
        "import android.content.Intent",
        "import android.content.pm.PackageManager",
        "import android.app.ActivityManager",
        "import android.content.ComponentName",
        "import android.content.res.Configuration",
        "import android.net.wifi.WifiManager",
        "import android.os.Build",
        "import android.os.Bundle",
        "import android.os.PowerManager",
        "import android.view.View",
        "import android.view.ViewGroup",
        "import android.webkit.WebView",
        "import androidx.activity.OnBackPressedCallback",
        "import dev.glidesend.app.AppSharer",
        "import dev.glidesend.app.ClipText",
        "import dev.glidesend.app.CrashNote",
        "import dev.glidesend.app.Notifier",
        "import dev.glidesend.app.ReceiveTile",
        "import dev.glidesend.app.ShareTargets",
        "import dev.glidesend.app.FastModeHost",
        "import dev.glidesend.app.FileOpener",
        "import dev.glidesend.app.FolderOpener",
        "import dev.glidesend.app.ImagePaste",
        "import dev.glidesend.app.KeptFiles",
        "import dev.glidesend.app.RestartActivity",
        "import dev.glidesend.app.SaveFolder",
        "import dev.glidesend.app.Thumbnails",
        "import dev.glidesend.app.TransferForegroundService",
        "import dev.glidesend.app.Updater",
        "import dev.glidesend.app.WaitingScreen",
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
    private lateinit var glideSendFastMode: FastModeHost
    private lateinit var glideSendSaveFolder: SaveFolder
    private var multicastLock: WifiManager.MulticastLock? = null
    @Volatile private var glideSendResumed = false

    // Set in a second MainActivity only: the UI belongs to an earlier one (RestartActivity).
    private var glideSendWaiting: WaitingScreen? = null

    override fun glideSendOwnsUi(): Boolean = glideSendWaiting == null

    // Swiped out of Recents while the service runs, the Rust side goes on without a screen: it
    // receives, and its transfers go on. It keeps calling this activity, which stays in memory;
    // what it calls here needs only the app's context.
    // The same when Android re-creates this activity for a change it does not handle itself
    // (integers.xml): the new one then opens GlideSend afresh. Ended here, GlideSend would close.
    private var glideSendGoesOn = false

    override fun glideSendUiEnds(): Boolean = !glideSendGoesOn

    // The launcher icon in the app's color (Settings › General › Color, from Rust): one
    // activity-alias per color opens this activity, and only the chosen one is enabled. Switching
    // them closes GlideSend's window on some phones (One UI), so Rust only notes the color here
    // and the switch waits until the person leaves GlideSend (see glideSendLeftByUser).
    @Volatile private var glideSendIconColor: String? = null

    fun glideSendShowColor(color: String) {
        glideSendIconColor = color
    }

    // GlideSend went to the background because the person left it (Home, another app, Back on
    // the Devices page), not because a picker, the share sheet or a permission question opened
    // over it in its own task, nor because the screen turned off.
    private fun glideSendLeftByUser(): Boolean {
        if (isChangingConfigurations) return false
        val power = getSystemService(Context.POWER_SERVICE) as? PowerManager
        if (power != null && !power.isInteractive) return false
        val tasks = getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager ?: return true
        val top = runCatching { tasks.appTasks.firstOrNull()?.taskInfo?.topActivity }.getOrNull()
        return top == null || top.packageName == packageName
    }

    // The new icon goes on before the old one goes off, so the app always has one.
    private fun glideSendApplyIconColor() {
        val color = glideSendIconColor ?: return
        val colors = listOf("indigo", "teal", "coral") // ICON_COLORS in patch_android_project.py
        val chosen = if (color in colors) color else colors.first()
        for (name in listOf(chosen) + colors.filter { it != chosen }) {
            val alias = ComponentName(packageName, "dev.glidesend.app.Icon" + name.replaceFirstChar { it.uppercase() })
            val setting = packageManager.getComponentEnabledSetting(alias)
            val enabled = if (setting == PackageManager.COMPONENT_ENABLED_STATE_DEFAULT) {
                name == colors.first() // the manifest enables only the first
            } else {
                setting == PackageManager.COMPONENT_ENABLED_STATE_ENABLED
            }
            if (enabled == (name == chosen)) continue
            val wanted = if (name == chosen) PackageManager.COMPONENT_ENABLED_STATE_ENABLED
                else PackageManager.COMPONENT_ENABLED_STATE_DISABLED
            runCatching { packageManager.setComponentEnabledSetting(alias, wanted, PackageManager.DONT_KILL_APP) }
        }
        // The device shortcuts belong to the launcher entry: set again for the one enabled now.
        ShareTargets.republish(this)
    }

    // The devices offered in the share sheet and on the held app icon (Rust, main.rs).
    fun setGlideSendShareTargets(lines: String) {
        ShareTargets.publish(this, lines)
    }

    override fun onStop() {
        super.onStop()
        if (glideSendOwnsUi() && glideSendLeftByUser()) glideSendApplyIconColor()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        CrashNote.install(this)
        val fromHistory = ((intent?.flags ?: 0) and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0
        // The Rust UI belongs to the first MainActivity of this process. Android makes a second
        // one before destroying the first when a launch clears the task (Samsung does after an
        // update), or after it when the service kept GlideSend running without a screen. Starting
        // the UI again would abort the process, so open the app afresh instead, but only once no
        // transfer or request would end with it.
        if (!RestartActivity.claimUi()) {
            // An old share is not taken a second time (see below).
            if (savedInstanceState != null || fromHistory) setIntent(Intent(Intent.ACTION_MAIN))
            if (Notifier.holding() == null) {
                RestartActivity.restart(this) // ends this process: does not return
                return
            }
            glideSendWaiting = WaitingScreen(this)
            super.onCreate(null)
            return
        }
        super.onCreate(savedInstanceState)
        Notifier.clearOldRequests(this)
        if (Build.VERSION.SDK_INT >= 33) {
            if (checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
                requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 53317)
            }
        }
        glideSendBridge = ZeroCopyPickerBridge(this)
        glideSendFastMode = FastModeHost(this)
        glideSendSaveFolder = SaveFolder(this)
        // A share is taken once: not again when Android re-creates the activity from saved
        // state or the user reopens GlideSend from Recents (both hand back the old intent).
        if (savedInstanceState == null && !fromHistory) {
            glideSendBridge.handleIncomingShareIntent(intent)
            Notifier.openChatFrom(intent)
            ReceiveTile.turnOnFrom(intent)
        }
        ZeroCopyPickerBridge.reportNightMode(resources.configuration)
        // Back goes one step back in the app: the page closes its topmost layer (scanner,
        // dialog, chat, Settings; see `install_back` in ui.rs). Only on the Devices page, with
        // nothing open, does Back leave, and then it sends the app to the background (like
        // Home) rather than finishing this activity: the Rust UI starts once per process and
        // cannot attach to a second one.
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                val page = glideSendWebView(window.decorView)
                if (page == null) {
                    moveTaskToBack(true)
                    return
                }
                page.evaluateJavascript("window.__ssBack ? window.__ssBack() : false") { stepped ->
                    if (stepped != "true") moveTaskToBack(true)
                }
            }
        })
    }

    private fun glideSendWebView(view: View): WebView? {
        if (view is WebView) return view
        if (view is ViewGroup) {
            for (i in 0 until view.childCount) glideSendWebView(view.getChildAt(i))?.let { return it }
        }
        return null
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        ZeroCopyPickerBridge.reportNightMode(newConfig)
        // WebView takes Android's font size once, when it is made. This activity is not made
        // again when the size changes, so the page is told here.
        glideSendWebView(window.decorView)?.settings?.textZoom = Math.round(newConfig.fontScale * 100)
    }

    override fun onResume() {
        super.onResume()
        glideSendWaiting?.let {
            it.resume()
            return
        }
        glideSendResumed = true
        holdGlideSendMulticast()
        Notifier.onScreen()
    }

    override fun onPause() {
        glideSendWaiting?.pause()
        glideSendResumed = false
        multicastLock?.let { if (it.isHeld) it.release() }
        super.onPause()
    }

    // Without the lock many phones drop the announcements of other devices.
    private fun holdGlideSendMulticast() {
        val wifi = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
        if (multicastLock == null) {
            multicastLock = wifi.createMulticastLock("glidesend_fg_multicast").apply {
                setReferenceCounted(false)
            }
        }
        multicastLock?.let { if (!it.isHeld) it.acquire() }
    }

    fun setGlideSendReceiving(on: String) {
        ReceiveTile.noteReceiving(this, on == "1")
    }

    // The scanner (Rust, scanner.rs) asks for the camera here before it starts it. wry asks too
    // when the page wants the camera, but takes a dismissed prompt (an empty answer) for yes:
    // the page then gets the camera without Android's permission, fails, and is never asked
    // again. "" (not asked), "asking", "granted" or "refused".
    @Volatile private var glideSendCameraAnswer = ""

    fun askGlideSendCamera() {
        glideSendCameraAnswer = "asking"
        runOnUiThread {
            if (checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
                glideSendCameraAnswer = "granted"
            } else {
                requestPermissions(arrayOf(Manifest.permission.CAMERA), 53318)
            }
        }
    }

    fun glideSendCameraAnswer(): String = glideSendCameraAnswer

    // Voice messages (Rust, voice.rs): the Microphone permission, asked as the camera's is.
    @Volatile private var glideSendMicAnswer = ""

    fun askGlideSendMic() {
        glideSendMicAnswer = "asking"
        runOnUiThread {
            if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
                glideSendMicAnswer = "granted"
            } else {
                requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 53319)
            }
        }
    }

    fun glideSendMicAnswer(): String = glideSendMicAnswer

    // While a voice message is recorded: with the screen off Android gives the app only silence.
    fun glideSendKeepScreenOn(on: String): String {
        runOnUiThread {
            val flag = android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON
            if (on == "1") window.addFlags(flag) else window.clearFlags(flag)
        }
        return "ok"
    }

    // Download/GlideSend on Android 10 and older (Rust, platform.rs `ask_storage`), asked as the
    // camera is. Later versions let every app save into Download.
    @Volatile private var glideSendStorageAnswer = ""

    private fun glideSendMayStore(): Boolean = Build.VERSION.SDK_INT > Build.VERSION_CODES.Q ||
        checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE) == PackageManager.PERMISSION_GRANTED

    fun glideSendStorageAllowed(): String = if (glideSendMayStore()) "yes" else "no"

    // "Download" or "Pictures" of whoever runs GlideSend (Rust, platform.rs `public_folder`): a
    // work profile has its own at /storage/emulated/10 or so, and may not open the one at 0.
    @Suppress("DEPRECATION")
    fun glideSendPublicFolder(kind: String): String =
        android.os.Environment.getExternalStoragePublicDirectory(kind).absolutePath

    // A photo or video that arrived (Rust, platform.rs `show_in_gallery`): written by path, it
    // stays out of the gallery until Android is asked to look at it.
    fun glideSendShowInGallery(path: String): String {
        android.media.MediaScannerConnection.scanFile(applicationContext, arrayOf(path), null, null)
        return "ok"
    }

    fun askGlideSendStorage() {
        if (glideSendStorageAnswer == "asking") return // The question is still open.
        glideSendStorageAnswer = "asking"
        runOnUiThread {
            if (glideSendMayStore()) {
                glideSendStorageAnswer = "granted"
            } else if (isDestroyed) {
                glideSendStorageAnswer = "refused" // Swiped out of Recents: nobody to ask.
            } else {
                requestPermissions(arrayOf(Manifest.permission.WRITE_EXTERNAL_STORAGE), 53320)
            }
        }
    }

    fun glideSendStorageAnswer(): String = glideSendStorageAnswer

    @Suppress("OVERRIDE_DEPRECATION")
    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == 53318) {
            glideSendCameraAnswer =
                if (grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) "granted" else "refused"
        }
        if (requestCode == 53319) {
            glideSendMicAnswer =
                if (grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) "granted" else "refused"
        }
        if (requestCode == 53320) {
            glideSendStorageAnswer =
                if (grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) "granted" else "refused"
        }
    }

    // "Send GlideSend" (Rust, ui.rs): the system share sheet with this app's own APK.
    fun shareGlideSendApp(fileName: String, chooserTitle: String) {
        AppSharer.share(this, fileName, chooserTitle)
    }

    fun glideSendAppShareAnswer(): String = AppSharer.answer

    // Settings › Diagnostics › Share (Rust, diag.rs): the log's copy through the share sheet.
    fun shareGlideSendLog(path: String, chooserTitle: String) {
        AppSharer.shareLog(this, path, chooserTitle)
    }

    // Settings → Save to (Rust, savefolder.rs): a folder picked with the system folder picker,
    // written through its document provider. The file calls come from Rust's worker threads.
    fun pickGlideSendSaveFolder() {
        if (::glideSendSaveFolder.isInitialized) glideSendSaveFolder.pick()
    }

    fun glideSendSaveFolderAnswer(): String =
        if (::glideSendSaveFolder.isInitialized) glideSendSaveFolder.answer else "none"

    fun glideSendSaveFolderUsable(tree: String): String = SaveFolder.usable(this, tree)

    fun keepOnlyGlideSendSaveFolders(trees: String): String = SaveFolder.keepOnly(this, trees)

    fun glideSendDocCreate(tree: String, path: String): String = SaveFolder.create(this, tree, path)

    fun glideSendDocRename(tree: String, from: String, to: String): String = SaveFolder.rename(this, tree, from, to)

    fun glideSendDocRemove(tree: String, path: String): String = SaveFolder.remove(this, tree, path)

    fun glideSendDocOpen(tree: String, path: String): String = SaveFolder.open(this, tree, path)

    fun glideSendDocList(tree: String): String = SaveFolder.list(this, tree)

    // A received text too long for the clipboard as text (Rust, platform.rs `copy_any_text`).
    fun glideSendCopyLongText(text: String): String = ClipText.copyAsFile(this, text)

    // Paste on the Devices page (Rust, shortcut.rs `copied_picture`), from a worker thread.
    fun glideSendCopiedPicture(): String = ImagePaste.copied(this)

    fun glideSendNotify(title: String, body: String, peer: String, how: String, answer: String, reply: String): String =
        Notifier.post(this, title, body, peer, how, answer, reply)

    fun glideSendRequestEnded(request: String) {
        request.toLongOrNull()?.let { Notifier.requestEnded(this, it) }
    }

    fun glideSendDocFree(tree: String): String = SaveFolder.freeSpace(this, tree)

    // A sent file opened again where it was picked, to forward it after a restart (Rust,
    // actions.rs `kept_source`).
    fun glideSendKeptHere(item: String): String = KeptFiles.here(this, item)

    fun glideSendKeptOpen(item: String): String = KeptFiles.open(this, item)

    // A photo's or a video's thumbnail for the chat (Rust, thumbs.rs), from Rust's worker threads.
    fun glideSendThumbnail(fd: String, video: String, size: String): String =
        Thumbnails.make(fd.toIntOrNull() ?: -1, video == "1", size.toIntOrNull() ?: 160)

    override fun onDestroy() {
        glideSendWaiting?.end()
        glideSendGoesOn = glideSendOwnsUi() &&
            (isChangingConfigurations || TransferForegroundService.outlivesScreen() || WaitingScreen.isOpen())
        multicastLock?.let { if (it.isHeld) it.release() }
        if (::glideSendBridge.isInitialized) {
            glideSendBridge.shutdown()
        }
        // A transfer may run over Fast Mode's network.
        if (::glideSendFastMode.isInitialized && !glideSendGoesOn) {
            glideSendFastMode.shutdown()
        }
        super.onDestroy()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        if (!glideSendOwnsUi()) return // It goes along when GlideSend opens afresh.
        if (::glideSendBridge.isInitialized) {
            glideSendBridge.handleIncomingShareIntent(intent)
        }
        Notifier.openChatFrom(intent)
        ReceiveTile.turnOnFrom(intent)
    }

    fun launchGlideSendMediaPicker() {
        if (::glideSendBridge.isInitialized) {
            glideSendBridge.launchMediaPicker()
        }
    }

    fun launchGlideSendFilePicker() {
        if (::glideSendBridge.isInitialized) {
            glideSendBridge.launchFilePicker()
        }
    }

    fun launchGlideSendFolderPicker() {
        if (::glideSendBridge.isInitialized) {
            glideSendBridge.launchFolderPicker()
        }
    }

    fun listGlideSendApps(): String =
        if (::glideSendBridge.isInitialized) glideSendBridge.listInstalledApps() else "[]"

    fun openGlideSendFolder(path: String, chooserTitle: String, failureMessage: String) {
        runOnUiThread { FolderOpener.open(this, path, chooserTitle, failureMessage) }
    }

    fun openGlideSendFile(path: String, name: String, chooserTitle: String, goneMessage: String, failureMessage: String) {
        FileOpener.open(this, path, name, chooserTitle, goneMessage, failureMessage)
    }

    fun startGlideSendTransferService() {
        runOnUiThread { TransferForegroundService.startForTransfer(this) }
    }

    fun stopGlideSendTransferService() {
        runOnUiThread { TransferForegroundService.stopForTransfer(this) }
    }

    fun glideSendTransferServiceRunning(): String =
        if (TransferForegroundService.isRunning()) "yes" else "no"

    // Whether the app is on screen: Rust's background loops slow down while it is not.
    fun glideSendInFront(): String = if (glideSendResumed) "yes" else "no"

    // How long the transfer wake lock was held since the app started, for the battery log.
    fun glideSendWakeLockMillis(): String = TransferForegroundService.wakeLockMillis().toString()

    // How the app's earlier runs ended, as Android kept it, for the diagnostic log.
    fun glideSendEarlierExits(since: String): String = CrashNote.earlierExits(this, since.toLongOrNull() ?: 0L)

    // Settings › Other › Updates: the downloaded APK to the system installer, if it is GlideSend
    // signed with this app's key.
    fun glideSendInstallUpdate(path: String): String = Updater.install(this, path)

    // The app that installed GlideSend: Settings › Other › Updates is hidden when a store did.
    fun glideSendInstaller(): String = Updater.installer(this)

    fun updateGlideSendTransferNotice(direction: String, title: String, text: String, details: String, permille: String, turnOff: String, exit: String, chat: String) {
        // "send" / "receive" while bytes move; "send-wait" / "receive-wait" otherwise.
        val notice = TransferForegroundService.Notice(
            sending = direction.startsWith("send"),
            moving = direction == "send" || direction == "receive",
            title = title,
            text = text,
            details = details,
            permille = permille.toIntOrNull() ?: -2,
            turnOff = turnOff,
            exit = exit,
            chat = chat,
        )
        runOnUiThread { TransferForegroundService.update(this, notice) }
    }

    fun startGlideSendFastMode(name: String, passphrase: String, band: String) {
        runOnUiThread {
            if (::glideSendFastMode.isInitialized) glideSendFastMode.create(name, passphrase, band)
        }
    }

    fun queryGlideSendFastMode() {
        runOnUiThread {
            if (::glideSendFastMode.isInitialized) glideSendFastMode.queryGroup()
        }
    }

    fun stopGlideSendFastMode() {
        runOnUiThread {
            if (::glideSendFastMode.isInitialized) glideSendFastMode.remove()
        }
    }

    fun glideSendWifiFrequency(): String =
        if (::glideSendFastMode.isInitialized) glideSendFastMode.wifiFrequency().toString() else "0"

    fun joinGlideSendFastMode(name: String, passphrase: String) {
        runOnUiThread {
            if (::glideSendFastMode.isInitialized) glideSendFastMode.join(name, passphrase)
        }
    }

    fun queryGlideSendFastLink() {
        runOnUiThread {
            if (::glideSendFastMode.isInitialized) glideSendFastMode.queryLink()
        }
    }

    fun leaveGlideSendFastMode() {
        runOnUiThread {
            if (::glideSendFastMode.isInitialized) glideSendFastMode.leave()
        }
    }
"""
    # Opt-in for debugging the page with chrome://inspect (never in a build for users).
    if os.environ.get("GLIDESEND_WEBVIEW_DEBUG") == "1":
        hook_methods += """
    override fun onWebViewCreate(webView: android.webkit.WebView) {
        android.webkit.WebView.setWebContentsDebuggingEnabled(true)
    }
"""
    if "{" not in src[src.find("class MainActivity") :]:
        src = src.rstrip() + " {\n" + hook_methods + "}\n"
    else:
        last_brace = src.rfind("}")
        src = src[:last_brace] + hook_methods + "\n}\n"

    main_kt_path.write_text(src, encoding="utf-8")


WEBVIEW_MARKER = "ImagePaste.wrap"
WEBVIEW_INPUT = """
    // GlideSend: keyboards may paste pictures into the message field (ImagePaste.kt).
    override fun onCreateInputConnection(outAttrs: android.view.inputmethod.EditorInfo): android.view.inputmethod.InputConnection? =
        dev.glidesend.app.ImagePaste.wrap(context, outAttrs, super.onCreateInputConnection(outAttrs))

    // GlideSend: the page needs nothing from the internet, yet Android's web view describes each
    // text field to Google (content-autofill.googleapis.com) to learn what could fill it, and has
    // no setting against that. So whatever it asks of another machine goes to a port of this
    // device where nothing can listen. Addresses of the device itself are reached as before.
    init {
        if (WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE)) {
            androidx.webkit.ProxyController.getInstance().setProxyOverride(
                androidx.webkit.ProxyConfig.Builder().addProxyRule("127.0.0.1:1").build(),
                { it.run() },
                {},
            )
        }
    }
"""


def patch_rust_webview(kt_path: Path) -> None:
    """Lets the keyboard paste pictures (Wry's RustWebView asks ImagePaste for its input
    connection) and keeps the page off the internet. Wry writes RustWebView.kt during the Rust
    build, before this script runs."""
    src = kt_path.read_text(encoding="utf-8")
    if WEBVIEW_MARKER in src:
        return
    head = re.search(r"class RustWebView\([^)]*\)\s*:\s*WebView\(context\)\s*\{", src)
    if head is None:
        raise RuntimeError(f"RustWebView class not found in {kt_path}")
    kt_path.write_text(src[: head.end()] + WEBVIEW_INPUT + src[head.end() :], encoding="utf-8")


WRY_ACTIVITY_MARKER = "glideSendOwnsUi"
WRY_ACTIVITY_HOOKS = """
    /** GlideSend: false for an activity made while the UI belongs to an earlier one. */
    open fun glideSendOwnsUi(): Boolean = true

    /** GlideSend: whether the UI ends with this activity; else it runs on without a screen. */
    open fun glideSendUiEnds(): Boolean = true
"""


def patch_wry_activity(kt_path: Path) -> None:
    """Lets MainActivity (above) keep tao and wry from hearing of an activity: of a second one, and
    of the end of the first one while the UI goes on. `destroy` has Dioxus end the process, and
    `onActivityDestroy` has wry drop the reference that every JNI call goes through; without them
    both stay as they are while the app is in the background. Wry writes WryActivity.kt during the
    Rust build. Every call must be found: a missed one would start the UI twice, or end it."""
    src = kt_path.read_text(encoding="utf-8")
    if WRY_ACTIVITY_MARKER in src:
        return

    def once(old: str, new: str) -> None:
        nonlocal src
        if src.count(old) != 1:
            raise RuntimeError(f"{old!r} found {src.count(old)} times in {kt_path}")
        src = src.replace(old, new)

    indent = "\n        "
    for call in ("create(this)", "start()", "resume()", "pause()", "stop()", "save()", "memory()", "focus(hasFocus)"):
        once(f"{indent}{call}\n", f"{indent}if (glideSendOwnsUi()) {call}\n")
    for call in ("destroy()", "onActivityDestroy()"):
        once(f"{indent}{call}\n", f"{indent}if (glideSendOwnsUi() && glideSendUiEnds()) {call}\n")
    once("if (handleBackNavigation &&", "if (glideSendOwnsUi() && handleBackNavigation &&")
    once("abstract class WryActivity : AppCompatActivity() {\n",
         "abstract class WryActivity : AppCompatActivity() {" + WRY_ACTIVITY_HOOKS + "\n")
    kt_path.write_text(src, encoding="utf-8")


def main() -> None:
    if len(sys.argv) != 4:
        print("Usage: patch_android_project.py <repo_root> <generated_src_main_or_gradle_dir> <abi>")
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

    copy_resources(repo_root, src_main)
    patch_manifest(src_main / "AndroidManifest.xml")
    # src/main sits in the Gradle module (app/), next to build.gradle.kts and proguard-rules.pro.
    patch_gradle(src_main.parent.parent, sys.argv[3])

    for main_kt in list(src_main.rglob("MainActivity.kt")):
        patch_main_activity(main_kt)

    webviews = list(src_main.rglob("RustWebView.kt"))
    if not webviews:
        raise FileNotFoundError(f"RustWebView.kt not found under {src_main} (build the Rust library first)")
    for webview_kt in webviews:
        patch_rust_webview(webview_kt)

    wry_activities = list(src_main.rglob("WryActivity.kt"))
    if not wry_activities:
        raise FileNotFoundError(f"WryActivity.kt not found under {src_main} (build the Rust library first)")
    for wry_kt in wry_activities:
        patch_wry_activity(wry_kt)

    print(f"[OK] Patched Android src/main at {src_main}")


if __name__ == "__main__":
    main()
