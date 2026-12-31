"""Regression checks for the manifest after the same patch used by android-bundle.sh."""

from pathlib import Path
import re
import shutil
import tempfile
import unittest
import xml.etree.ElementTree as ET

from patch_android_project import (
    PROGUARD_RULES,
    patch_main_activity,
    patch_manifest,
    patch_rust_webview,
    patch_wry_activity,
)

ROOT = Path(__file__).resolve().parents[1]
MAIN = ROOT / "android/gradle/app/src/main"
ANDROID = "{http://schemas.android.com/apk/res/android}"


class AndroidManifestTest(unittest.TestCase):
    def setUp(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "AndroidManifest.xml"
            shutil.copyfile(MAIN / path.name, path)
            patch_manifest(path)
            self.manifest = ET.parse(path)

    def test_cleartext_only_for_the_webview_loopback_address(self):
        app = self.manifest.find("application")
        self.assertEqual(app.get(ANDROID + "usesCleartextTraffic"), "false")
        self.assertEqual(app.get(ANDROID + "networkSecurityConfig"), "@xml/network_security_config")
        config = ET.parse(MAIN / "res/xml/network_security_config.xml")
        self.assertEqual(config.find("base-config").get("cleartextTrafficPermitted"), "false")
        (exception,) = config.findall(".//domain-config")
        self.assertEqual(exception.get("cleartextTrafficPermitted"), "true")
        (domain,) = exception.findall("domain")
        self.assertEqual(domain.text, "127.0.0.1")
        self.assertEqual(domain.get("includeSubdomains", "false"), "false")

    def test_folder_and_launcher_queries_survive_patching(self):
        intents = self.manifest.findall("queries/intent")
        self.assertEqual(len(intents), 3)
        folders = {
            (i.find("data").get(ANDROID + "scheme"), i.find("data").get(ANDROID + "mimeType"))
            for i in intents if i.find("action").get(ANDROID + "name") == "android.intent.action.VIEW"
        }
        self.assertEqual(folders, {("content", "vnd.android.document/directory"), ("content", "resource/folder")})
        self.assertTrue(any(
            i.find("action").get(ANDROID + "name") == "android.intent.action.MAIN"
            and i.find("category").get(ANDROID + "name") == "android.intent.category.LAUNCHER"
            for i in intents
        ))

    def test_launcher_entries_name_the_share_sheet_devices(self):
        aliases = self.manifest.findall("application/activity-alias")
        self.assertEqual(len(aliases), 3)
        for alias in aliases:
            (shortcuts,) = [m for m in alias.findall("meta-data") if m.get(ANDROID + "name") == "android.app.shortcuts"]
            self.assertEqual(shortcuts.get(ANDROID + "resource"), "@xml/glidesend_share_targets")
        targets = ET.parse(MAIN.parents[3] / "res/xml/glidesend_share_targets.xml")
        (target,) = targets.findall("share-target")
        main = self.manifest.find("application/activity")
        self.assertEqual(target.get(ANDROID + "targetClass"), main.get(ANDROID + "name"))
        self.assertEqual(target.find("category").get(ANDROID + "name"), "dev.glidesend.app.category.SHARE_TARGET")

    def test_receive_tile_is_bound_only_by_the_system(self):
        (tile,) = [
            s for s in self.manifest.findall("application/service")
            if s.get(ANDROID + "name") == "dev.glidesend.app.ReceiveTile"
        ]
        self.assertEqual(tile.get(ANDROID + "permission"), "android.permission.BIND_QUICK_SETTINGS_TILE")
        self.assertEqual(tile.get(ANDROID + "label"), "@string/tile_receive")
        self.assertEqual(
            tile.find("intent-filter/action").get(ANDROID + "name"),
            "android.service.quicksettings.action.QS_TILE",
        )

    def test_old_androids_may_save_into_download(self):
        self.assertEqual(self.manifest.find("application").get(ANDROID + "requestLegacyExternalStorage"), "true")
        (storage,) = [
            p for p in self.manifest.findall("uses-permission")
            if p.get(ANDROID + "name") == "android.permission.WRITE_EXTERNAL_STORAGE"
        ]
        self.assertEqual(storage.get(ANDROID + "maxSdkVersion"), "29")

    def test_every_private_folder_with_received_or_opened_files_is_shared(self):
        paths = ET.parse(ROOT / "android/res/xml/glidesend_shared_files.xml")
        shared = {p.get("path") for p in paths.findall("files-path")}
        self.assertLessEqual({"glidesend/downloads/", "glidesend/opened/", "glidesend/pasted/"}, shared)


# WryActivity.kt as wry 0.53.5 writes it, its calls into tao and wry only.
WRY_ACTIVITY = """package dev.dioxus.main

abstract class WryActivity : AppCompatActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        create(this)
    }
""" + "".join(
    f"""
    override fun {name}({args}) {{
        super.{name}({given})
        {calls}
    }}
"""
    for name, args, given, calls in [
        ("onStart", "", "", "start()"),
        ("onResume", "", "", "resume()"),
        ("onPause", "", "", "pause()"),
        ("onStop", "", "", "stop()"),
        ("onWindowFocusChanged", "hasFocus: Boolean", "hasFocus", "focus(hasFocus)"),
        ("onSaveInstanceState", "outState: Bundle", "outState", "save()"),
        ("onDestroy", "", "", "destroy()\n        onActivityDestroy()"),
        ("onLowMemory", "", "", "memory()"),
    ]
) + """
    override fun onKeyDown(keyCode: Int, event: KeyEvent?): Boolean {
        if (handleBackNavigation && keyCode == KeyEvent.KEYCODE_BACK && mWebView.canGoBack()) {
            return true
        }
        return super.onKeyDown(keyCode, event)
    }

    private external fun create(activity: WryActivity)
}
"""


class ActivityTest(unittest.TestCase):
    def patched(self, name, source, patch):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / name
            path.write_text(source, encoding="utf-8")
            patch(path)
            once = path.read_text(encoding="utf-8")
            patch(path)
            self.assertEqual(path.read_text(encoding="utf-8"), once, "patching again changes nothing")
            return once

    def test_the_ui_hears_only_of_its_own_activity_and_ends_only_when_it_should(self):
        kotlin = self.patched("WryActivity.kt", WRY_ACTIVITY, patch_wry_activity)
        for call in ("create(this)", "start()", "resume()", "pause()", "stop()", "save()", "memory()", "focus(hasFocus)"):
            self.assertIn(f"        if (glideSendOwnsUi()) {call}\n", kotlin)
        for call in ("destroy()", "onActivityDestroy()"):
            self.assertIn(f"        if (glideSendOwnsUi() && glideSendUiEnds()) {call}\n", kotlin)
        self.assertIn("if (glideSendOwnsUi() && handleBackNavigation &&", kotlin)

    def test_a_changed_wry_stops_the_build(self):
        with self.assertRaises(RuntimeError):
            self.patched("WryActivity.kt", WRY_ACTIVITY.replace("onActivityDestroy()", "ended()"), patch_wry_activity)

    def test_the_page_has_no_way_to_the_internet(self):
        page = "class RustWebView(context: Context, val id: String): WebView(context) {\n}\n"
        kotlin = self.patched("RustWebView.kt", page, patch_rust_webview)
        self.assertEqual(kotlin.count("setProxyOverride("), 1)
        # Port 1, where Android lets no app listen, and no rule that lets anything out directly.
        self.assertEqual(re.findall(r"\.add\w+\([^)]*\)", kotlin), ['.addProxyRule("127.0.0.1:1")'])

    def test_every_method_rust_calls_is_there_and_kept(self):
        source = (MAIN / "kotlin/dev/dioxus/main/MainActivity.kt").read_text(encoding="utf-8")
        kotlin = self.patched("MainActivity.kt", source, patch_main_activity)
        called = set()
        for rust in (ROOT / "crates/glidesend-app/src").rglob("*.rs"):
            called.update(re.findall(r'"(\w*GlideSend\w*|glideSend\w+)"', rust.read_text(encoding="utf-8")))
        called = {name for name in called if name[0].islower()}
        self.assertIn("glideSendRequestEnded", called)
        for name in called:
            self.assertIn(f"fun {name}(", kotlin)
            self.assertIn(f" {name}(", PROGUARD_RULES)


if __name__ == "__main__":
    unittest.main()
