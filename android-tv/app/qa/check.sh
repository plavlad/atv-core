#!/bin/sh
set -eu
app=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
jar="$sdk/platforms/android-34/android.jar"
[ -f "$jar" ] || { echo "Set ANDROID_HOME to an SDK with platform android-34." >&2; exit 1; }
classes=$(mktemp -d)
trap 'rm -rf "$classes"' EXIT
pkg="$app/src/main/java/com/corvofeng/fakeatv"
"${JAVA_HOME:+$JAVA_HOME/bin/}javac" -encoding UTF-8 -cp "$jar" -d "$classes" "$pkg/TextEdit.java" "$pkg/MediaKeys.java" "$pkg/VendorEvents.java" "$app/qa/AndroidPolicyChecks.java"
"${JAVA_HOME:+$JAVA_HOME/bin/}java" -cp "$classes" com.corvofeng.fakeatv.AndroidPolicyChecks
