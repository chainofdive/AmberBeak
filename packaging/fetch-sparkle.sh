#!/usr/bin/env bash
# Fetch the official prebuilt framework and tools, never a moving latest URL.
set -euo pipefail
cd "$(dirname "$0")/.."
version=2.11.0
digest=34940e60a4f8a0b1c3bcbb8a6ecc15a0708b55d0b667e9a3bfc732df354bb89e
mkdir -p build
archive="build/Sparkle-$version.tar.xz"
if [[ ! -f "$archive" ]]; then
  curl --proto '=https' --proto-redir '=https' -fsSL --retry 3 \
    "https://github.com/sparkle-project/Sparkle/releases/download/$version/Sparkle-$version.tar.xz" -o "$archive.part"
  mv "$archive.part" "$archive"
fi
echo "$digest  $archive" | shasum -a 256 -c -
tmp=$(mktemp -d build/sparkle.XXXXXXXX)
trap 'rm -rf "$tmp"' EXIT
tar -xJf "$archive" -C "$tmp"
codesign --verify --deep --strict "$tmp/Sparkle.framework"
test -x "$tmp/bin/sign_update"
rm -rf build/sparkle
mv "$tmp" build/sparkle
