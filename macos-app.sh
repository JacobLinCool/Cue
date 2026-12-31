#!/bin/sh
set -eu
cd "$(dirname "$0")"
cargo build --locked --release --bin cue-notes
target=${CARGO_TARGET_DIR:-target}
app="$target/Cue.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
# Replace the executable atomically so an open notebook keeps its running binary.
/usr/bin/install -S -m 755 "$target/release/cue-notes" "$app/Contents/MacOS/cue-notes"
# Asks the model that comes with macOS. Older SDKs build it without that model.
helper=$(mktemp -d)
trap 'rm -rf "$helper"' EXIT
xcrun swiftc -O -target "$(uname -m)-apple-macos13.0" macos/cue-apple.swift -o "$helper/cue-apple"
/usr/bin/install -S -m 755 "$helper/cue-apple" "$app/Contents/MacOS/cue-apple"
codesign --force --sign - "$app/Contents/MacOS/cue-apple"
cp Info.plist "$app/Contents/"
cp -R macos/en.lproj macos/zh-Hant.lproj "$app/Contents/Resources/"
cp assets/Cue.icns "$app/Contents/Resources/"
cp assets/lucide/LICENSE "$app/Contents/Resources/Lucide-LICENSE"
codesign --force --sign - "$app"
printf '%s\n' "$app"
