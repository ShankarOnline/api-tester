//! Git for a collection, for the app's Git panel: what changed, a file's
//! diff, commit, pull and push.
//!
//! This runs the `git` program the person has installed instead of a git
//! library, on purpose: their commits are then made the way they set git
//! up (name and email, signing, hooks), and pull and push use the
//! credentials git already has. Hermetic never asks for a password, and
//! git is told not to either (`GIT_TERMINAL_PROMPT=0`): a pull that needs
//! one fails with git's own message.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde::Serialize;

/// The most of a diff that's shown.
const MAX_DIFF: usize = 400 * 1024;

/// What `git status` says about a repository.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Status {
    /// The top folder of the repository.
    pub root: String,
    /// The branch, or None when no branch is checked out.
    pub branch: Option<String>,
    /// The branch it pulls from and pushes to, like "origin/main".
    pub upstream: Option<String>,
    /// The remote a first push goes to ("origin" if there is one), when
    /// the branch has no upstream yet.
    pub remote: Option<String>,
    /// Commits here that the upstream doesn't have, and the other way.
    pub ahead: u32,
    pub behind: u32,
    /// Files that differ from the last commit, by path.
    pub files: Vec<Change>,
}

/// One changed file.
#[derive(Debug, PartialEq, Serialize)]
pub struct Change {
    /// Its path from the top of the repository, with `/`.
    pub path: String,
    /// "new", "modified", "deleted", "renamed" or "conflict".
    pub state: &'static str,
}

/// A `git` command in `dir` that can't stop to ask for anything.
fn git(dir: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(dir)
        .args(["-c", "core.quotepath=false"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null());
    // On Windows, don't flash a console window from the app.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
}

/// Runs a git command: its output, or what it said went wrong.
fn run(command: &mut Command) -> Result<String> {
    let output = command.output().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            anyhow::anyhow!("git isn't installed (or isn't on the PATH): install it to use this")
        }
        _ => anyhow::anyhow!("could not run git: {e}"),
    })?;
    let out = String::from_utf8_lossy(&output.stdout).into_owned();
    if output.status.success() {
        return Ok(out);
    }
    let err = String::from_utf8_lossy(&output.stderr);
    let said = if err.trim().is_empty() {
        out.trim()
    } else {
        err.trim()
    };
    bail!("{said}")
}

/// The top folder of the repository `path` is in, or None if it's in none.
pub fn root(path: &Path) -> Option<PathBuf> {
    let dir = if path.is_dir() { path } else { path.parent()? };
    let out = run(git(dir).args(["rev-parse", "--show-toplevel"])).ok()?;
    let top = out.trim_end_matches(['\n', '\r']);
    (!top.is_empty()).then(|| PathBuf::from(top))
}

/// The branch and the changed files of the repository `path` is in.
pub fn status(path: &Path) -> Result<Status> {
    let root = root(path).context("this folder isn't in a git repository")?;
    let out = run(git(&root).args([
        "status",
        "--porcelain=v2",
        "--branch",
        "-z",
        "--untracked-files=all",
    ]))?;
    let mut status = parse_status(&out);
    status.root = root.to_string_lossy().into_owned();
    status.remote = remote(&root);
    Ok(status)
}

