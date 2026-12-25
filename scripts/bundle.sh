#!/bin/sh
# Builds target/2min.app: a release build that runs without a Dock icon. Not signed for distribution.
set -eu
cd "$(dirname "$0")/.."
cargo gc build --release
app=target/2min.app
mkdir -p "$app/Contents/MacOS"
# A new file, since overwriting the binary of a running copy would crash it.
rm -f "$app/Contents/MacOS/2min"
cp target/release/2min "$app/Contents/MacOS/2min"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>2min</string>
  <key>CFBundleIdentifier</key><string>local.2min</string>
  <key>CFBundleName</key><string>2min</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
codesign --force --sign - "$app"
echo "$app"
