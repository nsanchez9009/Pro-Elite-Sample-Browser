#!/bin/sh
# Builds this checkout and installs it as "Pro Elite Sample Browser Dev" in ~/Applications,
# then opens it. Run it again after changes to update the app.
#   packaging/macos/dev.sh
# It shares settings and Places with the release app; don't run both at once.
# For your own icon on the dev copy only, put a PNG at
# packaging/macos/dev-icon.png (git ignores it).
set -eu
cd "$(dirname "$0")/../.."
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"

id=io.github.nsanchez9009.cratedig.dev
app="$HOME/Applications/Pro Elite Sample Browser Dev.app"
exe="$app/Contents/MacOS/cratedig"

cargo build --release --locked

# Quit a running dev copy (and let it save) before replacing it.
# (Matches the old "cratedig Dev.app" too.)
running="Dev.app/Contents/MacOS/cratedig"
if pgrep -f "$running" >/dev/null; then
    osascript -e "tell application id \"$id\" to quit"
    i=0
    while pgrep -f "$running" >/dev/null && [ $i -lt 50 ]; do sleep 0.1; i=$((i + 1)); done
fi

rm -rf "$app"
# The dev app's name before the rename.
rm -rf "$HOME/Applications/cratedig Dev.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/cratedig "$exe"
version="dev-$(git rev-parse --short HEAD)"
sed "s/@VERSION@/$version/g" packaging/macos/Info.plist > "$app/Contents/Info.plist"
plutil -replace CFBundleIdentifier -string "$id" "$app/Contents/Info.plist"
plutil -replace CFBundleName -string "Pro Elite Sample Browser Dev" "$app/Contents/Info.plist"
plutil -replace CFBundleDisplayName -string "Pro Elite Sample Browser Dev" "$app/Contents/Info.plist"
icon=packaging/macos/cratedig.icns
if [ -f packaging/macos/dev-icon.png ]; then
    tmp="$(mktemp -d)"
    trap 'rm -rf "$tmp"' EXIT
    set_dir="$tmp/dev.iconset"
    mkdir "$set_dir"
    # Pad to a square with white, then every size iconutil wants.
    side=$(sips -g pixelWidth -g pixelHeight packaging/macos/dev-icon.png | awk '/pixel/ {print $2}' | sort -n | tail -1)
    sips -p "$side" "$side" --padColor FFFFFF packaging/macos/dev-icon.png --out "$tmp/square.png" >/dev/null 2>&1
    for s in 16 32 128 256 512; do
        sips -z "$s" "$s" "$tmp/square.png" --out "$set_dir/icon_${s}x${s}.png" >/dev/null
        sips -z "$((s * 2))" "$((s * 2))" "$tmp/square.png" --out "$set_dir/icon_${s}x${s}@2x.png" >/dev/null
    done
    iconutil -c icns -o "$tmp/cratedig.icns" "$set_dir"
    icon="$tmp/cratedig.icns"
fi
cp "$icon" "$app/Contents/Resources/cratedig.icns"
codesign --force --deep --sign - "$app" 2>/dev/null
open "$app"
echo "Installed $app ($version)"
