# Hermetic's principles

Hermetic is built on four foundations: the **Open Source Definition**
(opensource.org), the **four freedoms** of free software (fsf.org),
**OWASP**'s secure-by-design practice (owasp.org), and the "collections are
code" thinking Hermetic shares with **Bruno**. This page says what each one
means here, concretely, so every change can be checked against it. Points
marked **(planned)** are commitments not yet built; everything else is
true of the code today.

## 1. Free and open source, for real

- **Licence: GNU GPL, version 3 or later** (Apache-2.0 up to version
  1.0.0). It meets all ten criteria of the Open Source Definition (free
  redistribution, source included, derived works allowed, no
  discrimination against people, groups or fields of use, and so on), and
  it is the FSF's own free software licence. It is a copyleft licence:
  whoever shares a changed Hermetic shares its source under the same
  terms, so nobody can turn it into a closed product. Code ported from
  Bruno (MIT) is part of Hermetic under the GPL, and keeps Bruno's
  copyright and MIT notice in each ported file and in `THIRD_PARTY.md`; see
  [Licensing the Bruno port](ROADMAP.md#licensing-the-bruno-port).
- **The four freedoms**, for every user: to **run** Hermetic for any
  purpose, to **study** how it works (all source, in the form we edit it),
  to **share** copies, and to **change** it and share the changes.
- **No open core.** Every feature is in the open-source code. There is no
  closed "pro" edition, no feature held back behind an account, no limit on
  runs or collection size.
- **Open formats and standards**: TOML today; `.bru`, OpenCollection YAML
  and `.http` files, OpenAPI for docs, CycloneDX for the bill of materials
  **(planned)**. Your collections are plain text you can read, diff and take elsewhere.
- **Built in the open**: issues, plans (`ROADMAP.md`) and decisions are
  public; anyone can propose changes.

## 2. Local-first, and you own your data

- No account, no login, no cloud copy. Requests go straight from your
  machine to your API, with no vendor proxy in between.
- **No telemetry.** Hermetic sends nothing about you or your use anywhere.
  Update checks, if ever added, are off until you turn them on.
- Collections live in your repository; access control is whatever your git
  host already has.
- **The documentation is inside the program.** The whole handbook comes
  with the app (its Help screen) and the CLI (`hermetic manual`), for the
  version you have. Reading it needs no internet and no data allowance:
  nobody should need a connection they don't have, or can't afford, to
  learn the tool they already installed.

## 3. Secure by design (OWASP)

Hermetic handles credentials, webhook secrets and traffic to private APIs,
so security is part of the design, not an afterthought. We follow OWASP's
proactive controls and check our own risks against the OWASP Top 10:

- **Secrets never land in git.** Signing secrets come from environment
  variables (`secret_env`), never from the test file or the command line,
  and the app keeps them only in memory. The OS keychain, a git-ignored
  local secrets file, and a warning before a secret-looking value is saved
  into a collection are **(planned)**. Secrets are never put in reports or
  exports.
- **Least privilege.** The desktop app's window may only do what its
  Tauri capabilities allow (today: its own commands, and open and save
  dialogs). Scripts **(planned)** will run in **Safe Mode** by default: a
  sandbox with no file, network or process access; **Developer Mode** an
  explicit, per-folder choice.
- **Safe defaults for listeners.** The webhook catcher (and mock servers,
  **(planned)**) listen on `127.0.0.1` unless you choose otherwise (a clear notice when
  they are reachable from other machines is **(planned)**).
- **Validate input at the edge.** Test files are checked when loaded
  (methods, header names, JSON Pointers, status codes) before any request
  is sent; the editor refuses to save a file that would not load.
- **Injection and SSRF awareness.** Values are filled into URLs and
  headers as data, never run as code; query values are encoded. Hermetic
  sends requests only where your collection says.
- **Supply chain.** Few, well-known dependencies; lockfiles committed
  (`Cargo.lock`, `bun.lock`); Nix builds. A CycloneDX SBOM with each
  release and dependency audits in CI (`cargo audit` / `cargo deny`, usable
  with OWASP Dependency-Track) are **(planned)**.
- **Signed releases.** macOS builds are signed and notarized; Windows
  signing and checksums for every download are **(planned)**.
- **Disclosure.** Security problems are reported privately (see
  `SECURITY.md`), fixed, and credited.
- **Memory safety.** The engine, CLI and app backend are written in Rust.

## 4. Collections are code

- A collection is a folder of plain-text files in your repository,
  reviewed in pull requests like any other code.
- Saving changes only what you changed, keeping your comments and layout,
  so diffs stay small.
- The same files run unchanged in the app, the CLI and CI (and IDE
  plugins, **(planned)**).

## 5. Hermetic: the same result every time

- Webhook tests run offline against recorded fixtures today, so CI does
  not depend on third-party sandboxes; recording API responses the same
  way is **(planned)**.
- Nothing in a run depends on hidden state: variables come from the file,
  the chosen environment, `--var`, then values saved from earlier
  responses in the same run, in that order.

## 6. Small, fast and for everyone

- A single native binary for the CLI; desktop installers of a few MB; runs
  on a Raspberry Pi.
- Accessible by design: keyboard use throughout, labelled controls, enough
  contrast in light and dark themes.
- Plain language in the interface, errors that say what to do next.

## Choosing languages

Hermetic is **Rust** for everything that runs requests, reads files or
handles secrets (memory-safe, fast, one binary), with **HTML, CSS and
TypeScript** (Svelte) for the interface, drawn by the system's own web view
through Tauri. Scripts users write will run in embedded JavaScript
(QuickJS) or Rhai **(planned)**. A new language joins only when it is
stable, open source, has a maintained compiler and can be built
reproducibly.

**Blood** (blood-lang.org) was considered on 2026-12-31 and is not used
yet: it is pre-alpha (v0.0.x, no backward compatibility before 1.0), its
crypto and TLS are unaudited, Windows support is experimental, it has no
documented way to call Rust, and its project does not take outside pull
requests. Its ideas (effects that let tests swap the clock or file system,
refinement types, property testing) are worth borrowing in Rust now; we
will look again when it reaches 1.0.
