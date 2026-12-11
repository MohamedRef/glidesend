# Building GlideSend for Android

GlideSend builds an APK for Android 7.0 or later, for one processor at a time: 64-bit ARM
(`arm64-v8a`, the default) or, with `GLIDESEND_ANDROID_ABI=armeabi-v7a`, 32-bit ARM phones
(add the Rust target `armv7-linux-androideabi`). The app ID is
`dev.glidesend.app`. The build uses the workspace version for Android’s version name and
computes its version code as `major × 10000 + minor × 100 + patch`.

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

The [candidate recipe](../packaging/fdroid/dev.glidesend.app.yml) uses the unsigned build and
localized Fastlane metadata. It targets version 1.0.0, the 64-bit ARM APK. Before
submission, replace its version, version code and tag with the approved public release and run
`fdroid lint`, `fdroid scanner` and `fdroid build --test` from an fdroiddata checkout with the
recipe in `metadata/`. F-Droid needs access to the tagged source on GitHub.

For a review request, describe the direct Wi-Fi QR workflow, per-device chat history and
resumable GlideSend transfers. Check the [inclusion policy](https://f-droid.org/docs/Inclusion_Policy/)
and follow the [submission guide](https://f-droid.org/docs/Submitting_to_F-Droid_Quick_Start_Guide/).
