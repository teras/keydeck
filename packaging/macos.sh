#!/usr/bin/env bash
# KeyDeck.app and its .dmg, on a Mac. A release is signed and notarized, and nothing is left behind unsigned when that fails:
#   APPLE_SIGNING_IDENTITY   "Developer ID Application: ..."
#   APPLE_API_KEY, APPLE_API_ISSUER, APPLE_API_KEY_PATH   the notarization key (an App Store Connect one)
# --local makes one for this Mac alone, signed ad hoc, named so.
# Usage: packaging/macos.sh <version> [--local]
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"; cd "$here"
version="${1:?the version}"; local_only="${2:-}"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ || "$version" == dev ]] || { echo "not a version: $version" >&2; exit 1; }
if [ "$local_only" != --local ]; then
  : "${APPLE_SIGNING_IDENTITY:?}" "${APPLE_API_KEY:?}" "${APPLE_API_ISSUER:?}" "${APPLE_API_KEY_PATH:?}"
fi
root="$(cd ../../C++/ialos && pwd)"; out="$here/dist/macos"; rm -rf "$out"; mkdir -p "$out"
export MACOSX_DEPLOYMENT_TARGET=11.0
targets="${KEYDECK_TARGETS:-aarch64-apple-darwin x86_64-apple-darwin}"
for t in $targets; do
  arch="${t%%-*}"; [ "$arch" = aarch64 ] && arch=arm64
  cmake -S "$root" -B "$out/lib-$arch" -DCMAKE_BUILD_TYPE=Release -DCMAKE_OSX_ARCHITECTURES="$arch" >/dev/null
  cmake --build "$out/lib-$arch" --target ialos --parallel
  IALOS_LIB_DIR="$out/lib-$arch" cargo build --release --target "$t" --target-dir "$here/target/macos-$arch" -p keydeck-config --bin keydeck-config
  CARGO_PROFILE_RELEASE_PANIC=abort cargo build --release --target "$t" --target-dir "$here/target/macos-$arch" -p keydeck
done
app="$out/KeyDeck.app"; mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
for p in keydeck keydeck-config; do
  bins=(); for t in $targets; do arch="${t%%-*}"; [ "$arch" = aarch64 ] && arch=arm64; bins+=("$here/target/macos-$arch/$t/release/$p"); done
  lipo -create "${bins[@]}" -output "$app/Contents/MacOS/$p"
done
cp assets/icon.icns "$app/Contents/Resources/keydeck.icns"
cat > "$app/Contents/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>KeyDeck</string>
<key>CFBundleIdentifier</key><string>com.teras.keydeck</string>
<key>CFBundleExecutable</key><string>keydeck-config</string>
<key>CFBundleIconFile</key><string>keydeck</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>11.0</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
P
name="keydeck-$version-macos"
if [ "$local_only" = --local ]; then
  codesign --force --sign - "$app/Contents/MacOS/keydeck" "$app"; name="$name-local"
else
  codesign --force --options runtime --timestamp --sign "$APPLE_SIGNING_IDENTITY" "$app/Contents/MacOS/keydeck" "$app" # what is inside first
fi
codesign --verify --strict "$app"
stage="$out/stage"; mkdir "$stage"; cp -R "$app" "$stage/"; ln -s /Applications "$stage/Applications"
dmg="$out/$name.dmg"
hdiutil create -quiet -volname KeyDeck -srcfolder "$stage" -format UDZO "$dmg"
if [ "$local_only" != --local ]; then
  codesign --timestamp --sign "$APPLE_SIGNING_IDENTITY" "$dmg"
  # Apple's service fails now and then: three times, then the release stops here
  ok=""
  for i in 1 2 3; do
    if xcrun notarytool submit "$dmg" --key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY" --issuer "$APPLE_API_ISSUER" --wait > "$out/notary.txt" 2>&1; then :; fi
    cat "$out/notary.txt"
    if grep -q "status: Accepted" "$out/notary.txt"; then ok=1; break; fi # from the file: grep in a pipe ends it early
    sleep $((i * 20))
  done
  [ -n "$ok" ] || { rm -f "$dmg"; echo "not notarized: no package" >&2; exit 1; }
  xcrun stapler staple "$dmg"
  spctl --assess --type open --context context:primary-signature "$dmg"
fi
rm -rf "$stage"
echo "$dmg"
