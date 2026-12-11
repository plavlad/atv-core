# Android TV: release-candidate checklist

This fork currently builds a **private engineering candidate**, not a verified public release. The target is Android TV 8.0+ (API 26), ARM64 or 32-bit ARM; not a tvOS image or an iPhone app.

## What changed

* The Android receiver starts only from the TV screen. A new install displays a random four-digit code, permits at most five enrollment starts in a three-minute window, and accepts a single owner. Reconnecting requires proving possession of the stored controller key. Stop and tap the pairing status to forget the owner locally.
* The owner and random per-install receiver identity stay in app-private storage excluded from backup. The PIN and entered text are not activity logs. The Android receiver does not start a diagnostic web server, and the unverified MRP/Now Playing service does not listen or advertise. The Apple TV Remote still needs to be tested end to end on hardware. No claim is made about AirPlay video or screen mirroring.
* Automatic input does not start ADB or open raw input devices. It uses standard Android actions or eligible focus controls. Navigation varies by TV, Android version and the foreground app; an accepted or offered action is not proof of the effect. Device-specific modes are explicit choices. Basic media keys do not require notification access.
* Text edits target a currently focused, eligible editable field. The transport distinguishes a complete text value from an insertion at the selection. Password and other sensitive fields are rejected, and raw input is omitted from the app's own diagnostics.
* The controller signature checks follow the data contracts in Apple's [Pair Setup](https://github.com/apple/HomeKitADK/blob/master/HAP/HAPPairingPairSetup.c) and [Pair Verify](https://github.com/apple/HomeKitADK/blob/master/HAP/HAPPairingPairVerify.c). These are HAP references, **not** an Apple certification or a guarantee about iOS's private Companion implementation.

## Candidate build

Use JDK 17, Android SDK 34/build-tools 34, an Android NDK, both Rust Android targets and cargo-ndk. From the repository root:

    cargo test --locked -p atv-core
    ./scripts/build_android.sh release-unsigned
    android-tv/app/qa/check.sh
    python3 -m unittest discover -s scripts/tests

The build script uses the Rust lockfile and runs Android release lint. An unsigned APK is suitable for inspection, not installation or distribution. The Android build job neither uploads nor releases that APK. A separately labeled private QA copy may be signed with a disposable QA-only identity for an owner-approved device. It is not a production update: do not uninstall or overwrite a differently signed installation. Keep the final signing key separate from this repository; do not use the development, macOS or upstream identity. For a previously installed same-package app, Android will accept an in-place update only under its existing signing lineage and a suitable version.

## Before publishing

1. On a personally controlled Android TV and iPhone, verify initial discovery; displayed code; pairing and basic navigation (Up/Down/Left/Right/Select/Back); Stop; reconnect after process and device restart; revoke; then repeat with a freshly approved owner. Move focus and Select in an ordinary TV app; Back/Home alone is not proof of navigation. If checking phone keyboard input, try a short harmless string in an active ordinary search field and again after leaving it; confirm the text does not appear in in-app diagnostics. Verify with a real user, not synthetic button dispatch.
2. Check that media/notification access is not requested for the disabled MRP feature. Verify usable focus of every TV control and confirm that permissions requested for the chosen input method are the ones the user intended to grant.
3. Decide whether this is an in-place update or an independently installable fork. The current Android app ID is shared with upstream. Check the installed package and signing lineage before promising an update. A different app ID installs separately and does not migrate pairing.
4. Build from the reviewed commit using the owner's dedicated Android release key. Supply the private keystore path and password outside Git using `ATV_ANDROID_KEYSTORE` and `ATV_ANDROID_KEYSTORE_PASSWORD`, and the separately verified public certificate fingerprint using `ATV_ANDROID_SIGNER_SHA256`. Run `./scripts/build_android.sh release`. The script only moves the signed APK to the release filename after signer verification. Verify both CPU ABIs and record the APK SHA-256. Do not generate a temporary key as a substitute. Back up the key separately and test the backup before initial release.
5. Recheck the intended signed artifact on hardware. Only then prepare a GitHub Release pointing to that commit, with the signed APK and checksum; do not trigger the separate macOS/Windows `v*` workflow for an Android-only release.
