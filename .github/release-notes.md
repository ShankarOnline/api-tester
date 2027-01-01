A preview of **Hermetic**: hermetic API and webhook testing, as a desktop app and a CLI (`hermetic`). Formats may still change; feedback is welcome.

**New in 0.4: scripts, and API docs from your tests.**

- **Scripts** run before a request and after its response, as written for **Bruno** (`bru`, `req`, `res`, `test`, `expect`), **Postman** (`pm`) or the **JetBrains HTTP Client** (`client`, `response`), in `.bru`, OpenCollection YAML, `.http` and `.toml` files. Collection and folder scripts run around each request's own, as in Bruno. Edit them in the app's Script and Tests tabs; `console.log` output shows under Checks. See [docs/scripts.md](https://github.com/ShankarOnline/hermetic/blob/main/docs/scripts.md).
- **Safe Mode by default**: scripts run in a sandbox (QuickJS, built in) with no files, network or processes, and time and memory limits. **Developer Mode** (`hermetic test --dev`, or the switch under a collection in the app) lets a `#!python3`, `#!node` or other `#!` script run as an external command. A repository can't turn it on for itself.
- **`hermetic docs`** runs your tests and writes an **OpenAPI 3.1** file from what they sent and got back: paths and parameters, JSON schemas merged across responses, status codes, auth schemes and webhooks, with secrets redacted from examples. Hand edits are kept on the next run (a three-way merge). `--html` writes one page that shows it with Redoc. See [docs/api-docs.md](https://github.com/ShankarOnline/hermetic/blob/main/docs/api-docs.md).

**Also in 0.3:** collections in four native formats (Bruno `.bru`, OpenCollection YAML, `.http` files and Hermetic's `.toml`), run from the CLI and opened, edited and saved in the app's Collections screen, changing only what you edit.

**Desktop app:** open and edit collections, edit and send requests, catch webhooks on your machine and inspect them, save them as fixtures, replay them (as recorded or re-signed for Stripe, GitHub or Shopify), open folders of fixtures, and run test files in an environment with live results.

**CLI:** `send`, `test` (`--dev`), `docs`, `catch` (`--record`) and `replay` (`--sign`). See the [README](https://github.com/ShankarOnline/hermetic#readme) and `samples/`.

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
