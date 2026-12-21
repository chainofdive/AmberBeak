#!/usr/bin/env bash
# Run only on the release Mac. No private keys leave the keychain.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${SIGN_ID:?Set SIGN_ID to your Developer ID Application signing identity}"
: "${NOTARY_PROFILE:?Set NOTARY_PROFILE to a notarytool keychain profile}"
[[ "$(uname -sm)" == "Darwin arm64" && "$SIGN_ID" == "Developer ID Application:"* ]]
version=$(awk -F '"' '/^version = / {print $2; exit}' Cargo.toml)
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Use a stable version" >&2; exit 1; }
account=com.chainofdive.amberbeak
output="build/releases/$version"
[[ ! -e "$output" ]] || { echo "Already packaged: $output" >&2; exit 1; }
packaging/fetch-sparkle.sh
public_key=$(build/sparkle/bin/generate_keys --account "$account" -p)
[[ "$public_key" == "$(/usr/libexec/PlistBuddy -c 'Print :SUPublicEDKey' packaging/sparkle.plist)" ]] ||
  { echo 'The Sparkle key does not match the pinned public key.' >&2; exit 1; }

mkdir -p build/releases
work=$(mktemp -d build/releases/staging.XXXXXXXX)
app="$work/AmberBeak.app"
make bundle DISTRIBUTION=1 APP="$app" SIGN_ID="$SIGN_ID"
codesign -dv --verbose=4 "$app" 2>&1 | grep -F "Authority=$SIGN_ID"
ditto -c -k --keepParent "$app" "$work/submit.zip"
xcrun notarytool submit "$work/submit.zip" --keychain-profile "$NOTARY_PROFILE" \
  --wait --output-format json | tee "$work/notary.json"
[[ "$(plutil -extract status raw "$work/notary.json")" == Accepted ]]
xcrun stapler staple "$app"
xcrun stapler validate "$app"
codesign --verify --deep --strict "$app"
spctl --assess --type execute --verbose=2 "$app"

asset="AmberBeak-$version-macos-arm64.zip"
mkdir "$work/assets"
zip="$work/assets/$asset"
feed="$work/assets/appcast.xml"
ditto -c -k --keepParent "$app" "$zip"
(cd "$work/assets" && shasum -a 256 "$asset" > "$asset.sha256")
sign=(build/sparkle/bin/sign_update --account "$account")
signature=$("${sign[@]}" -p "$zip")
"${sign[@]}" --verify "$zip" "$signature"
base=https://github.com/chainofdive/AmberBeak/releases
cat > "$feed" <<XML
<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">
  <channel>
    <title>AmberBeak for macOS</title>
    <sparkle:bundleIdentifier>$account</sparkle:bundleIdentifier>
    <item>
      <title>AmberBeak $version</title>
      <link>$base/tag/v$version</link>
      <pubDate>$(LC_ALL=C date -u '+%a, %d %b %Y %H:%M:%S +0000')</pubDate>
      <sparkle:version>$version</sparkle:version>
      <sparkle:minimumSystemVersion>12.0</sparkle:minimumSystemVersion>
      <sparkle:hardwareRequirements>arm64</sparkle:hardwareRequirements>
      <description><![CDATA[<p><a href="$base/tag/v$version">Read the release notes for AmberBeak $version</a></p>]]></description>
      <enclosure url="$base/download/v$version/$asset" length="$(stat -f %z "$zip")" type="application/octet-stream" sparkle:edSignature="$signature"/>
    </item>
  </channel>
</rss>
XML
"${sign[@]}" "$feed"
"${sign[@]}" --verify "$feed"
rm "$work/submit.zip"
mv "$work" "$output"
echo "Review and publish only the files in $output/assets"
