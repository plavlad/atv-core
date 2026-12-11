#!/usr/bin/env bash
# Build the Android TV target without implicitly choosing a release identity.
set +x
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
BUILD_MODE="${1:-release-unsigned}"

die() { printf '%s\n' "$*" >&2; exit 1; }

case "$BUILD_MODE" in
    release)
        : "${ATV_ANDROID_KEYSTORE:?explicit private Android release keystore required}"
        : "${ATV_ANDROID_KEYSTORE_PASSWORD:?set a private Android release password}"
        : "${ATV_ANDROID_SIGNER_SHA256:?set the expected public signing certificate SHA-256}"
        test -f "$ATV_ANDROID_KEYSTORE" || die "Missing release keystore"
        KEYSTORE="$(cd "$(dirname "$ATV_ANDROID_KEYSTORE")" && pwd)/$(basename "$ATV_ANDROID_KEYSTORE")"
        EXPECTED="$(printf '%s' "$ATV_ANDROID_SIGNER_SHA256" | tr -d ':' | tr '[:upper:]' '[:lower:]')"
        [[ "$EXPECTED" =~ ^[0-9a-f]{64}$ ]] || die "Expected signer SHA-256 must contain 64 hex digits"
        ;;
    release-unsigned|debug) ;;
    *) die "Use release-unsigned, release, or debug" ;;
esac

if [ -z "${JAVA_HOME:-}" ] && [ -d "/Applications/Android Studio.app/Contents/jbr/Contents/Home" ]; then
    export JAVA_HOME="/Applications/Android Studio.app/Contents/jbr/Contents/Home"
fi
if [ -n "${JAVA_HOME:-}" ]; then
    export PATH="$JAVA_HOME/bin:$PATH"
fi

ANDROID_HOME="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Library/Android/sdk}}"
export ANDROID_HOME
[ -d "$ANDROID_HOME" ] || die "Set ANDROID_HOME to an installed Android SDK"
if [ -z "${ANDROID_NDK_HOME:-}" ]; then
    if [ -n "${ANDROID_NDK_ROOT:-}" ]; then
        ANDROID_NDK_HOME="$ANDROID_NDK_ROOT"
    elif [ -d "$ANDROID_HOME/ndk" ]; then
        ANDROID_NDK_HOME="$(find "$ANDROID_HOME/ndk" -maxdepth 1 -mindepth 1 -type d | sort -V | tail -n 1)"
    fi
fi
test -f "${ANDROID_NDK_HOME:-}/source.properties" || die "Set ANDROID_NDK_HOME to an installed Android NDK"
export ANDROID_NDK_HOME
command -v cargo-ndk >/dev/null || die "Install cargo-ndk and both Rust Android targets"

if [ "$BUILD_MODE" != debug ]; then
    BUILD_TOOLS="$(find "$ANDROID_HOME/build-tools" -type f -name apksigner | sort -V | tail -n 1)"
    test -x "$BUILD_TOOLS" || die "Missing apksigner"
    APKSIGNER="$BUILD_TOOLS"
    ZIPALIGN="$(dirname "$BUILD_TOOLS")/zipalign"
    test -x "$ZIPALIGN" || die "Missing zipalign"
fi

cd "$ROOT_DIR"
echo "=== Building locked native libraries for Android API 26 ==="
JNI_DIR="$ROOT_DIR/android-tv/app/src/main/jniLibs"
# Stage native outputs away from Gradle; do not silently reuse a stale ABI.
STAGE="$(mktemp -d "${TMPDIR:-/tmp}/fakeatv-android.XXXXXX")"
PENDING=""
cleanup() {
    rm -rf -- "$STAGE"
    if [ -n "$PENDING" ]; then rm -f -- "$PENDING"; fi
}
trap cleanup EXIT
cargo ndk -P 26 -t arm64-v8a -t armeabi-v7a -o "$STAGE" build --locked --release -p atv-android
for ABI in arm64-v8a armeabi-v7a; do
    test -s "$STAGE/$ABI/libatv_android.so" || die "Missing native output for $ABI"
    STRIP_BIN="$(find "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt" -name llvm-strip | head -n 1 || true)"
    if [ -x "$STRIP_BIN" ]; then
        "$STRIP_BIN" --strip-all "$STAGE/$ABI/libatv_android.so"
    fi
    mkdir -p "$JNI_DIR/$ABI"
    cp "$STAGE/$ABI/libatv_android.so" "$JNI_DIR/$ABI/libatv_android.so"
done

echo "=== Building Android TV APK ($BUILD_MODE) ==="
cd "$ROOT_DIR/android-tv"
if [ "$BUILD_MODE" = debug ]; then
    ./gradlew assembleDebug
    exit 0
fi
./gradlew assembleRelease lintRelease
OUT="$ROOT_DIR/android-tv/app/build/outputs/apk/release"
UNSIGNED_APK="$OUT/app-release-unsigned.apk"
test -s "$UNSIGNED_APK" || die "Gradle did not produce the unsigned APK"

unzip -tq "$UNSIGNED_APK"
"$ZIPALIGN" -c -p 4 "$UNSIGNED_APK"
for ABI in arm64-v8a armeabi-v7a; do
    unzip -p "$UNSIGNED_APK" "lib/$ABI/libatv_android.so" > "$STAGE/check.so"
    cmp -s "$STAGE/$ABI/libatv_android.so" "$STAGE/check.so" ||
        die "APK native library does not match the freshly built $ABI output"
done

if [ "$BUILD_MODE" = release ]; then
    SIGNED_APK="$OUT/FakeAtv-release.apk"
    PENDING="$(mktemp "$OUT/.FakeAtv-pending.XXXXXX")"
    "$APKSIGNER" sign --v4-signing-enabled false --ks "$KEYSTORE" --ks-pass env:ATV_ANDROID_KEYSTORE_PASSWORD --out "$PENDING" "$UNSIGNED_APK"
    REPORT="$(LC_ALL=C "$APKSIGNER" verify --verbose --print-certs "$PENDING")"
    ACTUAL="$(printf '%s\n' "$REPORT" | sed -n 's/^Signer #[0-9][0-9]* certificate SHA-256 digest: //p' | tr '[:upper:]' '[:lower:]')"
    [ "$ACTUAL" = "$EXPECTED" ] || die "Release certificate does not match the expected fingerprint"
    mv -f -- "$PENDING" "$SIGNED_APK"
    PENDING=""
    printf '%s\nVerified signed APK: %s\n' "$REPORT" "$SIGNED_APK"
else
    echo "Unsigned engineering candidate (not installable): $UNSIGNED_APK"
fi
