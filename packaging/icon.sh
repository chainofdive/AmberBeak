#!/bin/bash
# Render a complete macOS iconset without changing any source artwork.
set -euo pipefail
cd "$(dirname "$0")"
icon="${1:-lagoon}"
case "$icon" in
  grid)   source_file=icons/Grid.svg ;;
  lagoon) source_file=icons/Lagoon.svg ;;
  prompt) source_file=icons/Prompt.png ;;
  *) echo "Choose grid, lagoon or prompt." >&2; exit 2 ;;
esac
dir="$(mktemp -d)"
trap 'rm -rf "$dir"' EXIT
setdir="$dir/AmberBeak.iconset"
dest="../build/icons"
mkdir -p "$setdir" "$dest"
sips -s format png -Z 1024 "$source_file" --out "$dir/master.png" >/dev/null
for size in 16 32 128 256 512; do
  for scale in 1 2; do
    suffix=""
    if [ "$scale" -eq 2 ]; then suffix="@2x"; fi
    sips -Z "$((size * scale))" "$dir/master.png" \
      --out "$setdir/icon_${size}x${size}${suffix}.png" >/dev/null
  done
done
iconutil -c icns -o "$dest/$icon.icns" "$setdir"
for size in 32 128 256; do
  cp "$setdir/icon_${size}x${size}.png" "$dest/$icon-$size.png"
done
