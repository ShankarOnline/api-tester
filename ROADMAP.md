# Roadmap

Hermetic is an open-source, local-first API and webhook tester: collections
are plain files in your git repo, everything runs on your own machine, and
webhooks are part of the test. It is built 1 hour a day, so milestones are
ordered, not dated. How it is built is in [PRINCIPLES.md](PRINCIPLES.md).

Longer term (2027–2030) Hermetic is the first tool of a lightweight suite of
apps that run on Nix and Raspberry-Pi-class machines.

## Done

**v0.1: the engine, the CLI and the desktop app** (released, signed and
notarized on macOS)

- [x] Rust engine and `hermetic` CLI; Nix build (`nix build`, `nix flake check`)
- [x] Send a request; test files with checks on status, headers, body text
      and JSON (JSON Pointers)
- [x] Variables, and chaining: save a value from one response for the next
- [x] Local webhook catcher, with no public URL needed
- [x] Wait for a webhook in a test and check it like a response
- [x] Record webhooks as fixtures and replay them offline
- [x] Verify and re-sign HMAC signatures (Stripe, GitHub, Shopify)
- [x] Desktop app (Tauri 2, Svelte 5): webhook inspector (live list, save as
      fixture, replay with re-signing, open a folder of fixtures) and a Tests
      screen with live per-test results
- [x] Releases for Windows, macOS (universal) and Linux x64/ARM64, including
      Raspberry Pi; the website at toggleminds.com/hermetic

**v0.2: the request editor and environments** (released)

- [x] Request editor laid out like Bruno: requests in a sidebar; method, URL
      with highlighted variables and Send; Params, Body, Headers, Checks and
      Save tabs; the response with status, time, size and line-numbered JSON;
      git branch and environment at the top; saving keeps comments and layout
- [x] Environments: `[env.NAME]` with their own `base_url`, paths joined to
      it, `query` tables, `--env` on the CLI
- [x] curl: paste a command as a request, copy a request as curl
- [x] [PRINCIPLES.md](PRINCIPLES.md), [SECURITY.md](SECURITY.md) and the
      [test file reference](docs/test-files.md)

## v0.3, Bruno collections, in Rust (released)

