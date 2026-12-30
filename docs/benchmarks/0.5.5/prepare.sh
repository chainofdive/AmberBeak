#!/bin/bash
# Run from an AmberBeak checkout containing the v0.5.5 tag. Only the new
# temporary directory is written. The last line is its absolute path.
set -euo pipefail
umask 077
here=$(cd "$(dirname "$0")" && pwd -P)
base=$(git rev-parse --show-toplevel)
revision=a7b982cba83729f0b0167abfaf54e5d16ca694cd
[[ $(git -C "$base" rev-parse 'v0.5.5^{commit}') == "$revision" ]]
scratch=$(mktemp -d "${TMPDIR:-/tmp}/amberbeak-055-bench.XXXXXXXX")
echo "Benchmark files in $scratch" >&2
mkdir -p "$scratch/src" "$scratch/data"
git -C "$base" archive "$revision" | tar -xf - -C "$scratch/src"
cp "$here/bench-memory-macos.py" "$scratch/src/scripts/"
cd "$scratch/src"
git apply --check "$here/tabs-probe.patch"
if [[ "${1:-}" == "--extract-only" ]]; then
  printf '%s\n' "$scratch"
  exit 0
fi
export CARGO_TARGET_DIR="$scratch/target"
build_probe() {
  cargo build --release --locked -p amberbeak --features dbui-ui/startup-probe >&2
  cp "$CARGO_TARGET_DIR/release/amberbeak" "$scratch/$1"
  strip -x "$scratch/$1"
  codesign -s - --force "$scratch/$1" >&2
}
build_probe probe
cargo test --locked --release -p dbui-ui --lib --no-run >&2
git apply "$here/tabs-probe.patch"
build_probe tabs
printf '%s\n' "$scratch"
