#!/bin/bash
# Builds the Dock plug-in that keeps the picked app icon while the app is
# closed (src-tauri/dock). Tauri runs this before it puts the app together,
# and copies the result into the app (tauri.conf.json).
set -euo pipefail
cd "$(dirname "$0")/.."
[ "$(uname)" = "Darwin" ] || exit 0
OUT="target/dock/DockIcon.docktileplugin"
rm -rf "$OUT"
mkdir -p "$OUT/Contents/MacOS"
cp src-tauri/dock/Info.plist "$OUT/Contents/"
xcrun --sdk macosx clang -bundle -fobjc-arc -Os -Wall -Werror -arch "$(uname -m)" -mmacosx-version-min=13.5 \
  -framework Cocoa -o "$OUT/Contents/MacOS/DockIcon" src-tauri/dock/DockIcon.m
