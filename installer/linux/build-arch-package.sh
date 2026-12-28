#!/bin/sh
set -eu

root=$(CDPATH= cd -- "$(dirname "$0")/../.." && pwd)
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$root/Cargo.toml" | head -n 1)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT HUP INT TERM

mkdir -p "$stage/atk-hub-rs-$version" "$root/dist"
cp -R "$root/assets" "$root/src" "$root/installer" "$stage/atk-hub-rs-$version/"
cp "$root/Cargo.toml" "$root/Cargo.lock" "$root/build.rs" "$root/LICENSE" "$root/LICENSE-APACHE" "$stage/atk-hub-rs-$version/"
tar -C "$stage" -czf "$stage/atk-hub-rs-$version.tar.gz" "atk-hub-rs-$version"
cp "$root/installer/linux/PKGBUILD" "$root/installer/linux/atk-hub-rs.install" "$stage/"
(cd "$stage" && PKGDEST="$root/dist" makepkg --clean --force)
