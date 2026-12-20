# Lightdown Android

Build from this directory with JDK 21, the Android SDK (platform 36 and build tools 36), an Android NDK and Rust. Set `ANDROID_HOME` to the SDK directory and `ANDROID_NDK_HOME` to the installed NDK directory. The build was checked with NDK 28.2.13676358.

```sh
export ANDROID_NDK="$ANDROID_NDK_HOME"
export ANDROID_NDK_ROOT="$ANDROID_NDK_HOME"
rustup target add aarch64-linux-android
cargo install cargo-ndk --version 4.1.2 --locked
./gradlew assembleDebug
```

The debug APK is `build/outputs/apk/debug/Lightdown-debug.apk`. It targets ARM64 by default and requires Android 9 (API 28) or newer. For an x86-64 emulator install the Rust target `x86_64-linux-android` and pass `-Pabi=x86_64` to Gradle. On Windows use `gradlew.bat`.

The Slint Material interface uses `NativeActivity`. The private identity key is stored under `AndroidApp::internal_data_path()`. Uninstalling or clearing app data removes the key.

Choose multiple files or a directory in the system picker. The activity reads content URIs into private temporary files and Rust imports them into its disk-backed store. Allow space for both copies during import. The published snapshot is independent of subsequent source edits and deletions. Stop sharing and choose again to update it.

Downloads are verified in private storage before the system picker opens. Choose a destination for a single file or a folder for a batch. Existing names in a destination folder cause an error. Run the app in the foreground while sharing or transferring.