/// Reads `git status --porcelain=v2 --branch -z`: entries end with NUL,
/// and a rename is followed by one more entry, the old path.
fn parse_status(out: &str) -> Status {
    let mut status = Status::default();
    let mut entries = out.split('\0');
    while let Some(entry) = entries.next() {
        let (kind, rest) = entry.split_once(' ').unwrap_or((entry, ""));
        let change = |path: &str, state| Change {
            path: path.to_string(),
            state,
        };
        match kind {
            "#" => {
                let (key, value) = rest.split_once(' ').unwrap_or((rest, ""));
                match key {
                    "branch.head" if value != "(detached)" => status.branch = Some(value.into()),
                    "branch.upstream" => status.upstream = Some(value.into()),
                    "branch.ab" => {
                        for part in value.split(' ') {
                            if let Some(n) = part.strip_prefix('+') {
                                status.ahead = n.parse().unwrap_or(0);
                            } else if let Some(n) = part.strip_prefix('-') {
                                status.behind = n.parse().unwrap_or(0);
                            }
                        }
                    }
                    _ => {}
                }
            }
            // "1 XY sub mH mI mW hH hI path": X is what's staged, Y what
            // isn't yet; either says how the file changed.
            "1" | "2" => {
                let fields = if kind == "1" { 8 } else { 9 };
                let mut parts = rest.splitn(fields, ' ');
                let xy = parts.next().unwrap_or("..");
                let Some(path) = parts.last() else {
                    continue;
                };
                let state = if kind == "2" {
                    // The old path follows; it isn't a file of its own.
                    entries.next();
                    "renamed"
                } else if xy.contains('D') {
                    "deleted"
                } else if xy.starts_with('A') {
                    "new"
                } else {
                    "modified"
                };
                status.files.push(change(path, state));
            }
            "u" => {
                if let Some(path) = rest.splitn(10, ' ').last() {
                    status.files.push(change(path, "conflict"));
                }
            }
            "?" => status.files.push(change(rest, "new")),
            _ => {}
        }
    }
    status.files.sort_by(|a, b| a.path.cmp(&b.path));
    status
}

/// How a file differs from the last commit, as a unified diff. A file git
/// doesn't know yet is shown whole, as added lines.
pub fn diff(root: &Path, path: &str) -> Result<String> {
    check_path(path)?;
    let tracked = run(git(root).args(["ls-files", "--error-unmatch", "--", path])).is_ok();
    let text = if tracked {
        // Before the first commit there's no HEAD to compare with.
        run(git(root).args(["diff", "HEAD", "--", path]))
            .or_else(|_| run(git(root).args(["diff", "--cached", "--", path])))?
    } else {
        let bytes =
            std::fs::read(root.join(path)).with_context(|| format!("could not read {path}"))?;
        if bytes.contains(&0) {
            format!("New file: {path} (binary, {} bytes)\n", bytes.len())
        } else {
            let text = String::from_utf8_lossy(&bytes);
            let mut out = format!("New file: {path}\n");
            for line in text.lines() {
                out.push('+');
                out.push_str(line);
                out.push('\n');
            }
            out
        }
    };
    if text.len() > MAX_DIFF {
        let mut end = MAX_DIFF;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        return Ok(format!(
            "{}\n… the rest of this diff is not shown.\n",
            &text[..end]
        ));
    }
    Ok(text)
}

/// A path from the repository's top, not one that leaves it or an option.
fn check_path(path: &str) -> Result<()> {
    let p = Path::new(path);
    if path.is_empty()
        || path.starts_with('-')
        || p.is_absolute()
        || p.components().any(|c| c == std::path::Component::ParentDir)
    {
        bail!("{path:?} isn't a file in this repository");
    }
    Ok(())
}

/// Commits exactly the files named (added, changed or deleted), leaving
/// any other change for later. Returns git's summary of the commit.
pub fn commit(root: &Path, paths: &[String], message: &str) -> Result<String> {
    if message.trim().is_empty() {
        bail!("write a message that says what changed");
    }
    if paths.is_empty() {
        bail!("choose at least one file to commit");
    }
    for path in paths {
        check_path(path)?;
    }
    // Staging first lets new and deleted files be committed by path.
    run(git(root).args(["add", "-A", "--"]).args(paths))?;
    run(git(root)
        .args(["commit", "-m", message.trim(), "--"])
        .args(paths))
}

/// Brings in the upstream's commits, only if that needs no merge: local
/// work is never rewritten or merged behind the person's back.
pub fn pull(root: &Path) -> Result<String> {
    run(git(root).args(["pull", "--ff-only"])).map_err(|e| {
        let said = format!("{e:#}");
        if said.contains("Not possible to fast-forward") || said.contains("diverg") {
            anyhow::anyhow!(
                "your branch and the remote have both moved on: merge or rebase with git, then come back ({said})"
            )
        } else {
            e
        }
    })
}

