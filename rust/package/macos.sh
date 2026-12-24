#!/usr/bin/env bash
# Makes the .dmg for one kind of Mac: package/macos.sh <version> <arm64|x64>
# Build first: cargo build --release -p agent-room-desktop --target <aarch64|x86_64>-apple-darwin
set -euo pipefail
cd "$(dirname "$0")/.."
version=$1 chip=$2
case "$chip" in arm64) target=aarch64-apple-darwin ;; x64) target=x86_64-apple-darwin ;; *) echo "arm64 or x64" >&2; exit 1 ;; esac

out=release/macos-$chip
app="$out/AI Agent Room Rust.app"
rm -rf "$out"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 755 "target/$target/release/agent-room-desktop" "$app/Contents/MacOS/ai-agent-room"
sed "s/@VERSION@/$version/g" package/Info.plist > "$app/Contents/Info.plist"

icons=$(mktemp -d)/icon.iconset
mkdir "$icons"
for size in 16 32 128 256 512; do
  sips -z $size $size ../build/icon.png --out "$icons/icon_${size}x${size}.png" > /dev/null
  sips -z $((size * 2)) $((size * 2)) ../build/icon.png --out "$icons/icon_${size}x${size}@2x.png" > /dev/null
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/icon.icns"

# Without an Apple Developer ID the app is not notarized, but Apple silicon refuses an app with no signature at all.
codesign --force --sign - "$app"
codesign --verify --strict --verbose=2 "$app"

ln -s /Applications "$out/Applications"
hdiutil create -volname "AI Agent Room Rust" -srcfolder "$out" -ov -format UDZO "release/AI-Agent-Room-Rust-$version-macos-$chip.dmg"
