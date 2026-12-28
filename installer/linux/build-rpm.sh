#!/bin/sh
set -eu

version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n 1)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
sh installer/linux/install-files.sh "$stage/payload" target/release/atk-hub-rs
mkdir -p dist "$stage/rpm"
rpmbuild -bb installer/linux/atk-hub-rs.spec \
    --define "_topdir $stage/rpm" --define "atk_version $version" \
    --define "atk_payload $stage/payload"
find "$stage/rpm/RPMS" -name '*.rpm' -exec cp {} dist/ \;
