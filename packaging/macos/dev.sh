#!/bin/sh
# Builds this checkout and installs it as "cratedig Dev" in ~/Applications,
# then opens it. Run it again after changes to update the app.
#   packaging/macos/dev.sh
# It shares settings and Places with the release app; don't run both at once.
set -eu
cd "$(dirname "$0")/../.."
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"

id=io.github.nsanchez9009.cratedig.dev
app="$HOME/Applications/cratedig Dev.app"
exe="$app/Contents/MacOS/cratedig"

cargo build --release --locked

# Quit a running dev copy (and let it save) before replacing it.
if pgrep -f "$exe" >/dev/null; then
    osascript -e "tell application id \"$id\" to quit"
    i=0
    while pgrep -f "$exe" >/dev/null && [ $i -lt 50 ]; do sleep 0.1; i=$((i + 1)); done
fi

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/cratedig "$exe"
version="dev-$(git rev-parse --short HEAD)"
sed "s/@VERSION@/$version/g" packaging/macos/Info.plist > "$app/Contents/Info.plist"
plutil -replace CFBundleIdentifier -string "$id" "$app/Contents/Info.plist"
plutil -replace CFBundleName -string "cratedig Dev" "$app/Contents/Info.plist"
plutil -replace CFBundleDisplayName -string "cratedig Dev" "$app/Contents/Info.plist"
if [ -f packaging/macos/cratedig.icns ]; then
    cp packaging/macos/cratedig.icns "$app/Contents/Resources/"
fi
codesign --force --deep --sign - "$app" 2>/dev/null
open "$app"
echo "Installed $app ($version)"
