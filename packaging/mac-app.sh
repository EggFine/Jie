#!/bin/sh
# Puts the built programs into Jie.app: mac-app.sh OUT-DIR PROGRAM...
set -e
here=$(cd "$(dirname "$0")/.." && pwd)
app="$1/Jie.app"
shift
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/Cargo.toml" | head -1)
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
lipo -create "$@" -output "$app/Contents/MacOS/jie"
cp "$here/assets/jie.icns" "$here/LICENSE" "$here/NOTICE" "$here/THIRD-PARTY.txt" "$app/Contents/Resources/"
cat > "$app/Contents/Info.plist" <<X
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Jie</string>
<key>CFBundleDisplayName</key><string>截 Jie</string>
<key>CFBundleIdentifier</key><string>io.github.eggfine.jie</string>
<key>CFBundleExecutable</key><string>jie</string>
<key>CFBundleIconFile</key><string>jie</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>12.0</string>
<key>LSUIElement</key><true/>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
X
codesign --force --sign - "$app"
