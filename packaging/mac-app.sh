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
# The system's own translator speaks only Swift, from macOS 26 on. Without its tools the
# program says that it is not there.
words="$app/Contents/Frameworks/words.dylib"
mkdir -p "$app/Contents/Frameworks"
parts=""
for chip in $(lipo -archs "$app/Contents/MacOS/jie"); do
  if env -u MACOSX_DEPLOYMENT_TARGET xcrun --sdk macosx swiftc -swift-version 5 -Osize -emit-library -module-name words \
    -target "$chip-apple-macos26.0" "$here/packaging/words.swift" -o "$words.$chip"; then parts="$parts $words.$chip"; fi
done
if [ -n "$parts" ]; then
  lipo -create $parts -output "$words"
  strip -x "$words"
  rm $parts
  codesign --force --sign - "$words"
else
  echo "warning: no translator of the system in this one"
  rmdir "$app/Contents/Frameworks"
fi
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
<key>CFBundleDevelopmentRegion</key><string>en</string>
<key>NSMicrophoneUsageDescription</key><string>Your voice goes into the recording, and nowhere else.</string>
<key>NSCameraUsageDescription</key><string>The camera is shown in a small window while you record.</string>
<key>CFBundleURLTypes</key><array><dict>
<key>CFBundleURLName</key><string>io.github.eggfine.jie</string>
<key>CFBundleURLSchemes</key><array><string>jie</string></array>
</dict></array>
<key>CFBundleDocumentTypes</key><array><dict>
<key>CFBundleTypeName</key><string>Picture</string>
<key>CFBundleTypeRole</key><string>Editor</string>
<key>LSHandlerRank</key><string>Alternate</string>
<key>LSItemContentTypes</key><array><string>public.image</string></array>
</dict></array>
<key>NSServices</key><array><dict>
<key>NSMessage</key><string>readText</string>
<key>NSPortName</key><string>Jie</string>
<key>NSMenuItem</key><dict><key>default</key><string>Copy text with Jie</string></dict>
<key>NSRequiredContext</key><dict/>
<key>NSSendFileTypes</key><array><string>public.image</string></array>
</dict></array>
</dict></plist>
X
mkdir -p "$app/Contents/Resources/en.lproj" "$app/Contents/Resources/zh-Hans.lproj"
echo '"Copy text with Jie" = "Copy text with Jie";' > "$app/Contents/Resources/en.lproj/ServicesMenu.strings"
echo '"Copy text with Jie" = "用 Jie 取字";' > "$app/Contents/Resources/zh-Hans.lproj/ServicesMenu.strings"
cat > "$app/Contents/Resources/zh-Hans.lproj/InfoPlist.strings" <<X
"NSMicrophoneUsageDescription" = "把你说的话录进视频，不会用在别处。";
"NSCameraUsageDescription" = "录屏时把摄像头放进一个小窗。";
X
codesign --force --sign - "$app"
