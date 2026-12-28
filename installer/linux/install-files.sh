#!/bin/sh
set -eu

dest=$1
binary=$2
install -Dm755 "$binary" "$dest/usr/bin/atk-hub-rs"
install -Dm644 assets/app-icon.png "$dest/usr/share/icons/hicolor/64x64/apps/atk-hub-rs.png"
install -Dm644 installer/linux/atk-hub-rs.desktop "$dest/usr/share/applications/atk-hub-rs.desktop"
install -Dm644 LICENSE "$dest/usr/share/licenses/atk-hub-rs/LICENSE"
install -Dm644 LICENSE-APACHE "$dest/usr/share/licenses/atk-hub-rs/LICENSE-APACHE"
install -d "$dest/usr/lib/udev/rules.d"
sh installer/linux/generate-udev-rules.sh > "$dest/usr/lib/udev/rules.d/70-atk-hub-rs.rules"
chmod 644 "$dest/usr/lib/udev/rules.d/70-atk-hub-rs.rules"
