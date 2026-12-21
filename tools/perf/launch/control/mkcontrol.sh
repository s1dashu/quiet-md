#!/bin/sh
# Builds the launch floor's control apps (control.m, control.swift) into <out>/{metal,appkit,swiftui}.app,
# ad-hoc signed without the hardened runtime, as mkbundle.sh does Quiet's; with a GPUI binary
# (examples/launch_floor.rs, built with --profile dist) <out>/gpui.app too.
#   tools/perf/launch/control/mkcontrol.sh <out> [target/dist/examples/launch_floor]
set -e
here=$(cd "$(dirname "$0")" && pwd); out=$1; [ -n "$out" ] || { echo "usage: $0 <out>"; exit 2; }
gpui=$2
for kind in metal appkit early swiftui ${gpui:+gpui}; do
  app=$out/$kind.app; rm -rf "$app"; mkdir -p "$app/Contents/MacOS"
  if [ $kind = gpui ]; then
    cp "$gpui" "$app/Contents/MacOS/quiet_md"
  elif [ $kind = swiftui ]; then
    swiftc -O -parse-as-library "$here/control.swift" -o "$app/Contents/MacOS/quiet_md"
  else
    clang -O2 -fobjc-arc -DCONTROL_KIND="\"$kind\"" -framework Cocoa -framework Metal -framework QuartzCore "$here/control.m" -o "$app/Contents/MacOS/quiet_md"
  fi
  cat > "$app/Contents/Info.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>quiet_md</string>
<key>CFBundleIdentifier</key><string>com.s1dashu.quietmd.perf-control-$kind</string>
<key>CFBundleName</key><string>Control $kind</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>NSPrincipalClass</key><string>NSApplication</string>
<key>NSHighResolutionCapable</key><true/>
<key>LSMinimumSystemVersion</key><string>13.0</string>
</dict></plist>
PL
  codesign -f -s - "$app" >/dev/null 2>&1
  echo "$app"
done
