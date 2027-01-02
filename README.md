<p align="center"><img src="app/hermetic-logo.svg" width="72" height="72" alt=""></p>

# Hermetic

**Hermetic API and webhook testing.** Build and send API requests in a
desktop editor or write them as small TOML files, kept in your git repo like
code. Webhooks are part of the test: Hermetic catches them on your own
machine, checks them (signatures included), records them and replays them,
all offline. No account, no cloud, no telemetry.

It comes as a command-line tool (`hermetic`) and a desktop app for Windows,
macOS and Linux (including 64-bit Raspberry Pi OS).

**New to API testing?** Start with the [User guide](docs/user-guide.md):
the basic jobs one at a time, with a screenshot of each screen and a
diagram of what is going on, from a first request to catching a webhook.

> **Stable since version 1.0.** The file formats and commands are stable:
> what works with 1.0 keeps working with every 1.x version. See
> [What stays the same](docs/stability.md). Feedback and issues are welcome.

## Download

Get the desktop app and the CLI from the
[latest release](https://github.com/ShankarOnline/hermetic/releases) or from
[toggleminds.com/hermetic](https://toggleminds.com/hermetic/).

| System | Desktop app | CLI |
| --- | --- | --- |
| Windows 10/11 (x64) | `…_x64-setup.exe` or `.msi` | `hermetic-cli-…-windows-x64.zip` |
| macOS 11+ (Apple silicon and Intel) | `…_universal.dmg` | `…-macos-arm64.tar.gz`, `…-macos-x64.tar.gz` |
| Linux x64 | `.AppImage`, `.deb`, `.rpm` | `…-linux-x64.tar.gz` |
| Linux ARM64 / Raspberry Pi 4–5 | `.AppImage`, `.deb`, `.rpm` | `…-linux-arm64.tar.gz` |

The macOS app and CLI are signed with a Developer ID and notarized by Apple, so
they open normally. The Windows and Linux builds are not code-signed yet
(Windows signing is being applied for: see the
[Code signing policy](docs/code-signing-policy.md), which also says what
Hermetic does with your data and how to remove it):

- **Windows:** SmartScreen says "Windows protected your PC": choose *More info*,
  then *Run anyway*.
- **Linux AppImage:** `chmod +x Hermetic_*.AppImage` and run it.

Every release also has a `SHA256SUMS` file, a signed attestation for each
download (`gh attestation verify FILE --repo ShankarOnline/hermetic`) and
bills of materials (`*.cdx.json`): see
[Checking a download](SECURITY.md#checking-a-download).

## The desktop app

- **Request editor:** requests in a sidebar; method, URL (variables
  highlighted) and Send; tabs for query parameters, body, headers, checks
  and values to save; the response with status, time, size and
  line-numbered, coloured JSON. Pick an environment and see the git branch
  at the top. Paste a curl command to make a request, or copy one out as
  curl. Saving keeps your file's comments and layout, so diffs stay small.
- **Webhooks:** start a catcher on a local port, point your app (or Stripe,
  GitHub…) at it, and see each webhook live with its headers and body.
  Save any of them as a fixture file.
- **Replay:** send a caught webhook or a saved fixture to your handler again,
  as recorded or re-signed for Stripe, GitHub or Shopify with your test
  secret. The secret stays in memory and is never saved.
- **Fixtures:** open a folder of fixtures to browse and replay them.
- **Tests:** add test files, edit them, and run them in an environment;
  each test's result appears as soon as it finishes, with what went wrong
  when one fails.
- **Editor:** a text editor for a quick edit of any file, with syntax
  highlighting for HTML, JavaScript, TypeScript, Rust, Markdown (and the
  code in it), JSON, YAML, TOML, CSS and about a hundred more languages.
  Tabs, find and replace (Ctrl+F), per-file undo, line wrap, and files keep
  their line endings. Open files with Ctrl+O or drop them on the window.
- **Git:** the branch chip opens a panel with the changed files and their
  diffs, commit (checked for secrets first), pull and push, using the git
  you have installed. See [docs/git.md](docs/git.md).
- **Menus:** File, Edit, View and Help, as a desktop app has: Ctrl+1 to 5
  switch screens, and About shows the version.
- **Help, built in:** the whole handbook (this page and everything in
  `docs/`) is inside the app, for the version you run: F1 or the Help
  screen, with search, and no network needed. It starts with an
  illustrated [User guide](docs/user-guide.md), whose screenshots and
  diagrams are inside the app too. *Save as HTML…* writes it
  as one file to keep, send or print to PDF. On the command line,
  `hermetic manual --out handbook.html` writes the same file. Each release also has it as
  `hermetic-handbook-….html` and `.pdf`.

## The CLI

```sh
hermetic send https://example.com                   # one request
hermetic send https://example.com/api --filter '$.items[*].id'   # part of its JSON
hermetic test samples/example.toml                  # run test files
hermetic test api/*.toml --env staging              # ... in an environment
hermetic test api/ --report report.html --junit junit.xml  # ... with reports for CI
hermetic test api/ --contract openapi.yaml           # ... checked against OpenAPI
hermetic catch --port 7878 --record fixtures/       # catch (and save) webhooks
hermetic replay fixtures/*.toml --to http://localhost:3000/webhooks \
  --sign stripe --secret-env STRIPE_WEBHOOK_SECRET    # send them again, re-signed
hermetic docs api/ --html api.html                  # API docs from the tests
hermetic import shop.postman_collection.json --to shop/   # from Postman or OpenAPI
```

A test file is a list of requests and what to expect back:

```toml
[vars]
base_url = "https://api.example.com"

[env.local]                            # hermetic test --env local
base_url = "http://localhost:3000"

[[test]]
name = "create a payment"
method = "POST"
url = "/payments"                      # added to {{base_url}}
json = { amount = 2500, currency = "inr" }
save = { payment_id = "/id" }          # use {{payment_id}} in later tests

[test.expect]
status = 201
json = { "/status" = "pending" }

[[test]]
name = "get the payment"
url = "/payments/{{payment_id}}"
query = { expand = "customer" }
expect.status = 200
```

A test can also wait for the webhook your app sends because of the request
(`[test.webhook]`, delivered to the file's own catcher at `{{catcher}}`),
check its signature, and replay recorded fixtures. See [`samples/`](samples/)
for working examples of each, and [docs/test-files.md](docs/test-files.md)
for the whole format.

**GraphQL and WebSocket** tests are a key each: `graphql` (with
`variables`) sends a query and fails the test if the response has
`errors`; a `ws://` URL with `send = ["hello"]` opens a WebSocket, and the
messages that come back are checked like a response body; `graphql`
with a `ws://` URL is a subscription. WebSocket requests in Bruno
collections and `.http` files (`WEBSOCKET ws://...`) run the same way,
and a GraphQL request fails on `errors` in every format. Checks and
saved values take a JSON Pointer (`/items/0/id`) or a JSONPath
(`$.items[?(@.sku == 'tea')].price`).

**gRPC** is a key too: `grpc = "helloworld.Greeter/SayHello"` calls that
method at a `grpc://` URL, with `json` as the message and the answer
checked as JSON. The messages are described by the service's `.proto`
file, or by the server itself when it has reflection on. Streams work,
and so do Bruno's gRPC requests and `GRPC` requests in `.http` files.
See [docs/grpc.md](docs/grpc.md).

**Bruno collections** run as they are, with no import, in `.bru` or
OpenCollection YAML: `hermetic test my-api --env Local` runs the collection
in `my-api` (environments, inherited headers, auth and variables, and its
`assert` blocks). In the app, the **Collections** screen opens one as a
folder tree with Bruno's request tabs, and saves edits back to the `.bru`
or `.yml` files. See [docs/bruno.md](docs/bruno.md) for what runs today.

**`.http` files** from VS Code's REST Client, JetBrains IDEs and Visual
Studio run too: `hermetic test api.http --env local` sends each request in
order, with file variables, `{{$guid}}` and the other generated values,
environments from `http-client.env.json` or VS Code's settings, and
`{{login.response.body.$.token}}` passing values from one response to the
next request. A `# @assert res.status eq 200` comment adds a check, and the
other tools read it as a comment. The app's **Collections** screen opens a
folder of them as a tree and edits them request by request. See
[docs/http.md](docs/http.md).

**Scripts** run before a request and after its response, written for
Bruno (`bru`, `req`, `res`, `test`, `expect`), Postman (`pm`) or the
JetBrains HTTP Client (`client`), in any of the formats. They run in a
sandbox with no files, network or processes; Developer Mode (`--dev`) lets
a script be an external command in any language. See
[docs/scripts.md](docs/scripts.md).

**Auth**: Basic, Bearer, API keys, Digest, OAuth 2 (signing in in the
browser with PKCE, client credentials and password; the token fetched
once) and AWS Signature v4, set on a request, folder or collection, in
every format: Bruno, OpenCollection, `.toml` and `.http` files. See
[docs/auth.md](docs/auth.md).

**Secrets stay out of git**: a `.env` file gives `{{process.env.NAME}}`
and the system keychain gives `{{keychain.NAME}}` in every format,
`hermetic secrets` finds passwords, tokens and keys
written into a collection (for a pre-commit hook or CI), and the app asks
before saving one. See [docs/secrets.md](docs/secrets.md).

**Coming from Postman, Insomnia or Hoppscotch?** `hermetic import` (or
**Import…** in the app) turns their collections and environments, a HAR
file from the browser, or an OpenAPI description into a Bruno collection,
scripts and all. See [docs/import.md](docs/import.md).

**Suites, data files, recorded responses and mocks**: `hermetic test
smoke.suite.toml` runs folders in order with stop-on-failure, repeats and a
CSV or JSON data file (one run per row). `--cassette` records responses
once and plays them back offline after that, webhooks included, so CI runs
are the same every time. `hermetic mock` serves a recording or an OpenAPI
file as a local API. See [docs/suites.md](docs/suites.md).

**API docs when nobody wrote any**: `hermetic docs` runs your tests and
writes an OpenAPI 3.1 file from what they sent and got back (paths and
parameters, JSON schemas merged across responses, status codes, auth,
webhooks), plus an HTML page to publish. Hand edits to the file are kept
on the next run. See [docs/api-docs.md](docs/api-docs.md).

**Diagrams of your API**: `hermetic uml` runs your tests and draws what
they saw: a sequence diagram of the run (requests, answers, webhooks
coming back, and values saved from one response and used in a later
request), a class diagram of the JSON, and an overview of the services and
their endpoints. It writes Mermaid and PlantUML text, SVG pictures, and a
`.drawio` file to open and edit; secrets are never shown. The app has it
as **API diagrams**. See [docs/uml.md](docs/uml.md).

**Hermetic's own `.toml` test files** make a collection too: put a
`hermetic.toml` at the top of a folder (and `folder.toml` in subfolders) for
variables, environments, headers and auth that every file below shares. The
Collections screen opens it like a Bruno collection, and its ⚙ buttons edit
a collection's or folder's settings in any of the formats. See
[Collections](docs/test-files.md#collections-a-folder-of-test-files).

### The handbook, offline

All of this documentation is inside the program, so it can be read with no
internet, for exactly the version you have:

```sh
hermetic manual                      # the list of pages
hermetic manual auth                 # print a page (add `| less` to scroll)
hermetic manual user-guide           # the User guide (pictures as a line of words)
hermetic manual --out handbook.html  # every page as one HTML file, pictures included
```

The desktop app has the same pages on its Help screen (F1). Online or
offline is your choice: *Read online* there opens the newest version of a
page in your browser, and each release has the handbook to download as
one HTML file and as a PDF.

## Build from source

With [Nix](https://nixos.org) (flakes):

```sh
nix build                      # the CLI, in ./result/bin/hermetic
nix build .#app                # the desktop app (Linux), in ./result/bin/hermetic-app
nix flake check                # tests, clippy and formatting
nix develop .#app              # a shell for the desktop app
cd app && bun install && cargo tauri dev
```

Or run either straight from GitHub, with nothing cloned:
`nix run github:ShankarOnline/hermetic -- test api.toml` for the CLI and
`nix run github:ShankarOnline/hermetic#app` for the app. Both are built in
the Nix sandbox with no network, from pinned inputs: the Rust crates from
the `Cargo.lock` files and the app's JavaScript packages from
`app/bun.nix` (made from `bun.lock` by `.github/scripts/bun-nix.ts`).

Without Nix you need Rust (stable) and, for the app, [Bun](https://bun.sh) and
the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your
system:

```sh
cargo build --release          # the CLI, in target/release/hermetic
cd app && bun install && bun run tauri build
```

The engine is a Rust library (`src/`); the CLI (`src/main.rs`) and the desktop
app (`app/`, Tauri 2 with Svelte 5) both use it, so they behave the same.
## Principles, security and plans

- [PRINCIPLES.md](PRINCIPLES.md): free and open source (the Open Source
  Definition and the four freedoms), local-first, secure by design (OWASP),
  collections as code.
- [SECURITY.md](SECURITY.md): how to report a vulnerability privately.
- [ROADMAP.md](ROADMAP.md): what's done, what's next (Bruno collections,
  scripts, API docs generation, IDE plugins) and later.

## License

[GNU General Public License, version 3 or later](LICENSE): free to use
for anything, and anyone who shares a changed version shares its source
too, so improvements stay free. See [COPYING.md](COPYING.md). (Versions up
to 1.0.0 were released under the Apache License 2.0.) Made by
[ToggleMinds](https://toggleminds.com).
