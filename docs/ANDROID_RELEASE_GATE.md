# Android TV: release-candidate checklist

This fork currently builds a **private engineering candidate**, not a verified public release. The target is Android TV 8.0+ (API 26), ARM64 or 32-bit ARM; not a tvOS image or an iPhone app.

## What changed

* The Android receiver starts only from the TV screen. A new install displays a random four-digit code, permits at most five enrollment starts in a three-minute window, and accepts a single owner. Reconnecting requires proving possession of the stored controller key. Stop and tap the pairing status to forget the owner locally.
* The owner and random per-install receiver identity stay in app-private storage excluded from backup. The PIN and entered text are not activity logs. The Android receiver does not start a diagnostic web server, and the unverified MRP/Now Playing service does not listen or advertise. The Apple TV Remote still needs to be tested end to end on hardware. No claim is made about AirPlay video or screen mirroring.
* The controller signature checks follow the data contracts in Apple's [Pair Setup](https://github.com/apple/HomeKitADK/blob/master/HAP/HAPPairingPairSetup.c) and [Pair Verify](https://github.com/apple/HomeKitADK/blob/master/HAP/HAPPairingPairVerify.c). These are HAP references, **not** an Apple certification or a guarantee about iOS's private Companion implementation.

## Candidate build

Use JDK 17, Android SDK 34/build-tools 34, an Android NDK, both Rust Android targets and cargo-ndk. From the repository root:

    cargo test --locked -p atv-core
    ./scripts/build_android.sh release-unsigned

An unsigned APK is suitable for inspection, not installation/distribution. The Android build job neither uploads nor releases that APK. A separately labeled private QA copy may be signed with a disposable QA-only identity for an owner-approved device. It is not a production update: do not uninstall or overwrite a differently signed installation. Keep the final signing key separate from this repository; do not use the development, macOS or upstream identity. For a previously installed same-package app, Android will accept an in-place update only under its existing signing lineage and a suitable version.

## Before publishing

1. On a personally controlled Android TV and iPhone, verify initial discovery; displayed code; pairing and basic navigation (Up/Down/Left/Right/Select/Back); Stop; reconnect after process and device restart; revoke; then repeat with a freshly approved owner. Verify with a real user, not synthetic button dispatch.
2. Check that media/notification access is not requested for the disabled MRP feature. Verify usable focus of every TV control and confirm that permissions requested for the chosen input method are the ones the user intended to grant.
3. Build from the reviewed commit using the owner's dedicated Android release key, verify the expected signer fingerprint and both CPU ABIs, and record its SHA-256. Do not generate a temporary key as a substitute. Back up the key separately and test the backup before initial release.
4. Only then create a GitHub Release pointing at that exact commit with the signed APK and checksum. The existing macOS/Windows tag workflow is separate; avoid unsolicited desktop uploads.
