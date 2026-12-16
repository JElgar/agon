# Native mobile development

The apps open on a four-a-side football team builder. Both load the same eight
sample players, call the Rust planner with seed 1 and increment the seed on
each shuffle. No account, server, API keys or web build are needed.

Run commands from the repository root. Use stable Rust with rustup (the
workspace uses edition 2024), Python 3.9+ and Bash on Linux or macOS.

## Shared code

| Path | Responsibility |
| --- | --- |
| `agon_core` | Existing platform-independent planner, ratings and solver |
| `agon_core_mobile` | UniFFI records, errors and a two-side `autoAssign` adapter |
| `agon_design` | Light and dark colors, dimensions, type styles and bundled fonts |
| `agon_mobile_tests` | Input roster and expected teams for the first two draws |
| `agon_android` | Android 10+ Compose app and instrumentation tests |
| `agon_ios` | iOS 17+ SwiftUI app and XCUITests |

```sh
cargo test --locked -p agon_core -p agon_core_mobile
cargo fmt -p agon_core_mobile --check
cargo clippy --locked -p agon_core_mobile --all-targets -- -D warnings
python3 agon_design/generate.py --check
agon_core_mobile/generate.sh
```

The last command builds the host library and matching UniFFI CLI from the
workspace lockfile. It writes ignored files under `agon_ios/generated` and
`agon_android/generated/kotlin`. Run the platform's prepare script after
changing Rust, UniFFI configuration or the lockfile. It generates both
interfaces and builds the corresponding native libraries. The CLI feature
is only enabled for the host build. Keep UI state and presentation in the
apps so other clients can reuse the same Rust crate.

The sample uses first names as unique IDs. The bridge accepts rated players
and returns two ordered lists of IDs and average ratings. The screens use
`input/roster.json`. Only tests read `expected/draws.json`, whose outer
array follows seed order starting at 1. Within each draw the Blues come
first and the Reds second. Review changes in the core solver or the seed
before updating these expectations.

## Android

Install JDK 17, Android Studio or the Android command-line tools, and set
`ANDROID_HOME` to your SDK directory. Put the SDK's `cmdline-tools/latest/bin`
and `platform-tools` on PATH. The Gradle wrapper pins Gradle and verifies
the distribution checksum.

```sh
sdkmanager "platform-tools" "platforms;android-35" "build-tools;35.0.1" "ndk;27.2.12479018"
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/27.2.12479018"
rustup target add aarch64-linux-android x86_64-linux-android
cargo install cargo-ndk --version 4.1.2 --locked
agon_android/prepare.sh
agon_android/gradlew -p agon_android assembleDebug assembleDebugAndroidTest lintDebug
```

Open `agon_android` in Android Studio and run the app, or use the commands
below with a connected arm64-v8a device or an x86_64 or arm64-v8a emulator
(API 29 or newer). The debug APK is in `agon_android/app/build/outputs/apk/debug/`.

```sh
agon_android/gradlew -p agon_android installDebug
adb shell am start -n app.agon/.MainActivity
agon_android/gradlew -p agon_android connectedDebugAndroidTest
```

## iOS

Use macOS with Xcode 15 or later, an iOS 17+ simulator runtime and XcodeGen.
Select the installed Xcode as the active developer directory.

```sh
brew install xcodegen
rustup target add aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios
agon_ios/prepare.sh
open agon_ios/Agon.xcodeproj
```

The script builds the device and host-architecture simulator libraries,
then generates the Xcode project from `agon_ios/project.yml`. Edit the spec
and rerun the script after changing project settings, adding source files
or switching host architecture. Choose the Agon scheme and an iPhone
simulator. Use **Run** to launch and **Test** to run XCUITests. Physical
devices require your own development team and signing settings.

For a terminal build and test, choose a UDID from the device list.

```sh
xcrun simctl list devices available
xcodebuild test -project agon_ios/Agon.xcodeproj -scheme Agon \
  -destination 'platform=iOS Simulator,id=REPLACE_WITH_UDID'
```

## Design and checks

Edit `agon_design/tokens.json`, run `python3 agon_design/generate.py` and
commit the updated `Design.swift` and `Design.kt`. Color pairs are in
light, dark order. The cream, Agon blue, terracotta, wordmark and 20-point
cards follow `agon_ui/src/index.css`. The native dark palette uses navy.
Both launcher icons use the existing [Agon artwork](../agon_garmin_app/resources/drawables/launcher_icon.svg).
Both apps follow system appearance and stack the teams at large text sizes.

The static TTFs under `agon_design/res/font` are instances of the Google
Fonts families [Fraunces](https://github.com/google/fonts/tree/main/ofl/fraunces)
(italic 600, optical size 32), [DM Sans](https://github.com/google/fonts/tree/main/ofl/dmsans)
(500, optical size 16) and [Bricolage Grotesque](https://github.com/google/fonts/tree/main/ofl/bricolagegrotesque)
(700, optical size 32). Both apps package the SIL Open Font Licenses from
`agon_design/licenses`.

[Native mobile CI](../.github/workflows/mobile.yml) runs on relevant pull
requests, pushes to main and manual dispatch. It checks tokens and Rust,
assembles Android and runs Compose tests in an API 35 emulator, and builds
and tests iOS on a macOS runner. Both UI suites check player membership
before and after tapping **Shuffle teams**.