Bruno ([usebruno/bruno](https://github.com/usebruno/bruno)) is the model for
Hermetic's beliefs and interface, and its code is the foundation: ported to
Rust package by package. See [Licensing the Bruno port](#licensing-the-bruno-port).

- [x] **Run Bruno collections from the CLI** as they are: `.bru` files read
      and written losslessly (all 246 files of Bruno's own test collection
      round-trip exactly), environments, `.env` and `{{process.env.NAME}}`,
      inherited headers, auth (Basic, Bearer, API key) and variables, JSON,
      text, XML, form and GraphQL bodies, Bruno's 28 assertion operators in
      Rust, and post-response variables. See [docs/bruno.md](docs/bruno.md)
- [x] **Bruno collections in the desktop app**: a Collections screen with
      the folder tree, Bruno's request tabs (Params with on/off switches
      kept in step with the URL, Body, Headers, Auth, Vars, Assert, Script,
      Tests, Docs), send, run a folder, new requests, and saving back to
      `.bru` changing only what was edited
- [x] **OpenCollection YAML collections** read, sent, run and saved, in
      the CLI and the app: saving rewrites only what changed and writes YAML
      the way Bruno does (all 575 of Bruno's e2e YAML fixtures read back the
      same; every request in them saves and reads back as saved)
- [x] **REST Client `.http` files** run from the command line and the app's
      Tests screen (VS Code REST Client, JetBrains and Visual Studio
      flavours): file variables, generated values like `{{$guid}}`,
      environments from either tool, request chaining, `curl` requests,
      GraphQL, and `# @assert` checks; edited in the app's Collections
      screen request by request, saving only what changed (all 761
      requests in 100 real files from GitHub save back as edited). See
      [docs/http.md](docs/http.md)
- [x] **Collection formats, all native and equal**: Bruno `.bru` files,
      OpenCollection YAML, Hermetic `.toml`, and REST Client `.http` files,
      each read, run, edited in the app and written back, so a Bruno or
      REST Client repo opens in Hermetic as it is. (Ports `bruno-lang`,
      `bruno-schema`, `bruno-filestore`.)
- [x] **Collections as folders** for Hermetic's own `.toml` files too: a
      folder with `hermetic.toml` (and `folder.toml` in subfolders) shown as
      a tree, with collection- and folder-level variables, headers and
      auth. See [Collections](docs/test-files.md#collections-a-folder-of-test-files)
- [x] **Editing collection and folder settings in the app** (the ⚙ on a
      folder): headers, variables and auth, saved to `collection.bru` /
      `folder.bru`, `opencollection.yml` / `folder.yml`, or `hermetic.toml`
      / `folder.toml`, changing only what was edited (all 292 settings files
      in Bruno's own collections save back as edited)
- [x] **Parameter descriptions**: Bruno's `@description` and
      OpenCollection's `description` on parameters, headers and variables,
      shown and edited in the app
- [x] **Collection and folder environments**, shared by every test file in
      them (`[env.NAME]` in `hermetic.toml` or `folder.toml`)

## v0.4, scripts and API docs (released)

- [x] **Pre- and post-request scripts**, like Bruno: JavaScript in an
      embedded engine (QuickJS, through `rquickjs`) with Bruno's `bru`,
      `req`, `res`, `test` and `expect`, Postman's `pm` and the JetBrains
      `client`/`response`; collection and folder scripts around a request's
      own; external commands (Node, Python, Bash, …) fed JSON. In `.bru`,
      YAML, `.http` and `.toml` files, run from the CLI and edited in the
      app's Script and Tests tabs. See [docs/scripts.md](docs/scripts.md).
      (Ports `bruno-js`.)
- [x] **Safe Mode and Developer Mode**: scripts run sandboxed by default (no
      files, network or processes, with time and memory limits); Developer
      Mode (`--dev`, or the app's switch, remembered per collection on this
      computer) is needed for external commands
- [ ] Rhai scripts and no-code steps
- [x] **API docs when the developer wrote none**: infer an OpenAPI 3.1 spec
      (Swagger / FastAPI style) from the requests Hermetic sends and the
      responses it sees: paths with parameters (`/users/{id}`), methods,
      query and headers, request and response JSON schemas merged across
      responses, examples (secrets redacted), status codes, auth and
      webhooks. `hermetic docs` writes `openapi.yaml` into the repo
      (reviewed like code; hand edits kept on the next run by a three-way
      merge) and `--html` publishes it as one page with Redoc. See
      [docs/api-docs.md](docs/api-docs.md).
- [ ] A Docusaurus site of its own (today: point
      docusaurus-plugin-openapi-docs at `openapi.yaml`), and API docs from
      the desktop app

## v0.5, runs you can trust in CI (released)

- [x] **Reports**: `hermetic test --report report.html`, one
      self-contained page to attach to a CI run or a pull request, and
      `--junit junit.xml` for CI systems; secrets left out. See
      [docs/ci.md](docs/ci.md).
- [x] **Contracts**: `hermetic test --contract openapi.yaml` checks each
      response against the API's OpenAPI description (the one `hermetic
      docs` writes, or your own): a documented path, method, status and
      content type, and a body that fits its schema. See
      [docs/ci.md](docs/ci.md#contracts).
- [x] **Importers**: Postman collections (v2.0, v2.1) and environments,
      and OpenAPI 3 files, into Bruno collections, with `hermetic import` or
      Import… in the app. See
      [docs/import.md](docs/import.md).
- [x] **More auth**: Digest, OAuth 2 (client credentials and password
      grants, the token fetched once per run) and AWS Signature v4, in Bruno
      and OpenCollection files and the app's Auth tab. See
      [docs/auth.md](docs/auth.md).
- [x] **The app as a desktop app**: File, Edit, View and Help menus, Help
      links to the docs, an About box, and an **Editor** screen for a quick
      edit of any file with syntax highlighting (HTML, JavaScript, Rust,
      Markdown, JSON, YAML, TOML and more)

## v0.6, runs that are the same every time (released)

- [x] **Suites**: ordered runs of folders in one environment (stop on
      failure, repeat, data files), from the app and the CLI. See
      [docs/suites.md](docs/suites.md).
- [x] **Recorded API responses** (like VCR cassettes): run tests offline and
      the same every time in CI, webhooks included
- [x] **Mock server** from a recording or an OpenAPI file

## v0.7, coming from other tools (released)

- [x] **Importers** for Insomnia (v4, v5), Hoppscotch (collections and
      environments) and HAR files; Insomnia's scripts run as they are. See
      [docs/import.md](docs/import.md).
- [x] **OAuth 2 sign-in in the browser**: the authorization code grant,
      with PKCE; tokens kept in the user's cache folder and refreshed. See
      [docs/auth.md](docs/auth.md#signing-in-in-the-browser).
- [x] **Secrets never land in git**: a git-ignored `.env` file in every
      format, `hermetic secrets` to find secrets written out, and the app
      asks before saving one. See [docs/secrets.md](docs/secrets.md).
- [x] **Secrets from the OS keychain**: `{{keychain.NAME}}`, set with
      `hermetic keychain set NAME` (macOS Keychain, Windows Credential
      Manager, Secret Service on Linux)
- [x] **Response queries and filters**: JSONPath in test files
      (`expect.json`, `save`), Bruno's `res('..items[?].id', fn)` in scripts
      (ports `bruno-query`), a filter box on the response in the app and
      `hermetic send --filter`

## v0.8, git and more kinds of request (released)

- [x] **Git in the app**: changed files and their diffs, commit (checked
      for secrets first), pull and push, run with the git you have
      installed so your signing, hooks and credentials apply
- [x] **GraphQL in `.toml` tests**: `graphql` and `variables`, failing on
      `errors` in the response; edited in the app
- [x] **WebSocket tests** in `.toml` files: `send`, `receive`, and the
      messages checked like a response

## v1.0, stable (released)

- [x] **Supply chain**: every dependency checked in CI for known
      vulnerabilities, its licence and where it comes from (`cargo deny`,
      `bun audit`), and again every week; with each release, CycloneDX
      SBOMs, `SHA256SUMS` and a signed attestation for every download
- [x] **Nix package for the desktop app** (`nix build .#app`): crane for
      the Rust side, bun2nix for the JavaScript packages, no network
- [x] **The handbook inside the program**: every page of the docs in the
      app's Help screen (F1), searchable and offline; `hermetic manual`
      and *Save as HTML…* write it as one file; each release has it as
      HTML and PDF
- [x] **File formats and commands stable**, with a promise not to break
      them ([docs/stability.md](docs/stability.md)), checked by tests
      against frozen copies of each format; `hermetic = "1.2"` in a file
      says which version it needs

## v1.1, every format equal (released)

- [x] **Digest, OAuth 2 and AWS Signature in every format**: an `auth`
      table in `.toml` tests, `hermetic.toml` and `folder.toml`; in
      `.http` files, `Authorization: Digest user password`, REST Client's
      `AWS` header and JetBrains' OAuth 2 settings with
      `{{$auth.token("name")}}`; all edited on the app's Auth tab. See
      [docs/auth.md](docs/auth.md).
- [x] **WebSocket requests in every format**: Bruno's `ws` requests
      (`.bru` and OpenCollection YAML) and JetBrains' `WEBSOCKET` requests
      in `.http` files connect, send their messages and have the answers
      checked, as `.toml` tests do. See
      [docs/bruno.md](docs/bruno.md#graphql-and-websocket) and
      [docs/http.md](docs/http.md#websocket-and-graphql).
- [x] **GraphQL the same everywhere**: a response with `errors` fails
      the request in Bruno, OpenCollection and `.http` files too (unless
      it checks `errors` itself), and JetBrains' `GRAPHQL url` requests
      are read
- [x] **GraphQL subscriptions**: a GraphQL request to a `ws://` URL
      subscribes and checks the results, in every format
      (`graphql-transport-ws` and the older `graphql-ws`)
- [x] **gRPC**: a `grpc` key in `.toml` tests, Bruno's gRPC requests
      (`.bru` and OpenCollection YAML) and JetBrains' `GRPC` requests in
      `.http` files call a method and check the answer as JSON. The
      messages come from the service's `.proto` file or, with none, from
      the server (reflection). One message or a stream, either way; plain
      or TLS; recorded and played back by `--cassette`. See
      [docs/grpc.md](docs/grpc.md).

## v1.2, diagrams and an illustrated guide (released)

- [x] **Diagrams of the API, from the tests**: `hermetic uml` runs the
      tests (or plays a cassette) and draws what they saw: a sequence
      diagram of the run, with webhooks coming back, the OAuth 2 token
      fetch, and values saved from one response and used in a later
      request; a class diagram of the JSON in requests, responses and
      webhooks; and an overview of the services, their endpoints and
      which need auth. Written as Mermaid and PlantUML text, as SVG
      pictures drawn by Hermetic itself, and as a `.drawio` file to open
      and edit, all from one model, the same bytes every time, with no
      secret in them. Recorded webhooks are drawn too; `hermetic docs
      --uml` and the HTML report use it; the app has it as **API
      diagrams**. See [docs/uml.md](docs/uml.md).

## Next

- [ ] Signed Windows builds: free signing for open source projects from
      SignPath Foundation, being applied for
      ([Code signing policy](docs/code-signing-policy.md))
- [ ] gRPC conversations: a method that streams both ways, where each
      message is sent after the last answer (today all the messages are
      sent, then the answers read); Bruno's gRPC scripts; client
      certificates; writing a gRPC request's method and messages in the
      app (they are edited in the file)

## IDE plugins

The same collections, run by the same Rust engine (the `hermetic` binary as
a language-server-style backend), inside the IDE, looking native there:

- [ ] **VS Code**: a tree view of collections, the request editor as a
      webview, results in the Test Explorer, `.bru` and `.http` editing with
      Send links (like Thunder Client and REST Client)
- [ ] **IntelliJ platform** (IntelliJ IDEA, PyCharm, WebStorm, Rider, …): a
      tool window, run configurations, gutter Send icons
- [ ] **Eclipse**: views and launch configurations

## Later

- [ ] **Self-hosted webhook relay** (instead of smee.io or a third-party
      tunnel): runs on your own Pi, reached through Tailscale Funnel or
      Cloudflare Tunnel, and forwards webhooks from outside services to a
      developer's machine. Needs hosting, abuse and security design.
- [ ] **Monitors without a SaaS**: scheduled runs on your own machine or Pi,
      with notifications
- [ ] **Load runs**: thousands of requests a second from the Rust engine for a
      quick load check
- [ ] Shared toolkit (UI, storage, sync) taken from Hermetic, then the first
      productivity app (Typst/IronCalc-based), a suite, and messaging

## Where Hermetic goes further than Bruno

Bruno's beliefs, which Hermetic shares: collections are code, local-first,
no accounts, an open and diffable format, access control is whatever the git
repo already has, and a focused tool rather than an "API platform".

Beyond Bruno: one Rust engine and a small static binary (no Node or
Electron, runs on a Pi); webhooks as part of the test, with signatures,
recording and replay; truly hermetic offline runs; API docs generated from
traffic; git built in; HTML reports; IDE plugins on the same engine; and no
telemetry at all.

## Licensing the Bruno port

Bruno is MIT-licensed; Hermetic is under the GNU GPL, version 3 or later
(Apache-2.0 up to version 1.0.0). MIT allows its code to be used in a
project under another licence, so ported code becomes part of Hermetic
and is distributed under Hermetic's licence, on one condition: Bruno's
copyright and MIT notice travel with it. So:

- each ported file says where it came from: "Portions ported from Bruno,
  Copyright (c) 2022 Anoop M D, Anusree P S and Contributors, MIT
  License";
- `THIRD_PARTY.md` lists what was ported from where and holds Bruno's full
  MIT licence text, and it ships with every release.

The same applies to any other permissively licensed code Hermetic builds on.
