# Native mobile development

The apps open on Feed with a sample season, upcoming matches and results.
Tap a card for a read-only match preview. Profile shows the same season
broken down by sport. Use the top-right **Preview data** menu to try an
empty season, a loading state or a failed load. **Retry** returns to the
sample season. These scenarios use local data and require no account.

**Create → Match** opens the four-a-side football team builder. Each
shuffle increments the seed, starting from draw 1. **Create → Tournament**
shows a guide to the formats. Neither path saves anything yet.

Run commands from the repository root. Use stable Rust with rustup (the
workspace uses edition 2024) and Bash on Linux or macOS.

## Shared code

| Path | Responsibility |
| --- | --- |
| `agon_core` | Platform-independent feed, stats, planner, ratings and solver |
| `agon_core_mobile` | One UniFFI library exporting the two-side `autoAssign` adapter and `agon_design` |
| `agon_design` | Rust crate defining the `designTokens()` API, plus bundled fonts and licenses |
| `agon_mobile_tests` | Maestro flows, sample season, input roster and expected teams |
| `agon_android` | Android 10+ Compose app and instrumentation tests |
| `agon_ios` | iOS 17+ SwiftUI app and XCUITests |

```sh
cargo test --locked -p agon_core -p agon_core_mobile -p agon_design
cargo fmt -p agon_design -p agon_core_mobile --check
cargo clippy --locked -p agon_design -p agon_core_mobile --all-targets -- -D warnings
agon_core_mobile/generate.sh
```

The last command builds the host library and matching UniFFI CLI from the
workspace lockfile. It writes ignored files under `agon_ios/generated` and
`agon_android/generated/kotlin`. Run the platform's prepare script after
changing Rust, UniFFI configuration or the lockfile. It generates both
interfaces and builds the corresponding native libraries. The CLI feature
is only enabled for the host build. Keep UI state and presentation in the
apps so other clients can reuse the same Rust crate.

### Feed and profile

[Home rules](../agon_core/src/home.rs) take a page in API order, viewer
flags, an explicit clock and separate season totals. The upcoming list
includes scheduled games the viewer is attending, invited to or can join,
sorted soonest first. It excludes games over 24 hours past kickoff. The
activity list omits scheduled games over 24 hours away. Win rates are
rounded to whole percentages and absent for zero games.

The [mobile adapter](../agon_core_mobile/src/home.rs) reads
`agon_mobile_tests/input/home.json` at compile time. It converts the
fixture's relative hours into Unix seconds and resolves match IDs into
typed cards. The native views format dates in the device time zone.
Rebuild the Rust library after editing either input fixture.

The [WebAssembly adapter](../agon_core_wasm/src/lib.rs) exports
`homeSections(input, nowSeconds)` and generated TypeScript types for a
future web migration. Supply timestamps in seconds, map scheduled status
to the `scheduled` flag and pass the API summary separately from the
feed. This returns ordered match IDs so callers retain their existing
match objects. The React app still uses its existing implementation.

### Team builder

The sample uses first names as unique IDs. The bridge accepts rated players
and returns two ordered lists of IDs and average ratings. Rust reads
`input/roster.json` for both apps. Only tests read `expected/draws.json`, whose outer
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

## Shared end-to-end tests with Maestro

The [mobile flow](../agon_mobile_tests/flows/home.yaml) launches and
records the installed app. The shared [home steps](../agon_mobile_tests/flows/shared/home.yaml)
check upcoming and recent matches, open Profile and navigate through
Create. The [team builder steps](../agon_mobile_tests/flows/shared/team_builder.yaml)
open and dismiss help, shuffle the teams and verify the draw number
changes and Maya moves from Blues to Reds. Native tests check both draws
against the expected players. Compose also covers empty and failed loads.
Keep platform setup in the calling flow. The web suite uses Playwright.

Use JDK 17 and the same Maestro CLI as CI. With `curl`, `shasum` and `unzip`
available, run this once per shell or use an existing Maestro installation.

```sh
tools_dir=$(mktemp -d)
agon_mobile_tests/install-maestro.sh "$tools_dir"
export PATH="$tools_dir/maestro/bin:$PATH"
maestro check-syntax agon_mobile_tests/flows/*.yaml
```

Start an Android emulator and run `agon_android/gradlew -p agon_android installDebug`
after any instrumentation tests, or run the Agon scheme on an iPhone simulator
from Xcode. With one device running, use the same command for either app.
**The flow clears local Agon data** on the selected device before launch.

```sh
maestro test agon_mobile_tests/flows
```

