A preview of **Hermetic**: hermetic API and webhook testing, as a desktop app and a CLI (`hermetic`). Formats may still change; feedback is welcome.

**New in 0.5: runs you can trust in CI, more auth, and the app as a desktop app.**

- **Reports**: `hermetic test --report report.html` writes one self-contained page of the run (every request and response, secrets hidden), and `--junit results.xml` a JUnit file for CI. See [docs/ci.md](https://github.com/ShankarOnline/hermetic/blob/main/docs/ci.md).
- **Contracts**: `hermetic test --contract openapi.yaml` checks each response against your API's OpenAPI description: a documented path, method, status and content type, and a body that fits its schema.
- **Import** from Postman (collections v2.0 and v2.1, and environments) and OpenAPI 3 into a Bruno collection, with `hermetic import` or **Import…** in the app. See [docs/import.md](https://github.com/ShankarOnline/hermetic/blob/main/docs/import.md).
- **More auth**: Digest, OAuth 2 (client credentials and password; the token fetched once a run) and AWS Signature v4, in Bruno and OpenCollection files and the app's Auth tabs. See [docs/auth.md](https://github.com/ShankarOnline/hermetic/blob/main/docs/auth.md).
- **Editor**: a new screen to edit any file with syntax highlighting (HTML, JavaScript, TypeScript, Rust, Markdown, JSON, YAML, TOML, CSS and about a hundred more), with tabs, find and replace, and line endings kept. Open files with Ctrl+O or drop them on the window.
- **Menus**: File, Edit, View and Help, Help links to the docs, and an About box.

**Also in 0.4:** scripts (Bruno, Postman and JetBrains styles, sandboxed by default) and `hermetic docs`, which writes an OpenAPI 3.1 file from what your tests saw.

**Also in 0.3:** collections in four native formats (Bruno `.bru`, OpenCollection YAML, `.http` files and Hermetic's `.toml`), run from the CLI and opened, edited and saved in the app's Collections screen, changing only what you edit.

**Desktop app:** open, import and edit collections, edit any file, edit and send requests, catch webhooks on your machine and inspect them, save them as fixtures, replay them (as recorded or re-signed for Stripe, GitHub or Shopify), open folders of fixtures, and run test files in an environment with live results.

**CLI:** `send`, `test` (`--dev`, `--report`, `--junit`, `--contract`), `docs`, `import`, `catch` (`--record`) and `replay` (`--sign`). See the [README](https://github.com/ShankarOnline/hermetic#readme) and `samples/`.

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
