#!/bin/zsh
# Puts the Quick Look extension in an app, before the app itself is signed:
#   build.sh <app> <libquiet_quicklook.a> <arch> <signing identity, or -> [codesign options…]
set -euo pipefail
app=$1 lib=$2 arch=$3 sign=$4; shift 4
here=${0:A:h}
info="$app/Contents/Info.plist"
id=$(plutil -extract CFBundleIdentifier raw "$info") version=$(plutil -extract CFBundleShortVersionString raw "$info")
name=$(plutil -extract CFBundleDisplayName raw "$info")
types=$(awk '!/^#/ && NF { printf "<string>%s</string>", $1 }' "$here/types.txt")
ex="$app/Contents/PlugIns/QuietQuickLook.appex"
rm -rf "$ex"; mkdir -p "$ex/Contents/MacOS"
xcrun clang -arch "$arch" -mmacosx-version-min=13.0 -Os -fobjc-arc -fapplication-extension -Wl,-dead_strip -Wl,-e,_NSExtensionMain \
  "$here/Preview.m" "$lib" -framework Foundation -framework QuickLookUI -framework UniformTypeIdentifiers -framework Security \
  -framework SystemConfiguration -framework CoreFoundation -liconv -lc++ -o "$ex/Contents/MacOS/QuietQuickLook"
strip -x "$ex/Contents/MacOS/QuietQuickLook"
cat > "$ex/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>QuietQuickLook</string>
<key>CFBundleDisplayName</key><string>$name</string>
<key>CFBundleIdentifier</key><string>$id.quicklook</string>
<key>CFBundleExecutable</key><string>QuietQuickLook</string>
<key>CFBundlePackageType</key><string>XPC!</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>CFBundleSupportedPlatforms</key><array><string>MacOSX</string></array>
<key>LSMinimumSystemVersion</key><string>13.0</string>
<key>NSExtension</key><dict>
  <key>NSExtensionPointIdentifier</key><string>com.apple.quicklook.preview</string>
  <key>NSExtensionPrincipalClass</key><string>QuietPreview</string>
  <key>NSExtensionAttributes</key><dict>
    <key>QLIsDataBasedPreview</key><true/>
    <key>QLSupportsSearchableItems</key><false/>
    <key>QLSupportedContentTypes</key><array>$types</array>
  </dict>
</dict>
</dict></plist>
PLIST
plutil -lint "$ex/Contents/Info.plist" >/dev/null
codesign --force --sign "$sign" --entitlements "$here/entitlements.plist" "$@" "$ex"
