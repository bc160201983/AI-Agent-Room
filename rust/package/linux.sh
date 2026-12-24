#!/usr/bin/env bash
# Makes the .deb and the single program file: package/linux.sh <version>
# Build first: cargo build --release -p agent-room-desktop
set -euo pipefail
cd "$(dirname "$0")/.."
version=$1
name=ai-agent-room-rust
program=target/release/agent-room-desktop
root=release/deb

rm -rf "$root"
install -D -m 755 "$program" "$root/usr/bin/$name"
install -D -m 644 package/$name.desktop "$root/usr/share/applications/$name.desktop"
install -D -m 644 ../build/icon.png "$root/usr/share/pixmaps/$name.png"

# The libraries it is linked with are read from the program. Graphics and the display are opened while it runs.
work=$(mktemp -d)
mkdir "$work/debian"
printf 'Source: %s\n\nPackage: %s\nArchitecture: amd64\n' "$name" "$name" > "$work/debian/control"
own=$PWD/$program
linked=$(cd "$work" && dpkg-shlibdeps -O "$own" | sed -n 's/^shlibs:Depends=//p')

mkdir "$root/DEBIAN"
cat > "$root/DEBIAN/control" <<CONTROL
Package: $name
Version: $version
Architecture: amd64
Maintainer: AI Agent Room <bc160201983@users.noreply.github.com>
Section: devel
Priority: optional
Homepage: https://github.com/bc160201983/AI-Agent-Room
Depends: $linked, libvulkan1, libwayland-client0, libxkbcommon0, libxkbcommon-x11-0
Recommends: mesa-vulkan-drivers, git
Description: Coding agents that plan, write and review code together
 AI Agent Room brings Claude, ChatGPT, Gemini and local models into one room.
CONTROL
dpkg-deb --build --root-owner-group "$root" "release/AI-Agent-Room-Rust-$version-linux-x64.deb"
install -m 755 "$program" "release/AI-Agent-Room-Rust-$version-linux-x64"
