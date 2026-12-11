#!/usr/bin/env bash
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
out="$(mktemp -d)"
trap 'rm -rf "$out"' EXIT
swiftc "$here/../src/ProcessManager.swift" "$here/main.swift" -o "$out/lifecycle-test"
"$out/lifecycle-test"
