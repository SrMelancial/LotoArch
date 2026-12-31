#!/usr/bin/env bash
# Builds the .deb from what is already compiled: packaging/deb.sh <output folder>
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-dist}
ver=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
d=$(mktemp -d)
trap 'rm -rf "$d"' EXIT
chmod 755 "$d"
install -Dm755 target/release/lotoarch "$d/usr/bin/lotoarch"
install -Dm644 packaging/lotoarch.desktop "$d/usr/share/applications/lotoarch.desktop"
install -Dm644 packaging/lotoarch.svg "$d/usr/share/icons/hicolor/scalable/apps/lotoarch.svg"
install -Dm644 packaging/60-lotoarch.rules "$d/usr/lib/udev/rules.d/60-lotoarch.rules"
install -Dm644 README.md "$d/usr/share/doc/lotoarch/README.md"
install -Dm644 LICENSE "$d/usr/share/doc/lotoarch/copyright"
mkdir -p "$d/DEBIAN"
cat > "$d/DEBIAN/control" <<F
Package: lotoarch
Version: $ver
Architecture: amd64
Maintainer: SrMelancial <noreply@github.com>
Section: electronics
Priority: optional
Depends: libc6 (>= 2.35), libgcc-s1, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libx11-6, libx11-xcb1, libxcursor1, libxi6, libvulkan1, libgl1, libegl1
Recommends: mesa-vulkan-drivers
Homepage: https://github.com/SrMelancial/LotoArch
Description: LOTO OSC482F USB oscilloscope
 GUI, command line and MCP server for the LOTO OSC482F, without a kernel
 driver.
F
cat > "$d/DEBIAN/postinst" <<'F'
#!/bin/sh
# Applies the USB rule without rebooting.
udevadm control --reload 2>/dev/null || true
udevadm trigger --subsystem-match=usb --attr-match=idVendor=8102 2>/dev/null || true
F
chmod 755 "$d/DEBIAN/postinst"
mkdir -p "$out"
dpkg-deb --root-owner-group --build "$d" "$out/lotoarch_${ver}_amd64.deb"
