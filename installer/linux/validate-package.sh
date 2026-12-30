#!/bin/sh
set -eu

root=$1
for path in usr/bin/atk-hub-rs usr/share/applications/atk-hub-rs.desktop \
    usr/share/icons/hicolor/64x64/apps/atk-hub-rs.png \
    usr/share/licenses/atk-hub-rs/LICENSE usr/share/licenses/atk-hub-rs/LICENSE-APACHE \
    usr/lib/udev/rules.d/70-atk-hub-rs.rules; do
    test -s "$root/$path" || { echo "Missing: $path" >&2; exit 1; }
done
test -x "$root/usr/bin/atk-hub-rs"
expected=$(mktemp)
trap 'rm -f "$expected"' EXIT
sh installer/linux/generate-udev-rules.sh > "$expected"
cmp "$expected" "$root/usr/lib/udev/rules.d/70-atk-hub-rs.rules"
awk 'NR > 1 && $0 != "SUBSYSTEM==\"hidraw\", KERNELS==\"0003:3554:F406.*\", TAG+=\"uaccess\"" && $0 !~ /^SUBSYSTEM=="hidraw", KERNELS=="000\[35\]:[[:xdigit:]][[:xdigit:]][[:xdigit:]][[:xdigit:]]:[[:xdigit:]][[:xdigit:]][[:xdigit:]][[:xdigit:]]\.\*", TAG\+="uaccess"$/ {exit 1} END {if (NR < 2) exit 1}' "$expected"
