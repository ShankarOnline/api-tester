# Security

## Reporting a vulnerability

Please report security problems **privately**, not in a public issue:
use GitHub's **"Report a vulnerability"** button on the repository's
Security tab (private vulnerability reporting).

Say what you found, how to reproduce it, and what an attacker could do
with it. You'll get an answer within a week. Once a fix is released, the
advisory is published and you're credited, unless you'd rather not be.

## Checking a download

Each release (from 0.9) has, beside its downloads:

- **`SHA256SUMS`**: a checksum for every file. In the folder you
  downloaded to:

  ```sh
  sha256sum --check --ignore-missing SHA256SUMS          # Linux
  shasum -a 256 --check --ignore-missing SHA256SUMS      # macOS
  ```

  On Windows, `Get-FileHash Hermetic_1.0.0_x64-setup.exe` prints the
  checksum to compare with the file's line in `SHA256SUMS`.

- **An attestation for each file**, signed by GitHub: it says that a
  workflow run in this repository published a file with that checksum.
  A checksum file only helps if it is itself the real one; this check
  doesn't depend on it. With the [GitHub CLI](https://cli.github.com):

  ```sh
  gh attestation verify Hermetic_1.0.0_amd64.AppImage --repo ShankarOnline/hermetic
  ```

- **Bills of materials** (CycloneDX SBOMs, `*.cdx.json`): every Rust
  crate in the CLI and in the app, and every JavaScript package bundled
  into the app, with versions and checksums, for your own scanners.

The macOS builds are also signed and notarised by Apple. The Windows
installers are not signed yet, so SmartScreen warns about them: check
the checksum or the attestation instead.

Who may sign a release, and what is signed, is in the
[Code signing policy](docs/code-signing-policy.md).

## What the project checks

On every change, CI refuses a dependency that has a known vulnerability
(the RustSec advisory database, and `bun audit` for the JavaScript
packages), that is under a licence we can't ship, or that comes from
anywhere but crates.io ([`deny.toml`](deny.toml)). The vulnerability
check also runs every week, so a new advisory is seen when nothing
changed here.

## Supported versions

Fixes go into the latest release. Updating within 1.x is safe: your files
and commands keep working ([What stays the same](docs/stability.md)).

## Scope

Anything in this repository: the `hermetic` CLI, the desktop app, the
release workflows and the published downloads. Our security design is in
[`PRINCIPLES.md`](PRINCIPLES.md#3-secure-by-design-owasp).
