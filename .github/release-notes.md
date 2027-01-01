A preview of **Hermetic**: hermetic API and webhook testing, as a desktop app and a CLI (`hermetic`). Formats may still change; feedback is welcome.

**New in 0.3: your collections, in whatever format they're in.** Four formats are native and equal, run from the CLI and opened, edited and saved in the app's new **Collections** screen, changing only what you edit so git diffs stay small:

- **Bruno collections** (`.bru` files), run as they are with no import: environments, `.env`, inherited headers, auth and variables, JSON/text/XML/form/GraphQL bodies and Bruno's 28 assertion operators, ported to Rust. See [docs/bruno.md](https://github.com/ShankarOnline/hermetic/blob/main/docs/bruno.md).
- **OpenCollection YAML**, Bruno's newer format, written the way Bruno writes it.
- **`.http` files** from VS Code's REST Client, JetBrains IDEs and Visual Studio: file variables, `{{$guid}}` and the other generated values, environments from either tool, request chaining and `# @assert` checks. See [docs/http.md](https://github.com/ShankarOnline/hermetic/blob/main/docs/http.md).
- **Hermetic's own `.toml` files**, now as collections: `hermetic.toml` and `folder.toml` share variables, environments, headers and auth with every file below. See [docs/test-files.md](https://github.com/ShankarOnline/hermetic/blob/main/docs/test-files.md#collections-a-folder-of-test-files).

The Collections screen shows a collection as a folder tree with Bruno's request tabs, sends requests, runs a folder, adds requests, edits a collection's or folder's shared settings (⚙), and shows parameter descriptions.

**Desktop app:** open and edit collections, edit and send requests, catch webhooks on your machine and inspect them, save them as fixtures, replay them (as recorded or re-signed for Stripe, GitHub or Shopify), open folders of fixtures, and run test files in an environment with live results.

**CLI:** `send`, `test`, `catch` (`--record`) and `replay` (`--sign`). See the [README](https://github.com/ShankarOnline/hermetic#readme) and `samples/`.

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
