# Release plan

GlideSend is at version 0.5.29. The planned first public release is 1.0.0. Android and macOS
have been used on physical devices. The Linux workflow builds and tests packages on x86-64
and ARM64 runners. The Windows workflow builds portable preview packages for x64 and ARM64.

## Before publishing

- Review the source, screenshots, license notices and commit history. Publish the GitHub
  repository after owner approval.
- Keep the existing Android app ID, `dev.glidesend.app`, unless the owner chooses to change it
  before publication. Changing it creates a separate installation on devices.
- Test transfers over wired networks and guest Wi-Fi, Android picker and notification behavior,
  low storage, interrupted transfers, and the Linux app on a physical desktop.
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

## Desktop distribution

The [Linux build guide](LINUX.md) covers Debian, RPM, AppImage and portable tar packages. Before
making Linux releases generally available, test discovery, transfers, folder selection and
notifications on Ubuntu and an RPM-based distribution. For Windows, run the checks in the
[Windows build guide](WINDOWS.md) before making the preview generally available.
