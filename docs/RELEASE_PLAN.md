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

F-Droid reviews public source and builds the APK itself. The [Android build guide](ANDROID.md)
and [candidate recipe](../packaging/fdroid/dev.glidesend.app.yml) describe the unsigned build.
Fastlane supplies the listing text, images and release notes.

1. Publish the public source and tag the approved release.
2. Update the candidate metadata to the released version, using the tag and its Android version code.
3. Run the F-Droid linter, scanner and test build against that tag.
4. Open a packaging request or an fdroiddata merge request after checking the eligibility
   criteria. The policy asks for three months of active public development unless an
   exception applies.
5. Explain the user-facing reasons to include GlideSend alongside other LocalSend-compatible
   apps. GlideSend offers an Android-hosted direct Wi-Fi link, chats for each device, and
   resumable GlideSend transfers.

Start with F-Droid signing for the F-Droid channel unless the project establishes a reproducible
build that supports using the upstream signing key. APKs signed by different keys do not update
each other in place.

[Inclusion policy](https://f-droid.org/docs/Inclusion_Policy/) ·
[Submission guide](https://f-droid.org/docs/Submitting_to_F-Droid_Quick_Start_Guide/) ·
[Reproducible builds](https://f-droid.org/docs/Reproducible_Builds/)

## Publishing a release

1. Merge the release's pull requests. Then, on main, run `scripts/release.sh` with the Android
   key's environment loaded. It moves the version, writes What's new, and builds the signed
   APKs (64- and 32-bit ARM) and the Mac apps (Apple silicon and Intel). Merge the version
   change through its own pull request.
2. Tag the merged commit (`vX.Y.Z`, annotated). The tag's CI run builds the Windows and Linux
   packages.
3. Put every file of the release in one folder: the APKs, the `.dmg` files, and the CI
   artifacts. Then run `scripts/sign-release.sh <folder>`. It writes `SHA256SUMS`, signs it and
   each Linux package with the GlideSend release key (`~/.glidesend/gpg-release.env`), and
   checks the signatures against `docs/glidesend-release-key.asc`.
4. `gh release create vX.Y.Z <folder>/*` with the changelog's entry as the notes.

The release key (Ed25519, fingerprint `A049 559F 2485 79B3 3026  08ED 86FC 09CF 19FA 44C3`)
and its revocation certificate are in `~/.glidesend/gnupg`. Keep a copy of `~/.glidesend`
somewhere safe: it also holds the Android key, and a lost key cannot sign the next release.

## Desktop distribution

The [Linux build guide](LINUX.md) covers Debian, RPM, AppImage and portable tar packages. Before
making Linux releases generally available, test discovery, transfers, folder selection and
notifications on Ubuntu and an RPM-based distribution. For Windows, run the checks in the
[Windows build guide](WINDOWS.md) before making the preview generally available.
