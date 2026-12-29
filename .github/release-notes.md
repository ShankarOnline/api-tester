A preview of **Hermetic**: hermetic API and webhook testing, as a desktop app and a CLI (`api-tester`). Formats may still change; feedback is welcome.

**Desktop app:** catch webhooks on your machine and inspect them, save them as fixtures, replay them (as recorded or re-signed for Stripe, GitHub or Shopify), open folders of fixtures, and run test files with live results.

**CLI:** `send`, `test`, `catch` (`--record`) and `replay` (`--sign`). See the [README](https://github.com/ShankarOnline/api-tester#readme) and `samples/`.

### Which file?

| System | Desktop app | CLI |
| --- | --- | --- |
| Windows 10/11 (x64) | `Hermetic_…_x64-setup.exe` (or `.msi`) | `hermetic-cli-…-windows-x64.zip` |
| macOS 11+ (Apple silicon and Intel) | `Hermetic_…_universal.dmg` | `…-macos-arm64.tar.gz` / `…-macos-x64.tar.gz` |
| Linux x64 | `.AppImage`, `.deb` or `.rpm` (amd64 / x86_64) | `…-linux-x64.tar.gz` |
| Linux ARM64, Raspberry Pi 4/5 (64-bit OS) | `.AppImage`, `.deb` or `.rpm` (aarch64 / arm64) | `…-linux-arm64.tar.gz` |

These builds are **not code-signed** yet:
- **Windows:** at "Windows protected your PC", choose *More info* → *Run anyway*.
- **macOS:** right-click the app → *Open* the first time (or System Settings → Privacy & Security → *Open Anyway*). For the CLI: `xattr -d com.apple.quarantine api-tester`.
- **Linux AppImage:** `chmod +x Hermetic_*.AppImage`, then run it.
