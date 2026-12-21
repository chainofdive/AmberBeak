# Building AmberBeak

Run tests against isolated PostgreSQL and MySQL instances as described in the [README](README.md). Check the actual operating system, CPU, database and authentication combinations before advertising them as supported.

## macOS developer builds

To install for one user, see the [Mac guide](docs/MAC-DATAGRIP.md). The installer builds both executables, verifies them on disk and links `~/.local/bin/amberbeak` to `Contents/Helpers/amberbeak`. Close the app before upgrading with `--replace`. The installer preserves an archive of the previous app and skips existing RDS trust bundles. Test upgrades with a disposable home and profile first.

Use Python 3.9 or newer for the notices generator. The build includes the project's MIT license, the font license and `ThirdPartyNotices.txt` generated from locked Cargo dependencies. See [upstream license files](packaging/licenses/README.md) for additional source notices.

1. Run `make bundle` to build for the current CPU. This installs no certificates and leaves the application in `build/AmberBeak.app`. The default signature is ad hoc. Keychain access may require approval again after a rebuild.
2. Run `make verify` to check the property list, identity and signature. Launch with `open build/AmberBeak.app`.
3. Run `make zip-app` for a local archive and SHA-256 checksum. The command never publishes or uploads anything.

### App icons

| Grid | Lagoon (default) | Prompt |
|:---:|:---:|:---:|
| <img src="packaging/icons/Grid.svg" width="104" alt="Grid and terminal"> | <img src="packaging/icons/Lagoon.svg" width="104" alt="Duck on a database"> | <img src="packaging/icons/Prompt.png" width="104" alt="Duck with terminal prompt"> |
| `make bundle ICON=grid` | `make bundle` | `make bundle ICON=prompt` |

The build selects the icon before signing. Run `make icon ICON=lagoon` to regenerate the ICNS file under `build/icons`. The bundled default is a copy of that file. Grid and Lagoon are SVG designs. Prompt is an AI-generated alternative.

Use the app identifier `com.chainofdive.amberbeak`. Check both clean installs and [upgrades from the preview](README.md#settings-and-upgrades) with disposable profiles. Keep upstream dbui settings separate. Removing the application bundle leaves user data intact.

## Before a public binary release

- Verify the dependency licenses and include the notices for all distributed components.
- Use an authorized Developer ID identity via `SIGN_ID`. Notarize, staple and verify the final artifact on a clean Mac. Never commit a private key, signing identity or notary credentials.
- Test a first install, replacement, removal and coexistence with dbui. Verify that no external updater runs.
- Publish only tested builds and document any limitations. Until then, the repository is a source preview.
