# Building AmberBeak

Run tests against isolated PostgreSQL and MySQL instances as described in the [README](README.md). Check the actual operating system, CPU, database and authentication combinations before advertising them as supported.

## macOS developer builds

To install for one user, see the [Mac guide](docs/MAC-DATAGRIP.md). The installer builds both executables, verifies them on disk and links `~/.local/bin/amberbeak` to `Contents/Helpers/amberbeak`. Close the app before upgrading with `--replace`. The installer preserves an archive of the previous app and skips existing RDS trust bundles. Test upgrades with a disposable home and profile first.

Use Python 3.9 or newer for the notices generator. The build includes the project's MIT license, the font license and `ThirdPartyNotices.txt` generated from locked Cargo dependencies. See [upstream license files](packaging/licenses/README.md) for additional source notices.

1. Run `make bundle` to build for the current CPU. This installs no certificates and leaves the application in `build/AmberBeak.app`. The default signature is ad hoc. Keychain access may require approval again after a rebuild.
2. Run `make verify` to check the property list, identity and signature. Launch with `open build/AmberBeak.app`.
3. Run `make zip-app` for a local archive and SHA-256 checksum. The command never publishes or uploads anything.

### Check window dragging on macOS

GPUI tests cover which controls request a drag. To check AppKit tracking, drag the window quickly between displays with different scale factors in both directions. Try both the empty part of the title bar and the space to the right of the `+` button in the tab bar. The point you grabbed should stay under the pointer. Check that the content fills the window and responds to clicks on both displays. Reorder a tab and drag from the SQL button to verify that the window stays put.

### App icons

| Grid | Lagoon (default) | Prompt |
|:---:|:---:|:---:|
| <img src="packaging/icons/Grid.svg" width="104" alt="Grid and terminal"> | <img src="packaging/icons/Lagoon.svg" width="104" alt="Duck on a database"> | <img src="packaging/icons/Prompt.png" width="104" alt="Duck with terminal prompt"> |
| `make bundle ICON=grid` | `make bundle` | `make bundle ICON=prompt` |

The build selects the icon before signing. Run `make icon ICON=lagoon` to regenerate the ICNS file under `build/icons`. The bundled default is a copy of that file. Grid and Lagoon are SVG designs. Prompt is an AI-generated alternative.

Use the app identifier `com.chainofdive.amberbeak`. Check both clean installs and [upgrades from the preview](README.md#settings-and-upgrades) with disposable profiles. Keep upstream dbui settings separate. Removing the application bundle leaves user data intact.

## Signed GitHub Releases

The release target is Apple Silicon on macOS 12 or later. The normal developer targets above do not load Sparkle. CI builds the updater using the pinned framework, with no signing secrets. Perform the final signing and notarization on a trusted Mac. Never upload keychain exports, notary credentials or the staging directory.

### Prepare a stable version

1. Set the workspace version in `Cargo.toml`, update all six workspace entries in `Cargo.lock` and review the notices. Check a clean release commit with `cargo fmt --all -- --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings` and `cargo test --workspace --locked`. Check the [desktop workflow](https://github.com/chainofdive/AmberBeak/actions/workflows/desktop.yml) for the same commit.
2. Use the existing Developer ID Application certificate and a working `xcrun notarytool` keychain profile for the same team. The installer checks the signing team, certificate type and app identifier. The dedicated Sparkle keychain account is `com.chainofdive.amberbeak`. Its public key must match [sparkle.plist](packaging/sparkle.plist). Protect a separate secure backup of the key. Losing it can require users to reinstall manually. Never generate a new key for a routine upgrade.
3. With `SIGN_ID` set to the full signing identity and `NOTARY_PROFILE` to the profile name, run `./scripts/release-macos.sh`. Allow the verified Sparkle signing tool to use its key if macOS prompts. The script verifies the pinned framework checksum, builds the GUI and CLI, signs nested code, notarizes and staples the app, then archives it. It signs and verifies both the final ZIP and the appcast. It does not publish. Inspect the notary result and any failed staging directory before retrying.
4. In `build/releases/<version>/assets`, run `shasum -a 256 -c *.sha256`. Extract with `ditto -x -k`, check `codesign --verify --strict --deep`, `xcrun stapler validate` and `spctl --assess --type execute`. Launch from a writable folder with a disposable profile. Check manual updates, automatic checks and restart protection. Test an upgrade and confirm the CLI link and profile survive. Only advertise tested platforms.

### Publish

Use a stable tag on the verified commit. Replace the example version and point `notes` to the reviewed release notes.

```sh
version=0.5.0
notes=build/release-notes.md
assets="build/releases/$version/assets"
repo=chainofdive/AmberBeak
git tag -a "v$version" -m "AmberBeak $version"
git push origin "refs/tags/v$version"
gh release create "v$version" -R "$repo" --verify-tag --draft \
  --title "AmberBeak $version" --notes-file "$notes" \
  "$assets/AmberBeak-$version-macos-arm64.zip" \
  "$assets/AmberBeak-$version-macos-arm64.zip.sha256" "$assets/appcast.xml"
```

Download the draft assets with `gh release download` into a clean directory and compare all three byte for byte. Only then publish with `gh release edit "v$version" -R "$repo" --draft=false --latest`. Check [the public feed](https://github.com/chainofdive/AmberBeak/releases/latest/download/appcast.xml), the version-specific ZIP URL inside it and the app’s **Check for Updates…** menu.

The latest release must always contain a valid signed `appcast.xml` and its matching ZIP. Every stable release replaces the feed as one unit. Keep prereleases separate and never mark them latest. Do not edit signed files or move an existing tag. For a bad build, publish a higher patch version with a corrected signed archive.
