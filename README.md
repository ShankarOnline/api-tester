<p align="center"><img src="app/hermetic-logo.svg" width="72" height="72" alt=""></p>

# Hermetic

**Hermetic API and webhook testing.** Write API tests as small TOML files, and
make webhooks part of the test: Hermetic catches them on your own machine,
checks them (signatures included), records them and replays them, all offline.

It comes as a command-line tool (`api-tester`) and a desktop app for Windows,
macOS and Linux (including 64-bit Raspberry Pi OS).

> **Preview.** Hermetic is young (version 0.1). The file formats may still
> change. Feedback and issues are welcome.

## Download

Get the desktop app and the CLI from the
[latest release](https://github.com/ShankarOnline/api-tester/releases) or from
[toggleminds.com/hermetic](https://toggleminds.com/hermetic/).

| System | Desktop app | CLI |
| --- | --- | --- |
| Windows 10/11 (x64) | `…_x64-setup.exe` or `.msi` | `hermetic-cli-…-windows-x64.zip` |
| macOS 11+ (Apple silicon and Intel) | `…_universal.dmg` | `…-macos-arm64.tar.gz`, `…-macos-x64.tar.gz` |
| Linux x64 | `.AppImage`, `.deb`, `.rpm` | `…-linux-x64.tar.gz` |
| Linux ARM64 / Raspberry Pi 4–5 | `.AppImage`, `.deb`, `.rpm` | `…-linux-arm64.tar.gz` |

The builds are not code-signed yet, so your system will warn the first time:

- **Windows:** SmartScreen says "Windows protected your PC": choose *More info*,
  then *Run anyway*.
- **macOS:** open the app once with right-click → *Open* (or allow it in
  System Settings → Privacy & Security → *Open Anyway*).
- **Linux AppImage:** `chmod +x Hermetic_*.AppImage` and run it.

## The desktop app

- **Webhooks:** start a catcher on a local port, point your app (or Stripe,
  GitHub…) at it, and see each webhook live with its headers and body.
  Save any of them as a fixture file.
- **Replay:** send a caught webhook or a saved fixture to your handler again,
  as recorded or re-signed for Stripe, GitHub or Shopify with your test
  secret. The secret stays in memory and is never saved.
- **Fixtures:** open a folder of fixtures to browse and replay them.
- **Tests:** add test files and run them; each test's result appears as soon
  as it finishes, with what went wrong when one fails.

## The CLI

```sh
api-tester send https://example.com                   # one request
api-tester test samples/example.toml                  # run test files
api-tester catch --port 7878 --record fixtures/       # catch (and save) webhooks
api-tester replay fixtures/*.toml --to http://localhost:3000/webhooks \
  --sign stripe --secret-env STRIPE_WEBHOOK_SECRET    # send them again, re-signed
```

A test file is a list of requests and what to expect back:

```toml
[vars]
base = "http://localhost:3000"

[[test]]
name = "create a payment"
method = "POST"
url = "{{base}}/payments"
json = { amount = 2500, currency = "inr" }
save = { payment_id = "/id" }          # use {{payment_id}} in later tests

[test.expect]
status = 201
json = { "/status" = "pending" }
```

A test can also wait for the webhook your app sends because of the request
(`[test.webhook]`, delivered to the file's own catcher at `{{catcher}}`),
check its signature, and replay recorded fixtures. See [`samples/`](samples/)
for working examples of each.

## Build from source

With [Nix](https://nixos.org) (flakes):

```sh
nix build                      # the CLI, in ./result/bin/api-tester
nix flake check                # tests, clippy and formatting
nix develop .#app              # a shell for the desktop app
cd app && bun install && cargo tauri dev
```

Without Nix you need Rust (stable) and, for the app, [Bun](https://bun.sh) and
the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your
system:

```sh
cargo build --release          # the CLI, in target/release/api-tester
cd app && bun install && bun run tauri build
```

The engine is a Rust library (`src/`); the CLI (`src/main.rs`) and the desktop
app (`app/`, Tauri 2 with Svelte 5) both use it, so they behave the same.
Plans are in [ROADMAP.md](ROADMAP.md).

## License

[Apache License 2.0](LICENSE). Made by [ToggleMinds](https://toggleminds.com).
