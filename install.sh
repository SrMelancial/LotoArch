#!/usr/bin/env bash
# Builds and installs LotoArch for this user only (~/.local). Does not use root.
set -euo pipefail
cd "$(dirname "$0")"
cargo build --release
"${HOME}/.local/bin/lotoarch" encerrar 2>/dev/null || true
install -Dm755 target/release/lotoarch "$HOME/.local/bin/lotoarch"
install -Dm644 packaging/lotoarch.svg "$HOME/.local/share/icons/hicolor/scalable/apps/lotoarch.svg"
mkdir -p "$HOME/.local/share/applications"
cat > "$HOME/.local/share/applications/lotoarch.desktop" <<F
[Desktop Entry]
Type=Application
Name=LotoArch
Comment=LOTO OSC482F oscilloscope
Exec=$HOME/.local/bin/lotoarch
Icon=lotoarch
Categories=Electronics;Science;Development;
StartupWMClass=lotoarch
F
echo "installed in ~/.local/bin/lotoarch"
no=$(for d in /sys/bus/usb/devices/*/; do
  [ "$(cat "$d/idVendor" 2>/dev/null)" = 8102 ] && printf '/dev/bus/usb/%03d/%03d' "$(cat "$d/busnum")" "$(cat "$d/devnum")" && break; done || true)
if [ -z "$no" ]; then echo "device not connected: permission not checked"
elif [ -w "$no" ]; then echo "USB permission: ok"
else
  echo "no permission for the USB device. Run this once and reconnect the cable:"
  echo "  sudo cp '$PWD/packaging/60-lotoarch.rules' /etc/udev/rules.d/ && sudo udevadm control --reload"
fi
