#!/usr/bin/env bash
set -euo pipefail
app="$1"
identity="$2"
framework="$app/Contents/Frameworks/Sparkle.framework"
plist="$app/Contents/Info.plist"
[[ ! -e "$framework" ]]
mkdir -p "$app/Contents/Frameworks"
ditto build/sparkle/Sparkle.framework "$framework"
cp build/sparkle/LICENSE "$app/Contents/Resources/Sparkle-LICENSE.txt"
/usr/libexec/PlistBuddy -c "Merge packaging/sparkle.plist" -c 'Set :LSMinimumSystemVersion 12.0' "$plist"
# Unsandboxed app. Strip optional XPC services and build-time headers from
# the staged copy, then sign nested code from the inside out.
for part in XPCServices Headers PrivateHeaders Modules; do
  rm -f "$framework/$part"
  rm -rf "$framework/Versions/B/$part"
done
for item in "$framework/Versions/B/Autoupdate" "$framework/Versions/B/Updater.app" "$framework"; do
  codesign --force --options runtime --timestamp --sign "$identity" "$item"
done
otool -L "$app/Contents/MacOS/AmberBeak" | grep -F '@rpath/Sparkle.framework/'
