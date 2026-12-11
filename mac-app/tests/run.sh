#!/usr/bin/env bash
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
# Never exercise a future regression that would signal other local receivers.
if grep -Eiq 'pkill|killall' "$here/../src/ProcessManager.swift"; then
    echo "Refusing lifecycle test: manager contains process-name signaling" >&2
    exit 1
fi
out="$(mktemp -d)"
trap 'rm -rf "$out"' EXIT
swiftc "$here/../src/ProcessManager.swift" "$here/main.swift" -o "$out/lifecycle-test"
"$out/lifecycle-test"
