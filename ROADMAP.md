# Roadmap

Pace: 1 hour a day, 2027–2030. The goal is a lightweight, user-friendly suite of
tools that run on Nix and Raspberry-Pi-class machines.

Unique angle: **an API tester where webhooks are part of the test, recorded and
replayable offline.**

## Year 1 (2027): Rust + the API tester CLI

- [x] Hermetic Nix build (crane): `nix build`, `nix flake check`
- [x] Send a request: `clap` for arguments + `reqwest`; print status, headers, body
- [x] Test files: requests + assertions (status, headers, JSON body)
- [x] Variables and chaining (use a value from one response in the next request)
- [x] **Local webhook catcher**: a small `axum` server that receives webhooks
      your app *sends*, with no public URL needed
- [x] **Wait for a webhook in a test**: e.g. `POST /payments`, then expect
      `payment.succeeded` within 10 s and assert on its body
- [x] **Record and replay webhooks**: save captured webhooks as fixtures in the
      repo and replay them in tests offline (hermetic)
- [x] **Signature checks**: verify and re-sign HMAC signatures (Stripe, GitHub,
      Shopify, …)

## Year 2 (2028): GUI, packaging, public release

- [ ] Tauri v2 desktop UI (frontend built with Bun): started with the webhook
      inspector (catch, live list, headers and body, save as fixture, replay
      with re-signing, open a folder of fixtures) and a Tests screen that runs
      test files with live per-test results
- [ ] **Request editor + environments** (in progress), laid out like Bruno:
      requests in a sidebar, method + URL (variables highlighted) + Send,
      request tabs on the left and the response (line numbers, status, time,
      size) on the right, environment and git branch at the top.
      `[env.NAME]` tables with their own `base_url` (`--env` on the CLI),
      paste a curl command or copy one out
- [ ] **Collections as folders**: a folder of test files (with subfolders) is
      a collection, shown as a tree; run a folder, a file or one request
- [ ] **Suites**: ordered runs of several files in one environment (stop on
      failure, repeat), from the app and the CLI
- [ ] **Pre- and post-request scripts**, like Bruno: JavaScript (with
      Postman/Bruno-style `req`/`res`/`bru` objects) and Rhai built in, external
      commands (Node, Python, Kotlin, Gradle, …) fed JSON, and no-code steps.
      Two modes, as in Bruno: **Safe Mode** (default; sandboxed, no files,
      network or processes) and **Developer Mode** (full access, needed for
      external commands), chosen per folder and remembered
- [ ] **Import** Postman and Bruno collections (and curl) into test files
- [ ] Parameter on/off switches and descriptions; Auth tab (Bearer, Basic,
      API key, OAuth 2)

### Bruno as the foundation, in Rust (decided 2026-12-31)

Bruno (github.com/usebruno/bruno) is MIT-licensed: its code is ported to
Rust package by package, keeping its copyright notice (Anoop M D, Anusree
P S and contributors) in `THIRD_PARTY.md` and the ported files.

- **Formats, all native and equal**: Bruno `.bru` files, OpenCollection
  YAML, Hermetic `.toml`, and REST Client `.http` files: each read and
  written, so a Bruno (or REST Client) repo opens in Hermetic as it is.
  Hermetic's extras (webhooks, fixtures, signatures) as extra blocks.
- **Order**: 1) collection formats and folders (bruno-lang, bruno-schema,
  bruno-filestore → Rust; sidebar tree); 2) scripts: bruno-js → QuickJS
  via rquickjs with the same `bru`/`req`/`res` API, Safe Mode and
  Developer Mode; alongside, OpenAPI docs generation (below). Then auth
  (bruno-requests), importers (bruno-converters), mock server
  (bruno-mock-server), response queries (bruno-query).
- **IDE plugins** that look native in each IDE, sharing the Rust engine
  (the `hermetic` binary as a language-server-style backend):
  - VS Code: an extension with a tree view, webview panels and Test
    Explorer integration (like Thunder Client and REST Client);
  - IntelliJ platform: a plugin with a tool window, run configurations
    and HTTP-file support;
  - Eclipse: a plugin with views and launch configurations.

### Bruno's DNA, and further (decided 2026-12-31)

Bruno's beliefs, which Hermetic shares: collections are code (plain files in
the repo, reviewed like code); local-first (requests go straight from your
machine, no vendor proxy, no cloud copy); no accounts; an open, diffable
format; access control is whatever the git repo already has; a focused tool,
not an "API platform".

Where Hermetic goes further than Bruno:

- **Rust-native end to end**: one small static binary for CI (and the Pi),
  the same engine in the app; no Node or Electron. Installers of a few MB.
- **Webhooks are part of the test**: catch, wait for, check signatures,
  record and replay (Bruno has none of this).
- **Truly hermetic runs**: record real API responses as fixtures (like VCR
  cassettes) and replay them, so tests run offline and the same every time
  in CI. Turn a recording into a **local mock server** for the frontend team.
- **Self-hosted relay** for webhooks from the internet (on your own Pi), so
  no third-party tunnel sees your traffic.
- **Git built in, in Rust** (gitoxide): see changed files, diff before
  saving, commit and pull from the app, for people who don't use git
  every day (a gap in Bruno's approach).
- **Secrets never land in git**: `secret_env`, the OS keychain, and a
  git-ignored local secrets file, with a warning before a secret-looking
  value is saved into a test file.
- **HTML out**: run reports and API docs as one self-contained HTML page,
  from the app or `hermetic test --report report.html`, to attach to a CI run
  or a pull request.
- **API docs when the developer wrote none**: infer an OpenAPI 3.1 spec
      (Swagger / FastAPI style) from the requests Hermetic sends and the
      responses it sees: paths with parameters (`/users/{id}`), methods, query
      and headers, request and response JSON schemas merged across responses,
      examples, status codes, auth and webhooks. `hermetic docs` writes
      `openapi.yaml` into the repo (reviewed like code; hand edits kept on the
      next run) and publishes it as one HTML page with Redocly, or as a
      Docusaurus site (OpenAPI docs plugin).
- **Contracts**: import OpenAPI, check responses against the schema.
- **Monitors without a SaaS**: scheduled runs on your own machine or Pi,
  with notifications.
- **Load runs**: the Rust engine can send thousands of requests a second for
  a quick load check, without a separate tool.
- No telemetry, no AI training on your data, nothing leaves your machine
  unless you send it.

- [ ] Nix packaging for the GUI (crane + bun2nix)
- [ ] aarch64 cross-build for Raspberry Pi
- [ ] **Self-hosted webhook relay** (replaces smee.io): runs on your own Pi,
      reached through Tailscale Funnel or Cloudflare Tunnel, and forwards
      webhooks from outside services to a developer's machine. Needs hosting,
      abuse and security design.
- [ ] Webhook inspector in the GUI: live list, replay, edit and re-send
- [ ] Public release

## Year 3 (2029): Shared toolkit + first productivity app

- [ ] Extract a shared toolkit (UI, storage, sync) from the API tester
- [ ] First productivity app (Typst/IronCalc-based)

## Year 4 (2030): Suite + messaging

- [ ] Bring the apps together as a suite
- [ ] Messaging
