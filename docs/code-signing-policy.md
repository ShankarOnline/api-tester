# Code signing policy

This page says who may put a signature on a Hermetic release, what gets
signed, and what the signed programs do with your data.

## Where signing stands

| System | Signed? | By |
| --- | --- | --- |
| macOS app and CLI | Yes, and notarized by Apple | The maintainer's Apple Developer ID |
| Windows app and installers | **Not yet** | Being applied for: see below |
| Linux packages | No | Check them with `SHA256SUMS` and the attestation |

For Windows, Hermetic is applying for free code signing for open source
projects. Once the project is accepted, the Windows installers and
programs will be signed, and this will read:

> Free code signing provided by [SignPath.io](https://about.signpath.io),
> certificate by [SignPath Foundation](https://signpath.org).

Until then the Windows downloads are unsigned, and Windows says so when
you run them. Every download, signed or not, can be checked against the
build that made it: see
[Checking a download](../SECURITY.md#checking-a-download).

## What is signed, and how

- Only files **built from this repository** by its release workflow
  (`.github/workflows/release.yml`) on GitHub's own build machines, from
  a version tag. Nothing built on a personal computer is signed, and no
  program from anyone else is signed (other projects' code is compiled
  in from source, at the versions pinned in the lock files).
- The build scripts are part of the source: what a release is made from,
  and how, can be read in the repository at its tag.
- **Every release is approved by a person** before it is signed and
  published. The workflow makes a draft; an approver checks it and
  publishes it.
- Signed Windows programs carry the product name **Hermetic** and the
  release's version number.

## Who does what

Hermetic has one maintainer today. Everyone with a role signs in to
GitHub (and to SignPath) with two-step sign-in.

| Role | What it means | Who |
| --- | --- | --- |
| Author | May commit to the repository | [ShankarOnline](https://github.com/ShankarOnline) |
| Reviewer | Reads every change from someone else (a pull request) before it is merged | [ShankarOnline](https://github.com/ShankarOnline) |
| Approver | Approves each release for signing | [ShankarOnline](https://github.com/ShankarOnline) |

Changes from other people come in as pull requests and are merged only
after a reviewer has read them. Much of Hermetic's code is written with
an AI assistant, under the maintainer's direction: those commits say so
(`Co-Authored-By`), and they go through the same tests and checks as any
other change before a release.

## Privacy

This program will not transfer any information to other networked
systems unless specifically requested by the user or the person
installing or operating it.

Concretely, Hermetic has no account, no telemetry and no update check.
It connects only:

- to the addresses in the requests and tests **you** run, and to the
  sign-in and token addresses you configure for them (OAuth 2);
- to your git remote, through your own `git`, when you press Pull or
  Push;
- nowhere else. A link you click in Help or About opens in your
  browser.

The libraries compiled into Hermetic are listed in each release's bills
of materials (`*.cdx.json`); none of them sends data anywhere by itself.

## Installing and removing

Installing changes nothing outside Hermetic's own folder and the usual
Start menu or applications entry.

To remove it:

- **Windows:** *Settings → Apps → Installed apps → Hermetic → Uninstall*.
- **macOS:** drag *Hermetic* from Applications to the Bin.
- **Linux:** `sudo apt remove hermetic` (`.deb`), `sudo dnf remove
  hermetic` (`.rpm`), or delete the AppImage file.
- **The CLI:** delete the `hermetic` program you unpacked.

That leaves two things, which are yours to keep or delete: the app's
settings (which folders were open, in the folder
`com.toggleminds.hermetic` of your system's application data), and any
secrets you stored with `hermetic keychain`, which stay in your system's
keychain until you remove them there or with `hermetic keychain rm NAME`.

## Reporting a problem

If a signed Hermetic file does something this page says it won't, report
it as [SECURITY.md](../SECURITY.md) describes.
