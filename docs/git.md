# Git in the app

A collection is files in a git repository, so the app shows what git
knows about them. In **Collections** and **Tests**, the chip with the
branch name opens the Git panel:

- **Changed files**, each marked new (A), modified (M), deleted (D),
  renamed (R) or in conflict (!), with the file's **diff** beside the
  list.
- **Commit**: tick the files to include, write what changed, and commit
  (Ctrl+Enter). Only the ticked files go in; the rest wait.
- **Pull** brings in the remote's commits when that needs no merge
  (`git pull --ff-only`). If your branch and the remote have both moved
  on, it says so and changes nothing: merge or rebase with git.
- **Push** sends your commits. A branch that has never been pushed goes
  to `origin` under its own name and is linked to it.

The header shows the branch, the remote branch it follows, and how many
commits there are to push (↑) and to pull (↓).

## Secrets

Before a commit, the ticked files are scanned the way
[`hermetic secrets`](secrets.md) scans them. If one has a password, token
or key written out, or is a `.env` file, the commit stops and shows what
it found. Move the value to `.env` (and write `{{process.env.NAME}}`),
untick the file, or choose **Commit anyway** for a value that is fine to
share.

## It uses your git

The panel runs the `git` program installed on your machine; it is not a
second git implementation. So:

- commits have your name and email, are signed if you sign commits, and
  run your hooks;
- pull and push use the credentials git already has (a credential
  helper, an SSH agent, the GitHub CLI). Hermetic never asks for, sees or
  stores a password. If git would need to ask for one, the pull or push
  fails with git's message: sign in once from a terminal, then try again;
- without git installed, the panel says so, and the rest of the app works
  as before.

Branches, merges, rebases and history stay with git itself or your
editor: the panel covers the everyday loop of a collection (see what
changed, commit it, share it).
