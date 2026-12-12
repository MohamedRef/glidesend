"""Regression checks for the manifest after the same patch used by android-bundle.sh."""

from pathlib import Path
import shutil
import tempfile
import unittest
import xml.etree.ElementTree as ET

from patch_android_project import patch_manifest

MAIN = Path(__file__).resolve().parents[1] / "android/gradle/app/src/main"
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


if __name__ == "__main__":
    unittest.main()
