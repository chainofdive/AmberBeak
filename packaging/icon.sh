#!/bin/bash
# Render the original vector icon with the macOS image tools.
set -euo pipefail
cd "$(dirname "$0")"
dir="$(mktemp -d)"
trap 'rm -rf "$dir"' EXIT
setdir="$dir/DuckDB.iconset"
mkdir "$setdir"
sips -s format png DuckDB.svg --out "$dir/master.png" >/dev/null
for size in 16 32 128 256 512; do
  for scale in 1 2; do
    suffix=""
    if [ "$scale" -eq 2 ]; then suffix="@2x"; fi
    sips -Z "$((size * scale))" "$dir/master.png" \
      --out "$setdir/icon_${size}x${size}${suffix}.png" >/dev/null
  done
done
iconutil -c icns -o DuckDB.icns "$setdir"
