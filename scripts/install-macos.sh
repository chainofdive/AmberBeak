#!/usr/bin/env bash
# Stage a verified release or local build before replacing a previous app.
# The script never imports connections, logs into AWS or edits shell startup files.
set -euo pipefail
umask 077
usage() {
  cat <<'END'
Usage: scripts/install-macos.sh [--release] [--with-rds-ca] [--replace]
  --release       Install the signed GitHub Release for this checkout (Apple Silicon, macOS 12+).
                  Without this flag, build locally with no automatic updater.
  --with-rds-ca   Fetch the official global Amazon RDS CA bundle over HTTPS.
  --replace       Upgrade an existing AmberBeak app. Close it first.
Uses ~/Applications/AmberBeak.app and ~/.local/bin/amberbeak without sudo.
END
}
fail() { printf '%s\n' "$*" >&2; exit 1; }
release=0
ca=0
replace=0
for opt in "$@"; do
  case "$opt" in
    --release) release=1 ;;
    --with-rds-ca) ca=1 ;;
    --replace) replace=1 ;;
    -h|--help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
  esac
done
[[ "$(uname -s)" == Darwin ]] || fail 'The app installer requires macOS.'
[[ "$EUID" != 0 && "$HOME" == /* && "$HOME" != / ]] || fail 'Install as your normal desktop user.'
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:$PATH"
cd "$(dirname "$0")/.."
if [[ "$release" == 1 ]]; then
  [[ "$(uname -m)" == arm64 && "$(sw_vers -productVersion | cut -d. -f1)" -ge 12 ]] ||
    fail 'The signed release requires an Apple Silicon Mac with macOS 12 or later.'
  version=$(awk -F '"' '/^version = / {print $2; exit}' Cargo.toml)
  [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail 'Expected a stable release version.'
else
  xcode-select -p >/dev/null || fail 'Install the Apple command line tools with xcode-select --install.'
  for program in cargo rustc python3 make codesign; do
    command -v "$program" >/dev/null || fail "Missing tool $program. See docs/MAC-DATAGRIP.md."
  done
  python3 -c 'import sys; sys.exit(sys.version_info < (3,9))' || fail 'Python 3.9 or newer is required.'
  # Check the active toolchain before staging an upgrade or downloading a CA.
  python3 - <<'PY'
import re, subprocess, sys
for tool in ("rustc", "cargo"):
    version = subprocess.check_output([tool, "--version"], text=True).strip()
    match = re.match(r"^\S+ (\d+)\.(\d+)\.(\d+)", version)
    if not match or tuple(map(int, match.groups())) < (1, 94, 0):
        sys.exit(f"AmberBeak requires Rust and Cargo 1.94.0 or later. Found {version}. "
                 "With rustup, run 'rustup update stable' and use RUSTUP_TOOLCHAIN=stable for this install.")
PY
fi
dest="$HOME/Applications/AmberBeak.app"
helper="$dest/Contents/Helpers/amberbeak"
link="$HOME/.local/bin/amberbeak"
cert="$HOME/.local/share/amberbeak/rds/global-bundle.pem"
if [[ -e "$link" || -L "$link" ]]; then
  [[ -L "$link" && "$(readlink "$link")" == "$helper" ]] || fail "Another CLI exists at $link. Nothing was replaced."
fi
if [[ -e "$dest" || -L "$dest" ]]; then
  [[ "$replace" == 1 ]] || fail 'AmberBeak is installed. Quit it and use --replace to upgrade.'
  [[ ! -L "$dest" && -d "$dest" ]] || fail 'Refusing to replace this path.'
  [[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$dest/Contents/Info.plist")" == com.chainofdive.amberbeak ]] || fail 'Another app uses this name.'
  if pgrep -x AmberBeak >/dev/null; then fail 'Quit AmberBeak before upgrading.'; fi
fi
mkdir -p "$HOME/Applications" "$HOME/.local/bin"
work="$(mktemp -d "$HOME/Applications/.amberbeak-install.XXXXXXXX")"
installed=0
cleanup() {
  if [[ -d "$work/previous.app" && ! -e "$dest" ]]; then
    mv "$work/previous.app" "$dest" || return
  fi
  if [[ -d "$work/previous.app" && "$installed" != 1 ]]; then
    printf 'Previous app preserved in %s\n' "$work" >&2
  elif [[ "$work" == "$HOME/Applications/.amberbeak-install."???????? && ! -L "$work" ]]; then
    rm -r -- "$work"
  fi
}
trap cleanup EXIT
if [[ "$ca" == 1 ]]; then
  [[ ! -L "$cert" ]] || fail 'Refusing to follow a CA file link.'
  target="$cert"
  if [[ ! -e "$cert" ]]; then
    target="$work/rds.pem"
    curl --fail --silent --show-error --proto '=https' --max-time 90 --retry 2 \
      'https://truststore.pki.rds.amazonaws.com/global/global-bundle.pem' -o "$target"
  fi
  [[ -f "$target" ]] && grep -q '^-----BEGIN CERTIFICATE-----' "$target" &&
    ! grep -q 'PRIVATE KEY' "$target" && /usr/bin/openssl crl2pkcs7 -nocrl -certfile "$target" -out /dev/null ||
    fail 'Could not verify the RDS certificate bundle format.'
fi
if [[ "$release" == 1 ]]; then
  asset="AmberBeak-$version-macos-arm64.zip"
  curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
    --retry 2 --max-time 300 "https://github.com/chainofdive/AmberBeak/releases/download/v$version/$asset" \
    -o "$work/$asset"
  ditto -x -k "$work/$asset" "$work/unpacked"
  staged="$work/unpacked/AmberBeak.app"
  [[ -d "$staged" && ! -L "$staged" ]] || fail 'Missing app in release archive.'
  requirement='anchor apple generic and identifier "com.chainofdive.amberbeak" and certificate leaf[subject.OU] = "CF6SF7S575" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists'
  /usr/bin/codesign --verify --strict --deep -R="$requirement" "$staged"
  /usr/sbin/spctl --assess --type execute "$staged"
  [[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' "$staged/Contents/Info.plist")" == "$version" ]] ||
    fail 'Release version mismatch.'
  mv "$staged" "$work/AmberBeak.app"
else
  # Avoid leaving gigabytes of build output on a machine used only to run the app.
  export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$work/target}"
  export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
  make bundle
  ditto build/AmberBeak.app "$work/AmberBeak.app"
fi
codesign --verify --deep --strict "$work/AmberBeak.app"
"$work/AmberBeak.app/Contents/Helpers/amberbeak" --version
if [[ "$ca" == 1 && -f "$work/rds.pem" ]]; then
  mkdir -p "$(dirname "$cert")"
  mv -n "$work/rds.pem" "$cert"
fi
if [[ -e "$dest" || -L "$dest" ]]; then
  [[ "$replace" == 1 && -d "$dest" && ! -L "$dest" ]] || fail 'The install destination changed during the build.'
  [[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$dest/Contents/Info.plist")" == com.chainofdive.amberbeak ]] || fail 'Another app uses this name.'
  if pgrep -x AmberBeak >/dev/null; then fail 'Quit AmberBeak before upgrading.'; fi
  # Finish and test the backup while the old app is still in place.
  archive="$HOME/Applications/AmberBeak-before-$(date +%Y%m%d-%H%M%S).zip"
  [[ ! -e "$archive" && ! -L "$archive" ]] || fail 'A backup with that name exists.'
  ditto -c -k --keepParent "$dest" "$work/backup.zip"
  /usr/bin/unzip -tq "$work/backup.zip" >/dev/null
  mv "$work/backup.zip" "$archive"
  printf 'Upgrade backup: %s\n' "$archive"
  mv "$dest" "$work/previous.app"
fi
mv "$work/AmberBeak.app" "$dest"
if [[ ! -L "$link" ]]; then ln -s "$helper" "$link"; fi
[[ "$(readlink "$link")" == "$helper" ]] || fail 'The CLI link changed during the build.'
"$link" --version
installed=1
printf 'App: %s\nCLI: %s\n' "$dest" "$link"
if [[ "$ca" == 1 ]]; then
  printf 'RDS CA: %s\n' "$cert"
  if ! command -v aws >/dev/null; then printf '%s\n' 'Install AWS CLI v2 before signing in.'; fi
fi
printf '%s\n' 'No profiles were imported. Run ~/.local/bin/amberbeak import datagrip --help.'
