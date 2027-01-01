A preview of **Hermetic**: hermetic API and webhook testing, as a desktop app and a CLI (`hermetic`). Formats may still change; feedback is welcome.

**New in 0.7: coming from other tools, and keeping secrets out of git.**

- **Import from Insomnia, Hoppscotch and HAR**, as well as Postman and OpenAPI: `hermetic import` or Import… in the app. Insomnia's scripts run as they are.
- **OAuth 2 sign-in in the browser**: the authorization code grant with PKCE. The token is kept in your cache folder, not the collection, and refreshed when it runs out.
- **Secrets stay out of git**: a `.env` file gives `{{process.env.NAME}}` in every format; `{{keychain.NAME}}` reads the system keychain (`hermetic keychain set NAME`); `hermetic secrets` finds passwords, tokens and keys written into a collection, for a pre-commit hook or CI; and the app asks before saving one.
- **Response queries**: JSONPath in test files (`"$.items[?(@.sku == 'tea')].price" = [450]`), Bruno's `res('..items[?].id', fn)` in scripts, a filter box on the response in the app, and `hermetic send --filter`.
- The CLI's tests now run on Windows and macOS as well as Linux; test names read the same on every system.

See [docs/import.md](https://github.com/ShankarOnline/hermetic/blob/main/docs/import.md), [docs/auth.md](https://github.com/ShankarOnline/hermetic/blob/main/docs/auth.md) and [docs/secrets.md](https://github.com/ShankarOnline/hermetic/blob/main/docs/secrets.md).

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
