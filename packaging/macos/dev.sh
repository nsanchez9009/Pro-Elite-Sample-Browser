#!/bin/sh
# Builds this checkout and installs it as "Pro Elite Sample Browser Dev" in ~/Applications,
# then opens it. Run it again after changes to update the app.
#   packaging/macos/dev.sh
# The dev copy gets a black-and-white icon so it's easy to tell apart. For your
# own icon instead, put a PNG at packaging/macos/dev-icon.png (git ignores it).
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
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
set_dir="$tmp/dev.iconset"
if [ -f packaging/macos/dev-icon.png ]; then
    mkdir "$set_dir"
    # Pad to a square with white, then every size iconutil wants.
    side=$(sips -g pixelWidth -g pixelHeight packaging/macos/dev-icon.png | awk '/pixel/ {print $2}' | sort -n | tail -1)
    sips -p "$side" "$side" --padColor FFFFFF packaging/macos/dev-icon.png --out "$tmp/square.png" >/dev/null 2>&1
    for s in 16 32 128 256 512; do
        sips -z "$s" "$s" "$tmp/square.png" --out "$set_dir/icon_${s}x${s}.png" >/dev/null
        sips -z "$((s * 2))" "$((s * 2))" "$tmp/square.png" --out "$set_dir/icon_${s}x${s}@2x.png" >/dev/null
    done
else
    iconutil -c iconset packaging/macos/cratedig.icns -o "$set_dir"
    gray="/System/Library/ColorSync/Profiles/Generic Gray Gamma 2.2 Profile.icc"
    for f in "$set_dir"/*.png; do sips -m "$gray" "$f" --out "$f" >/dev/null 2>&1; done
fi
iconutil -c icns -o "$app/Contents/Resources/cratedig.icns" "$set_dir"
codesign --force --deep --sign - "$app" 2>/dev/null
# Make Finder and the Dock pick up the new icon now.
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$app"
echo "Installed $app ($version)"
# Both copies share settings and Places, so don't open it beside the real app.
if pgrep -f "/Applications/Pro Elite Sample Browser.app/" >/dev/null; then
    echo "Not opening it: quit Pro Elite Sample Browser first."
else
    open "$app"
fi