/// The remote to push a new branch to: "origin", or else the first.
fn remote(root: &Path) -> Option<String> {
    let out = run(git(root).arg("remote")).ok()?;
    let mut names = out.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = names.next()?;
    Some(
        std::iter::once(first)
            .chain(names)
            .find(|n| *n == "origin")
            .unwrap_or(first)
            .to_string(),
    )
}

/// Sends this branch's commits to its upstream. A branch that has none
/// yet is pushed to the remote under its own name, and linked to it.
pub fn push(root: &Path) -> Result<String> {
    let mut command = git(root);
    command.arg("push");
    let linked = run(git(root).args(["rev-parse", "--abbrev-ref", "@{upstream}"])).is_ok();
    if !linked {
        let remote = remote(root).context(
            "this repository has no remote to push to: add one with `git remote add origin URL`",
        )?;
        command.args(["-u", &remote, "HEAD"]);
    }
    // git reports a push's progress on stderr even when it works.
    let output = command.output().context("could not run git")?;
    let said = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !output.status.success() {
        bail!("{said}");
    }
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repository in a temporary folder, with an identity of its own so
    /// the tests don't depend on (or sign with) the machine's git setup.
    fn repo(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hermetic-git-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.name", "Test"],
            &["config", "user.email", "test@example.invalid"],
            &["config", "commit.gpgsign", "false"],
            &["config", "core.autocrlf", "false"],
        ] {
            run(git(&dir).args(args)).unwrap();
        }
        dir
    }

    /// False where git isn't installed (a sandboxed build): the tests
    /// that need it then pass without running.
    fn have_git() -> bool {
        Command::new("git").arg("--version").output().is_ok()
    }

    fn paths(status: &Status) -> Vec<(&str, &str)> {
        status
            .files
            .iter()
            .map(|c| (c.path.as_str(), c.state))
            .collect()
    }

    #[test]
    fn status_diff_and_commit() {
        if !have_git() {
            return;
        }
        let dir = repo("commit");
        std::fs::write(dir.join("a.toml"), "one\n").unwrap();
        std::fs::create_dir_all(dir.join("sub dir")).unwrap();
        std::fs::write(dir.join("sub dir/b.toml"), "b\n").unwrap();

        let status = status(&dir.join("a.toml")).unwrap();
        assert_eq!(status.branch.as_deref(), Some("main"));
        assert_eq!(status.upstream, None);
        assert_eq!(
            paths(&status),
            [("a.toml", "new"), ("sub dir/b.toml", "new")]
        );
        assert_eq!(diff(&dir, "a.toml").unwrap(), "New file: a.toml\n+one\n");

        // Only the file named is committed.
        let said = commit(&dir, &["a.toml".into()], "Add a").unwrap();
        assert!(said.contains("Add a"), "{said}");
        assert_eq!(
            paths(&super::status(&dir).unwrap()),
            [("sub dir/b.toml", "new")]
        );

        // A change, a deletion and a rename.
        commit(&dir, &["sub dir/b.toml".into()], "Add b").unwrap();
        std::fs::write(dir.join("a.toml"), "one\ntwo\n").unwrap();
        std::fs::remove_file(dir.join("sub dir/b.toml")).unwrap();
        let status = super::status(&dir).unwrap();
        assert_eq!(
            paths(&status),
            [("a.toml", "modified"), ("sub dir/b.toml", "deleted")]
        );
        let text = diff(&dir, "a.toml").unwrap();
        assert!(text.contains("+two") && text.contains("@@"), "{text}");
        commit(&dir, &["sub dir/b.toml".into()], "Remove b").unwrap();
        assert_eq!(
            paths(&super::status(&dir).unwrap()),
            [("a.toml", "modified")]
        );

        // What can't be committed says why.
        assert!(commit(&dir, &["a.toml".into()], " ").is_err());
        assert!(commit(&dir, &[], "x").is_err());
        assert!(commit(&dir, &["../x".into()], "x").is_err());
        assert!(diff(&dir, "--output=x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pull_and_push_with_a_remote() {
        if !have_git() {
            return;
        }
        let origin = repo("origin");
        run(git(&origin).args(["config", "receive.denyCurrentBranch", "ignore"])).unwrap();
        std::fs::write(origin.join("a.toml"), "one\n").unwrap();
        commit(&origin, &["a.toml".into()], "First").unwrap();

        let clone = std::env::temp_dir().join(format!("hermetic-git-clone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&clone);
        run(Command::new("git")
            .args(["clone", "-q", "-c", "core.autocrlf=false"])
            .arg(&origin)
            .arg(&clone))
        .unwrap();
        for args in [
            &["config", "user.name", "Test"][..],
            &["config", "user.email", "test@example.invalid"],
            &["config", "commit.gpgsign", "false"],
        ] {
            run(git(&clone).args(args)).unwrap();
        }

        // A new branch has no upstream: the first push links it.
        run(git(&clone).args(["switch", "-q", "-c", "topic"])).unwrap();
        let topic = status(&clone).unwrap();
        assert_eq!(
            (topic.upstream, topic.remote.as_deref()),
            (None, Some("origin"))
        );
        push(&clone).unwrap();
        assert_eq!(
            status(&clone).unwrap().upstream.as_deref(),
            Some("origin/topic")
        );
        run(git(&clone).args(["switch", "-q", "main"])).unwrap();

        // The origin moves on: the clone is behind, then pulls.
        std::fs::write(origin.join("a.toml"), "one\ntwo\n").unwrap();
        commit(&origin, &["a.toml".into()], "Second").unwrap();
        run(git(&clone).arg("fetch")).unwrap();
        let before = status(&clone).unwrap();
        assert_eq!(before.upstream.as_deref(), Some("origin/main"));
        assert_eq!((before.ahead, before.behind), (0, 1));
        pull(&clone).unwrap();
        assert_eq!(
            std::fs::read_to_string(clone.join("a.toml")).unwrap(),
            "one\ntwo\n"
        );

        // The clone commits: it is ahead, then pushes.
        std::fs::write(clone.join("b.toml"), "b\n").unwrap();
        commit(&clone, &["b.toml".into()], "Third").unwrap();
        assert_eq!(status(&clone).unwrap().ahead, 1);
        push(&clone).unwrap();
        assert_eq!(status(&clone).unwrap().ahead, 0);

        // Both move on: pull refuses instead of merging.
        std::fs::write(origin.join("c.toml"), "c\n").unwrap();
        run(git(&origin).args(["reset", "-q", "--hard"])).unwrap();
        commit(&origin, &["c.toml".into()], "Fourth").unwrap();
        std::fs::write(clone.join("d.toml"), "d\n").unwrap();
        commit(&clone, &["d.toml".into()], "Fifth").unwrap();
        let err = format!("{:#}", pull(&clone).unwrap_err());
        assert!(err.contains("both moved on"), "{err}");

        assert_eq!(
            root(&std::env::temp_dir().join("hermetic-no-such-folder")),
            None
        );
        let _ = std::fs::remove_dir_all(&origin);
        let _ = std::fs::remove_dir_all(&clone);
    }

    #[test]
    fn reads_porcelain_v2() {
        let out = "# branch.oid abc\0# branch.head feature/x\0# branch.upstream origin/feature/x\0# branch.ab +2 -3\0\
                   1 .M N... 100644 100644 100644 aaa bbb with space.toml\0\
                   2 R. N... 100644 100644 100644 aaa bbb R100 new name.bru\0old name.bru\0\
                   u UU N... 100644 100644 100644 100644 a b c clash.yml\0\
                   ? notes.md\0";
        let status = parse_status(out);
        assert_eq!(status.branch.as_deref(), Some("feature/x"));
        assert_eq!(status.upstream.as_deref(), Some("origin/feature/x"));
        assert_eq!((status.ahead, status.behind), (2, 3));
        assert_eq!(
            paths(&status),
            [
                ("clash.yml", "conflict"),
                ("new name.bru", "renamed"),
                ("notes.md", "new"),
                ("with space.toml", "modified"),
            ]
        );
    }
}
