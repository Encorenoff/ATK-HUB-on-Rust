#!/bin/sh
set -eu

version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n 1)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
sh installer/linux/install-files.sh "$stage" target/release/atk-hub-rs
mkdir -p "$stage/DEBIAN" dist
cat > "$stage/DEBIAN/control" <<CONTROL
Package: atk-hub-rs
Version: $version
Architecture: amd64
Maintainer: ATK Hub Rust contributors
Depends: fontconfig, libc6, libgcc-s1, libudev1, libgl1, libegl1, libxkbcommon0, libwayland-client0, libgtk-3-0, libx11-6, libxcb1, libxrandr2, libxi6, libxcursor1, libxkbcommon-x11-0
Recommends: wireplumber | pulseaudio-utils, curl, libvulkan1
Description: ATK and VXE peripheral configuration utility
CONTROL
cat > "$stage/DEBIAN/postinst" <<'SCRIPT'
#!/bin/sh
set -e
if command -v udevadm >/dev/null 2>&1; then
    udevadm control --reload-rules || true
fi
SCRIPT
chmod 755 "$stage/DEBIAN/postinst"
cp "$stage/DEBIAN/postinst" "$stage/DEBIAN/postrm"
dpkg-deb --build --root-owner-group "$stage" "dist/atk-hub-rs_${version}_amd64.deb"
