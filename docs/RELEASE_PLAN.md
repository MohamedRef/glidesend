# Release plan

GlideSend 1.0.0 is the first public release. Later releases follow the same steps.
Use the platform build guides to reproduce packages from the commit selected for release.
Record the source commit, target architecture, package checksum, and test environment for each
candidate. [Android](ANDROID.md) · [Linux](LINUX.md) · [Windows](WINDOWS.md)

## Release coverage targets

Use LocalSend 1.19.0 as the reference for mobile and desktop distribution, and ArtCraft
0.41.1 as the reference for Linux packaging. The table lists the formats to work toward.
Record the outcome of each build and runtime check against the selected release commit.
[LocalSend release](https://github.com/localsend/localsend/releases/tag/v1.19.0) ·
[ArtCraft release](https://github.com/storytold/artcraft/releases/tag/artcraft-v0.41.1)

| Platform | Target coverage | Release checks |
|---|---|---|
| Android | ARM64, ARMv7, and x86-64 APKs, plus F-Droid and Google Play candidates | ABI and version checks, installation, file picker, background transfers, and channel signing |
| macOS | Apple silicon and Intel disk images | Application and Share extension launches, signature verification, and notarization for public distribution |
| Linux | x86-64 and ARM64 Debian, RPM, AppImage, portable, Flatpak, and Arch packages. RISC-V Debian, RPM, and portable packages. | Architecture, install or extraction, launch, and transfers on representative distributions |
| Windows | x64, ARM64 and x86 portable ZIPs, and installers | Installation, launch, transfers with WebView2, and uninstall on matching Windows systems |
| iOS | App Store candidate after the iOS port | Simulator and device tests for local-network discovery, file access, and app lifecycle |

## Before publishing

- Review the source, screenshots, license notices and commit history. Publish the GitHub
  repository after owner approval.
- Keep the existing Android app ID, `dev.glidesend.app`, unless the owner chooses to change it
  before publication. Changing it creates a separate installation on devices.
- Test transfers over wired networks and guest Wi-Fi. Include Android picker and notification
  behavior, low storage, interrupted transfers, and launch and transfer checks on the supported
  desktop systems.
- Add English and Arabic release notes before cutting the release. Version 1.0.0 uses Android
  version code 10000. The release script builds the signed APK and macOS app from the same source.
- Save the Android signing key separately from the source. Use the same key for later releases
  distributed through the same channel. macOS distribution outside local testing also needs a
  decision about Developer ID signing and notarization.

## F-Droid

F-Droid builds the APK from the tagged source and, when it matches the signed GitHub APK byte
for byte, ships ours, signed with our key (see the [Android build guide](ANDROID.md#f-droid-packaging)
and the [recipe](../packaging/fdroid/dev.glidesend.app.yml)). Fastlane supplies the listing
text, images and release notes.

1. Release as usual. F-Droid's update check finds the tag and builds it.
2. Before the first submission, and whenever the Android build changes, build the tag in another
   folder and compare it with the release APK (see the build guide).
3. First submission: add the recipe to `metadata/` in a fork of fdroiddata and open a merge
   request; its CI runs `fdroid lint`, the scanner and the build.
4. Explain the user-facing reasons to include GlideSend alongside other LocalSend-compatible
   apps. GlideSend offers an Android-hosted direct Wi-Fi link, chats for each device, and
   resumable GlideSend transfers.

If a later release stops matching, F-Droid skips that version until a release matches again.
APKs signed by different keys do not update each other in place.

[Inclusion policy](https://f-droid.org/docs/Inclusion_Policy/) ·
[Submission guide](https://f-droid.org/docs/Submitting_to_F-Droid_Quick_Start_Guide/) ·
[Reproducible builds](https://f-droid.org/docs/Reproducible_Builds/)

## Publishing a release

GitHub builds, signs and publishes every release (`.github/workflows/release.yml`). Nothing is
built on a maintainer's computer, and nobody pushes a tag: the release creates `vX.Y.Z` itself.

1. Write the version's entry in `CHANGELOG.md`, and its What's new in
   `fastlane/metadata/android/{en-US,en-IN,ar}/changelogs/<number>.txt` (10901 for 1.9.1).
2. Run `scripts/release.sh patch|minor|major`. It moves the version in `Cargo.toml` and
   `Cargo.lock` (and its number in the Gradle project), and copies the What's new to the file
   names F-Droid looks for. Merge that through a pull request titled `chore(release): X.Y.Z`.
3. The squashed `chore(release): …` commit on main starts the release run. (Pushing a tag
   `vX.Y.Z`, or running the workflow by hand with "publish" on, does the same.) It builds 15
   packages:
   - signed APKs for 64- and 32-bit ARM;
   - Mac apps for Apple silicon and Intel, signed with the GlideSend certificate;
   - Windows ZIPs for x64, ARM64 and x86;
   - Linux `.deb`, `.rpm`, AppImage and tarball for x86-64 and ARM64.

   It then signs `SHA256SUMS` and each Linux package with the GlideSend release key (OpenPGP),
   and publishes the release with notes from `scripts/release-notes.py`, creating the tag
   `vX.Y.Z` on that commit. A pushed tag must match the version in `Cargo.toml`, or the run
   stops; a version that already has a release is not published again.

**Dry run.** Starting the workflow by hand (Actions › GlideSend CI › Run workflow) does all of
the above except publishing. It keeps the signed files and the notes as the `release-dry-run`
artifact.

**Keys.** The signing keys live in the repository's Actions secrets. Only runs from a version
tag or started by hand can reach them; pull requests build unsigned.

| Secret | What it holds |
|---|---|
| `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASS`, `ANDROID_KEY_ALIAS` | the Android key |
| `MACOS_P12_BASE64`, `MACOS_P12_PASS` | the Mac certificate |
| `GPG_PRIVATE_KEY`, `GPG_PASSPHRASE` | the release key, Ed25519, fingerprint `A049 559F 2485 79B3 3026  08ED 86FC 09CF 19FA 44C3` |

The originals are in `~/.glidesend` on the maintainer's Mac, with the GPG key's revocation
certificate. `scripts/set-release-secrets.sh` copies them into the secrets again after a
change. Keep a copy of `~/.glidesend` somewhere safe: a lost Android key cannot sign the next
update.

## Desktop distribution

The [Linux build guide](LINUX.md) covers Debian, RPM, AppImage and portable tar packages. Before
making Linux releases generally available, test discovery, transfers, folder selection and
notifications on Ubuntu and an RPM-based distribution. For Windows, run the checks in the
[Windows build guide](WINDOWS.md) before making the preview generally available.
