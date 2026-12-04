#!/bin/sh
# Renders packaging/icon/icon.png (or icon.svg) into the app icons (macOS only: uses the
# system image renderer and iconutil). Run after changing the icon and commit
# the results:
#   packaging/macos/cratedig.icns   macOS app
#   packaging/windows/cratedig.ico  Windows exe
#   assets/icon-256.png             window icon (Windows, Linux)
set -eu
cd "$(dirname "$0")/../.."
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

src=packaging/icon/icon.png
[ -f "$src" ] || src=packaging/icon/icon.svg
render() { swift packaging/icon/render.swift "$src" "$2" "$1"; }

set_dir="$tmp/cratedig.iconset"
mkdir "$set_dir"
for s in 16 32 128 256 512; do
    render "$s" "$set_dir/icon_${s}x${s}.png"
    render "$((s * 2))" "$set_dir/icon_${s}x${s}@2x.png"
done
iconutil -c icns -o packaging/macos/cratedig.icns "$set_dir"

for s in 16 24 32 48 64 128 256; do render "$s" "$tmp/ico-$s.png"; done
python3 packaging/icon/ico.py packaging/windows/cratedig.ico "$tmp"/ico-16.png "$tmp"/ico-24.png \
    "$tmp"/ico-32.png "$tmp"/ico-48.png "$tmp"/ico-64.png "$tmp"/ico-128.png "$tmp"/ico-256.png
cp "$tmp/ico-256.png" assets/icon-256.png
echo "icons written"
