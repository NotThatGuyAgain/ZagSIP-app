#!/usr/bin/env bash
set -euo pipefail
[[ "$(uname -s)" == Darwin ]] || { echo 'DMG packaging requires macOS.' >&2; exit 1; }
root="$(cd "$(dirname "$0")/.." && pwd)"
binary="${1:-$root/native/target/release/zagsip}"
output="${2:-$root/artifacts/releases}"
version="$(sed -nE 's/^version = "([0-9]+\.[0-9]+\.[0-9]+)"$/\1/p' "$root/native/Cargo.toml" | head -1)"
[[ -n "$version" ]] || { echo 'Expected a numeric Cargo release version.' >&2; exit 1; }
arch="$(uname -m)"
[[ "$arch" == arm64 || "$arch" == x86_64 ]] || { echo "Unsupported architecture: $arch" >&2; exit 1; }
lipo "$binary" -verify_arch "$arch"
mkdir -p "$output" "$root/artifacts/staging"
output="$(cd "$output" && pwd)"
stage="$(mktemp -d "$root/artifacts/staging/macos.XXXXXX")"
app="$stage/ZagSIP.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/engine"
cp "$binary" "$app/Contents/MacOS/zagsip"
chmod +x "$app/Contents/MacOS/zagsip"
cp "$root/native/icons/icon.icns" "$app/Contents/Resources/icon.icns"
assets="$root/engine/local/embedded-assets"
for name in BARESIP-LICENSE.txt LIBRE-LICENSE.txt OPENSSL-LICENSE.txt ca-bundle.crt; do
    cp "$assets/$name" "$app/Contents/Resources/engine/"
done
cp -R "$assets/audio" "$app/Contents/Resources/engine/audio"
cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.zagsip.desktop</string>
<key>CFBundleName</key><string>ZagSIP</string>
<key>CFBundleDisplayName</key><string>ZagSIP</string>
<key>CFBundleExecutable</key><string>zagsip</string>
<key>CFBundleIconFile</key><string>icon.icns</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>15.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSMicrophoneUsageDescription</key><string>ZagSIP uses your microphone for SIP calls.</string>
</dict></plist>
EOF
plutil -lint "$app/Contents/Info.plist"
# Reject any build-machine/Homebrew dependency that would break a downloaded app.
otool -L "$app/Contents/MacOS/zagsip"
if otool -L "$app/Contents/MacOS/zagsip" | tail -n +2 | awk '{print $1}' | grep -Ev '^(/usr/lib/|/System/Library/)' ; then
    echo 'Non-system dynamic library found; release must be self-contained.' >&2
    exit 1
fi
# Ad-hoc signing supports local Apple Silicon execution; this is not Developer ID signing.
codesign --force --sign - "$app/Contents/MacOS/zagsip"
codesign --force --sign - "$app"
codesign --verify --deep --strict --verbose=2 "$app"
ln -s /Applications "$stage/Applications"
dmg="$output/ZagSIP-$version-macos-$arch.dmg"
[[ ! -e "$dmg" ]] || { echo "Output already exists: $dmg" >&2; exit 1; }
hdiutil create -volname ZagSIP -srcfolder "$stage" -ov -format UDZO "$dmg"
hdiutil verify "$dmg"
(cd "$output" && shasum -a 256 "$(basename "$dmg")" > "$(basename "$dmg").sha256")
echo "Release file: $dmg"
