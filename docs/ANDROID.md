# Building GlideSend for Android

GlideSend builds an APK for Android 7.0 or later, for one processor at a time: 64-bit ARM
(`arm64-v8a`, the default) or, with `GLIDESEND_ANDROID_ABI=armeabi-v7a`, 32-bit ARM phones
(add the Rust target `armv7-linux-androideabi`). The app ID is
`dev.glidesend.app`. The build uses the workspace version for Android’s version name and
computes its version code as `(major × 10000 + minor × 100 + patch) × 10` plus a digit for the
processor: 1 for 32-bit ARM, 2 for 64-bit ARM, 3 for x86-64. So 1.9.1 is 109011 and 109012. A store
can then hold both APKs, and offers a phone that runs both the 64-bit one.

Install OpenJDK 21, Gradle 9.1.0, Python 3, Rustup and the Android SDK command-line tools.
Set `JAVA_HOME` and `ANDROID_HOME` for your installation, then run these commands from the
repository root.

```sh
sdkmanager "platforms;android-35" "build-tools;35.0.0" "ndk;29.0.14206865"
rustup target add aarch64-linux-android
cargo install cargo-ndk --version 4.1.2 --locked
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/29.0.14206865"
./scripts/android-bundle.sh
```

The script builds the native library from `Cargo.lock`, generates Wry’s Kotlin bindings, applies
GlideSend’s Android resources and compiles the APK with the installed Gradle executable. Set
`GLIDESEND_GRADLE` to a specific Gradle executable path if needed.

The unsigned release APK is at
`target/android/app/build/outputs/apk/release/app-release-unsigned.apk`. Use
`GLIDESEND_GRADLE_TASK=assembleDebug ./scripts/android-bundle.sh` for an APK signed with your
local debug key. To build a local release signed with an existing key, set
`ANDROID_KEYSTORE_PATH`, `ANDROID_KEY_ALIAS` and `ANDROID_KEYSTORE_PASS`. The signed release
is copied to `dist/android/`.

## F-Droid packaging

F-Droid builds GlideSend from the tagged source with the [recipe](../packaging/fdroid/dev.glidesend.app.yml)
and compares its two APKs, for 64- and 32-bit ARM, with the signed ones of the GitHub release. When
they match byte for byte (a [reproducible build](https://f-droid.org/docs/Reproducible_Builds/)), F-Droid ships
the APK signed with our key, so a copy from GitHub and a copy from F-Droid update each other.

What keeps the builds the same:
- `scripts/android-bundle.sh` renames the checkout and `$CARGO_HOME` in Rust's source paths
  (`--remap-path-prefix`), which are the only differences between two machines.
- The Rust toolchain (`rust-toolchain.toml`), NDK 29.0.14206865, cargo-ndk (the version in
  `release.yml`), Gradle 9.1.0 (`android/gradle/gradle/wrapper/gradle-wrapper.properties`) and
  JDK 21 are the same in both places.
- The release APK is signed with `apksigner --alignment-preserved --v1-signing-enabled false`,
  so it is the unsigned APK plus the signing block only. F-Droid moves that block onto its own
  build (apksigcopier); a v1 signature or re-padded entries would make that fail.
- `android/gradle/app/build.gradle.kts` holds the release's number (10901 for 1.9.1), which
  `scripts/release.sh` moves; F-Droid's update check reads it there and the version from
  `Cargo.toml`, works out both version codes (`VercodeOperation`), then builds each new
  `vMAJOR.MINOR.PATCH` tag on its own.

A copy installed by an F-Droid client has no Settings › Other › Updates (`update::offered`): the
store updates it. Fastlane supplies the listing text, pictures and What's new.

To check a release before F-Droid does: build the tag in another folder with another
`CARGO_HOME`, then run `apksigcopier compare <release.apk> --unsigned <app-release-unsigned.apk>`
(`pip install apksigcopier`, with build-tools' `apksigner` on the `PATH`).
