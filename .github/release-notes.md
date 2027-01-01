A preview of **Hermetic**: hermetic API and webhook testing, as a desktop app and a CLI (`hermetic`). Formats may still change; feedback is welcome.

**New in 0.8: git in the app, GraphQL and WebSocket.**

- **Git in the app**: the branch chip opens a panel with the changed files and their diffs, commit (checked for secrets first), pull and push. It runs the git you have installed, so your name, signing, hooks and credentials apply.
- **GraphQL tests** in `.toml` files: `graphql` and `variables`. A response with `errors` fails the test without you asking.
- **WebSocket tests**: a `ws://` or `wss://` URL with `send` and `receive`; the messages that come back are checked like a response body.

See [docs/git.md](https://github.com/ShankarOnline/hermetic/blob/main/docs/git.md) and [docs/test-files.md](https://github.com/ShankarOnline/hermetic/blob/main/docs/test-files.md).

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

The Windows and Linux builds are **not code-signed** yet:
- **Windows:** at "Windows protected your PC", choose *More info* → *Run anyway*.
- **Linux AppImage:** `chmod +x Hermetic_*.AppImage`, then run it.
