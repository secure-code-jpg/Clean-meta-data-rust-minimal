#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
set -eu
cd "$(dirname "$0")/.."
id=io.github.secure_code_jpg.plain-clean
src=target/flatpak-source
if [ -e "$src" ]; then
    echo "Use a fresh checkout or remove the previous staging directory first." >&2
    exit 1
fi
mkdir -p "$src/.cargo" dist
cp -R Cargo.toml Cargo.lock src data LICENSE "$src/"
(
    cd "$src"
    cargo vendor --locked vendor > .cargo/config.toml
)
flatpak-builder --user --disable-rofiles-fuse --repo=target/repo \
    --force-clean target/build-dir "$id.json"
flatpak build-bundle target/repo dist/plain-clean.flatpak "$id" master
(cd dist && sha256sum plain-clean.flatpak > SHA256SUMS)