With multiple devices, use `maestro list-devices` and
`maestro --device DEVICE_ID test agon_mobile_tests/flows`. The flow runs
locally without a Maestro Cloud account. Add `--test-output-dir /tmp/agon-results`
to choose where Maestro saves its output. Download `android-home.mp4` and `ios-home.mp4`
from the GitHub Actions run's artifacts. CI also uploads Maestro diagnostics
on failure as `maestro-android` or `maestro-ios`.

### Screenshot review

The shared flow captures Feed, Profile and Create before scrolling or
leaving each screen. Each native CI job publishes a self-contained
`android-comparison.html` or `ios-comparison.html` alongside the recording.
Download and open it locally. The report pairs the new device screenshots
with the checked-in mobile web references. Missing screenshots fail the job.
The native tests also guard the single-line Create heading and two-column
tiles at default text size. Other visual differences need human review,
since controls, status bars and date labels vary between devices.

To compare a local run, use a fresh directory and the corresponding
platform name (`android` or `ios`).

```sh
results=$(mktemp -d)
maestro test agon_mobile_tests/flows --test-output-dir "$results"
python3 agon_mobile_tests/compare.py android "$results" "$results/comparison.html"
```

[Web references](../agon_mobile_tests/web) are light-mode Chromium captures
of the React app at 320 × 640 and 402 × 874 CSS pixels (2× pixel density).
They use the sample season from `input/home.json` with mock API responses.
When intentionally refreshing them, capture /feed, /profile and /create
at the top of each page with the web fonts loaded. Preserve the viewport
and filenames and review the changed images before committing. If the
simulator or emulator size changes, update the reference width in
`compare.py` as well.

## Design and checks

Edit [the Rust tokens](../agon_design/src/lib.rs) and rerun the platform's
prepare script. The same UniFFI library ships the team builder and the
theme. UniFFI reads each crate's `uniffi.toml` to generate separate bindings
for the two APIs. Only the Rust definitions contain the shared token values.

Each app calls `designTokens()` once on first use. It caches both palettes
and switches between them when the system appearance changes.
[Design.kt](../agon_android/app/src/main/java/app/agon/Design.kt) maps the
records to Compose colors, dp, sp, bundled font resources and Material 3
styles. [Design.swift](../agon_ios/Agon/Design.swift) converts them to
SwiftUI colors, points and Dynamic Type fonts. These are native adapters.
Update them when introducing a new token or font face. A value change
only needs a Rust rebuild and app relaunch.

Separate styles cover page titles, profile names, statistics, section
headings, tile titles, match names, greetings and supporting text.
Font faces include the intended weight. Compose uses the shared line
heights and SwiftUI uses native font metrics with Dynamic Type.

The cream, Agon blue, terracotta, wordmark and 20-point
cards follow `agon_ui/src/index.css`. The native dark palette uses navy.
Both launcher icons use the existing [Agon artwork](../agon_garmin_app/resources/drawables/launcher_icon.svg).
Both apps follow system appearance and stack the teams at large text sizes.

The static TTFs under `agon_design/res/font` are instances of the Google
Fonts families [Fraunces](https://github.com/google/fonts/tree/main/ofl/fraunces)
(italic 600, optical size 32), [DM Sans](https://github.com/google/fonts/tree/main/ofl/dmsans)
(400, 500, 600 and 700, optical size 16) and [Bricolage Grotesque](https://github.com/google/fonts/tree/main/ofl/bricolagegrotesque)
(700 at optical size 32 and 800 at optical size 24). Both apps package the SIL Open Font Licenses from
`agon_design/licenses`.

## GitHub Actions

The PR and release workflows use the same [path filters](../.github/path-filters.yml)
to select jobs on pull requests and pushes to `main`. Selected jobs can run
in parallel as soon as change detection finishes.

| Workflow | What it runs | Platform-specific paths |
| --- | --- | --- |
| [Shared mobile checks](../.github/workflows/build-mobile-shared.yml) | Rust formatting, Clippy, core, design and adapter tests | — |
| [Android](../.github/workflows/build-android.yml) | APK builds, lint, instrumentation tests and Maestro on API 35 | `agon_android/` |
| [iOS](../.github/workflows/build-ios.yml) | Xcode build, XCUITests and Maestro on an iPhone simulator | `agon_ios/` |

Changes to `agon_core/`, `agon_core_mobile/`, `agon_design/`, `agon_mobile_tests/`,
or the root `Cargo.toml` or `Cargo.lock` select all three. Editing a workflow
file also selects that workflow. Both UI suites check player membership before
and after tapping **Shuffle teams**.

To run one workflow regardless of changed files, open **Actions** on GitHub,
select its name, choose **Run workflow** and pick a branch. With the GitHub
CLI, use one of these commands from the repository root.

```sh
gh workflow run build-android.yml
gh workflow run build-ios.yml
gh workflow run build-mobile-shared.yml
```
