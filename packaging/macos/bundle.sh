#!/bin/sh
# Builds a universal "Pro Elite Sample Browser.app", zipped into dist/.
#   packaging/macos/bundle.sh 0.1.0
set -eu
version="${1:?usage: packaging/macos/bundle.sh VERSION}"
cd "$(dirname "$0")/../.."

for target in aarch64-apple-darwin x86_64-apple-darwin; do
    rustup target add "$target" >/dev/null
    MACOSX_DEPLOYMENT_TARGET=11.0 cargo build --release --locked --target "$target"
done

app="dist/Pro Elite Sample Browser.app"
rm -rf dist && mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
lipo -create -output "$app/Contents/MacOS/cratedig" \
    target/aarch64-apple-darwin/release/cratedig \
    target/x86_64-apple-darwin/release/cratedig
sed "s/@VERSION@/$version/g" packaging/macos/Info.plist > "$app/Contents/Info.plist"
cp packaging/macos/cratedig.icns "$app/Contents/Resources/"
# The key detector's weights are MIT-licensed; its notice ships with them.
cp assets/keynet/LICENSE "$app/Contents/Resources/KeyNet-LICENSE.txt"
# Ad-hoc signature: not notarized, but Apple Silicon refuses to run unsigned code.
codesign --force --deep --sign - "$app"
zip="dist/pro-elite-sample-browser-$version-macos-universal.zip"
ditto -c -k --keepParent "$app" "$zip"
# Keep only the zip, so macOS doesn't list a second copy of the app.
rm -rf "$app"
echo "$zip"
