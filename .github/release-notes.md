**Hermetic 1.2**: hermetic API and webhook testing, as a desktop app and a CLI (`hermetic`). Free and open source, no account, no telemetry.

**New in 1.2: diagrams of your API, and an illustrated guide.**

- **Diagrams of the API you test.** `hermetic uml tests/` runs your tests and draws what it saw: a sequence diagram (each call in order, with status codes and which saved value feeds a later request), a data model (one class per JSON shape) and an overview of services and endpoints. Recorded webhooks are drawn too. The files are Mermaid, PlantUML, SVG and one `.drawio` file, the same every run, so they diff well in git. In the app: *Diagrams…* on the Collections screen and *API diagrams* on the Tests screen. Keys, tokens and passwords never appear in a diagram. See [docs/uml.md](https://github.com/ShankarOnline/hermetic/blob/main/docs/uml.md).
- **An illustrated User guide** for a first-time API tester: 22 screenshots and 9 diagrams that walk through a first request, checks, variables, collections, sign-in, webhooks, importing and offline runs, with a practice API that runs on your own computer. It is built in (Help, or `hermetic manual user-guide`), pictures included, and needs no network. See [docs/user-guide.md](https://github.com/ShankarOnline/hermetic/blob/main/docs/user-guide.md).
- The HTML test report now ends with the sequence diagram of the run.
- **Fixed:** the Help screen stayed visible under the other screens and took half the window (since 1.0).
- Files and commands from 1.0 and 1.1 work unchanged.

**Also in 1.1: every format equal, and gRPC.**

- **gRPC.** Call gRPC services from `.toml`, Bruno, OpenCollection and `.http` files: single calls and streams, with a `.proto` file or the server's own description (reflection), over TLS too, and recorded for offline runs. See [docs/grpc.md](https://github.com/ShankarOnline/hermetic/blob/main/docs/grpc.md) for what it does not do yet.
- **WebSocket and GraphQL in every format**, not only `.toml`, and GraphQL subscriptions.
- **Digest, OAuth 2 and AWS Signature sign-in** in `.toml` and `.http` files, as in Bruno and YAML files.
- **One change to know:** a GraphQL request in a Bruno, OpenCollection or `.http` file whose answer contains `errors` now fails, unless one of its checks looks at `errors`. Before, it passed.
- **Licence:** from this version Hermetic is under the GNU General Public License, version 3 or later, so it and everything built from it stays free. Versions up to 1.0.0 remain under Apache 2.0. See [COPYING.md](https://github.com/ShankarOnline/hermetic/blob/main/COPYING.md).
- Files written for 1.0 work unchanged. A file that uses the new features can say `hermetic = "1.1"` at the top, so an older Hermetic says clearly that it is too old.

**Also in 1.0: stable.**

- **Your files keep working.** Test files, collections, suites, fixtures, cassettes and the `hermetic` commands are stable: what works with 1.0 works with every 1.x version. The promise, and what it covers, is in [docs/stability.md](https://github.com/ShankarOnline/hermetic/blob/main/docs/stability.md). It is checked on every build against frozen copies of each format.
- **Help inside the app.** The whole handbook is built in: press F1 or open the Help screen, search it, and follow links between pages, with no network. *Save as HTML…* writes it as one file. On the command line, `hermetic manual` lists the pages, `hermetic manual auth` prints one, and `hermetic manual --out handbook.html` writes them all. It is also attached here as `hermetic-handbook-….html` and `.pdf`.
- `hermetic = "1.2"` at the top of a test file says which version it needs, so an older Hermetic says so clearly.
- **Check what you download**: every release has `SHA256SUMS`, a signed attestation for each file (`gh attestation verify FILE --repo ShankarOnline/hermetic`) and bills of materials (`*.cdx.json`). Dependencies are checked for known vulnerabilities and licences on every change. See [SECURITY.md](https://github.com/ShankarOnline/hermetic/blob/main/SECURITY.md#checking-a-download).
- **Nix**: `nix run github:ShankarOnline/hermetic#app` builds and runs the desktop app; `nix run github:ShankarOnline/hermetic` the CLI.

**Also in 0.8:** git in the app (changed files, diffs, commit, pull, push), GraphQL tests (`graphql`, `variables`) and WebSocket tests (`send`, `receive`) in `.toml` files.

**Also in 0.7:** imports from Insomnia, Hoppscotch and HAR; OAuth 2 sign-in in the browser (PKCE); secrets kept out of git (`.env`, the system keychain, `hermetic secrets`, the app asking before a save); and response queries (JSONPath in tests, `res('..items[?].id', fn)` in scripts, a filter box, `hermetic send --filter`).

**Also in 0.6:** suites (folders run in order, with data files), recorded responses played back offline (`--cassette`), and a mock server (`hermetic mock`).

**Also in 0.5:** HTML and JUnit reports, OpenAPI contracts, Digest and AWS Signature v4 auth, an Editor screen with syntax highlighting, and File, Edit, View and Help menus.

**Also in 0.3:** collections in four native formats (Bruno `.bru`, OpenCollection YAML, `.http` files and Hermetic's `.toml`), run from the CLI and opened, edited and saved in the app's Collections screen, changing only what you edit.

**Desktop app:** open, import and edit collections, edit any file, edit and send requests, catch webhooks on your machine and inspect them, save them as fixtures, replay them (as recorded or re-signed for Stripe, GitHub or Shopify), open folders of fixtures, and run test files in an environment with live results.

**CLI:** `send`, `test` (`--dev`, `--report`, `--junit`, `--contract`, `--bail`, `--data`, `--cassette`), `docs`, `import`, `mock`, `secrets`, `keychain`, `catch` (`--record`) and `replay` (`--sign`). See the [README](https://github.com/ShankarOnline/hermetic#readme) and `samples/`.

### Which file?

| System | Desktop app | CLI |
| --- | --- | --- |
| Windows 10/11 (x64) | `Hermetic_…_x64-setup.exe` (or `.msi`) | `hermetic-cli-…-windows-x64.zip` |
| macOS 11+ (Apple silicon and Intel) | `Hermetic_…_universal.dmg` | `…-macos-arm64.tar.gz` / `…-macos-x64.tar.gz` |
| Linux x64 | `.AppImage`, `.deb` or `.rpm` (amd64 / x86_64) | `…-linux-x64.tar.gz` |
| Linux ARM64, Raspberry Pi 4/5 (64-bit OS) | `.AppImage`, `.deb` or `.rpm` (aarch64 / arm64) | `…-linux-arm64.tar.gz` |

The **macOS** app and CLI are signed and notarized by Apple: they open normally.

The Windows and Linux builds are **not code-signed** yet ([Code signing policy](https://github.com/ShankarOnline/hermetic/blob/main/docs/code-signing-policy.md)):
- **Windows:** at "Windows protected your PC", choose *More info* → *Run anyway*.
- **Linux AppImage:** `chmod +x Hermetic_*.AppImage`, then run it.
