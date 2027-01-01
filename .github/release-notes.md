A preview of **Hermetic**: hermetic API and webhook testing, as a desktop app and a CLI (`hermetic`). Formats may still change; feedback is welcome.

**New in 0.6: runs that are the same every time.**

- **Suites**: a `NAME.suite.toml` file lists folders and files to run in order, with an environment, stop-at-first-failure, repeats, a data file, a cassette and a contract: `hermetic test smoke.suite.toml`. The same options are flags (`--bail`, `--iterations`, `--data`), and in the app a folder's Run panel has them too.
- **Data files**: a CSV with a header row or a JSON array of objects runs everything once per row, the row's values as variables.
- **Recorded responses**: `--cassette FILE` records every response the first time and plays them back after that, offline and the same every time, in CI too. Webhooks are recorded and played back with the request that caused them.
- **Mock server**: `hermetic mock` serves a recording or an OpenAPI file as a local API.

See [docs/suites.md](https://github.com/ShankarOnline/hermetic/blob/main/docs/suites.md).

**Also in 0.5:** HTML and JUnit reports, OpenAPI contracts, importing from Postman and OpenAPI, Digest, OAuth 2 and AWS Signature v4 auth, an Editor screen with syntax highlighting, and File, Edit, View and Help menus.

**Also in 0.3:** collections in four native formats (Bruno `.bru`, OpenCollection YAML, `.http` files and Hermetic's `.toml`), run from the CLI and opened, edited and saved in the app's Collections screen, changing only what you edit.

**Desktop app:** open, import and edit collections, edit any file, edit and send requests, catch webhooks on your machine and inspect them, save them as fixtures, replay them (as recorded or re-signed for Stripe, GitHub or Shopify), open folders of fixtures, and run test files in an environment with live results.

**CLI:** `send`, `test` (`--dev`, `--report`, `--junit`, `--contract`, `--bail`, `--data`, `--cassette`), `docs`, `import`, `mock`, `catch` (`--record`) and `replay` (`--sign`). See the [README](https://github.com/ShankarOnline/hermetic#readme) and `samples/`.

### Which file?

| System | Desktop app | CLI |
| --- | --- | --- |
| Windows 10/11 (x64) | `Hermetic_…_x64-setup.exe` (or `.msi`) | `hermetic-cli-…-windows-x64.zip` |
| macOS 11+ (Apple silicon and Intel) | `Hermetic_…_universal.dmg` | `…-macos-arm64.tar.gz` / `…-macos-x64.tar.gz` |
| Linux x64 | `.AppImage`, `.deb` or `.rpm` (amd64 / x86_64) | `…-linux-x64.tar.gz` |
| Linux ARM64, Raspberry Pi 4/5 (64-bit OS) | `.AppImage`, `.deb` or `.rpm` (aarch64 / arm64) | `…-linux-arm64.tar.gz` |

The **macOS** app and CLI are signed and notarized by Apple: they open normally.

The Windows and Linux builds are **not code-signed** yet:
- **Windows:** at "Windows protected your PC", choose *More info* → *Run anyway*.
- **Linux AppImage:** `chmod +x Hermetic_*.AppImage`, then run it.
