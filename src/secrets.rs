//! Keeping secrets out of git.
//!
//! A collection is committed, so a password or token written into it is
//! in the repository for good. Three things help:
//!
//! - a `.env` file next to the collection (git-ignored) gives
//!   `{{process.env.NAME}}` values, in every format: [`env_vars`];
//! - [`unignored_env`] finds a `.env` that git would commit;
//! - [`scan`] finds values that look like secrets in a file's text, and
//!   [`added`] those a change would add, so the app can ask before saving.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::Result;
use regex::Regex;

use crate::vars::Vars;

/// The `.env` file for what's in `dir`: there, or in a folder above, up
/// to the top of the git repository.
pub fn nearest_env(dir: &Path) -> Option<PathBuf> {
    let start = dir.canonicalize().ok()?;
    for folder in start.ancestors() {
        let path = folder.join(".env");
        if path.is_file() {
            return Some(path);
        }
        if folder.join(".git").exists() {
            break;
        }
    }
    None
}

/// The nearest `.env` file's values, as `process.env.NAME` variables.
pub fn env_vars(dir: &Path) -> Result<Vars> {
    match nearest_env(dir) {
        Some(path) => crate::bruno::dot_env(&path),
        None => Ok(Vars::new()),
    }
}

/// The `.env` file for `dir`, if git doesn't ignore it: its secrets would
/// be committed. None if there's no `.env`, no repository, or no `git`.
pub fn unignored_env(dir: &Path) -> Option<PathBuf> {
    let env = nearest_env(dir)?;
    let root = env.ancestors().find(|a| a.join(".git").exists())?;
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["check-ignore", "-q", "--"])
        .arg(&env)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .ok()?;
    // 0: ignored. 1: not ignored (or already committed). Else: an error.
    (status.code() == Some(1)).then_some(env)
}

/// True if git would commit the file at `path`: it's in a repository and
/// not ignored. (Without `git` to ask, a file in a repository counts.)
pub fn committed(path: &Path) -> bool {
    let dir = path.parent().unwrap_or(Path::new("."));
    let Some(dir) = dir.canonicalize().ok() else {
        return false;
    };
    let Some(root) = dir.ancestors().find(|a| a.join(".git").exists()) else {
        return false;
    };
    let ignored = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["check-ignore", "-q", "--"])
        .arg(dir.join(path.file_name().unwrap_or_default()))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.code() == Some(0));
    !ignored
}

/// Something in a file that looks like a secret.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Finding {
    /// The line it's on, from 1.
    pub line: usize,
    /// What it is: a field's name (`password`) or a kind of key ("a
    /// GitHub token").
    pub what: String,
    /// The value, to tell findings apart: never shown.
    #[serde(skip)]
    value: String,
}

/// Keys and tokens with a shape of their own.
static SHAPES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (r"\bgh[pousr]_[A-Za-z0-9]{30,}", "a GitHub token"),
        (r"\bgithub_pat_[A-Za-z0-9_]{30,}", "a GitHub token"),
        (r"\b[sr]k_live_[A-Za-z0-9]{16,}", "a Stripe live key"),
        (r"\bwhsec_[A-Za-z0-9]{16,}", "a Stripe webhook secret"),
        (r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b", "an AWS access key"),
        (r"\bxox[abprs]-[A-Za-z0-9-]{10,}", "a Slack token"),
        (r"\bsk-[A-Za-z0-9_-]{24,}", "an API key"),
        (r"-----BEGIN [A-Z ]*PRIVATE KEY-----", "a private key"),
        (
            r"\beyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}",
            "a signed token (JWT)",
        ),
    ]
    .into_iter()
    .map(|(pattern, what)| (Regex::new(pattern).expect("a valid pattern"), what))
    .collect()
});

/// `name: value`, `name = "value"`, `"name": "value"`, `NAME=value`,
/// `@name = value` and `- name: value`.
static FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*(?:-\s+)?@?["']?([A-Za-z0-9_.\-]+)["']?\s*[:=]\s*(.+?)\s*,?\s*$"#)
        .expect("a valid pattern")
});

/// Names whose value is a secret.
const SECRET_NAMES: &[&str] = &[
    "password",
    "passwd",
    "secret",
    "token",
    "apikey",
    "api_key",
    "api-key",
    "authorization",
    "credential",
    "privatekey",
    "private_key",
    "bearer",
];

/// Ends of names that say where or how a secret goes, not the secret.
const NOT_SECRET_ENDS: &[&str] = &[
    "url",
    "uri",
    "placement",
    "prefix",
    "type",
    "name",
    "header",
    "endpoint",
    "path",
    "file",
    "config",
    "enabled",
];

fn secret_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    SECRET_NAMES.iter().any(|w| name.contains(w))
        && !NOT_SECRET_ENDS.iter().any(|e| name.ends_with(e))
        && !name.contains("tokeniz")
}

/// The secret in a field's value, if it's written out: not a
/// `{{variable}}`, not empty, not a word like `true` or `inherit`.
fn written_out(value: &str) -> Option<&str> {
    let value = value.trim();
    let value = ['"', '\'']
        .iter()
        .find_map(|q| value.strip_prefix(*q).and_then(|v| v.strip_suffix(*q)))
        .unwrap_or(value);
    // `Bearer abc`: the part after the scheme.
    let value = match value.split_once(' ') {
        Some((scheme, rest))
            if ["bearer", "basic", "token", "digest"]
                .contains(&scheme.to_ascii_lowercase().as_str()) =>
        {
            rest.trim()
        }
        _ => value,
    };
    let variable = value.contains("{{")
        || value.contains("<<")
        || value.contains("${")
        || value.starts_with(['$', '<', '{', '[']);
    // A package's version: `"jsonwebtoken": "^9.0.2"`.
    let version = value
        .trim_start_matches(['^', '~', 'v', '=', '>', '<'])
        .split('.')
        .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()));
    // Code, not a value: `token = res.body.token;`.
    let code = value.ends_with(';')
        || value.contains('(')
        || value.contains("res.")
        || value.contains(' ');
    (value.len() >= 6 && !variable && !code && !version).then_some(value)
}

/// On a line, says its value is known and fine to commit (a test value).
pub const ALLOW: &str = "hermetic:allow-secret";

/// Values in `text` that look like secrets written out, except on lines
/// marked with [`ALLOW`].
pub fn scan(text: &str) -> Vec<Finding> {
    let mut found: Vec<Finding> = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.contains(ALLOW) {
            continue;
        }
        let mut add = |what: &str, value: &str| {
            if !found.iter().any(|f| f.line == i + 1 && f.value == value) {
                found.push(Finding {
                    line: i + 1,
                    what: what.to_string(),
                    value: value.to_string(),
                });
            }
        };
        for (shape, what) in SHAPES.iter() {
            if let Some(m) = shape.find(line) {
                add(what, m.as_str());
            }
        }
        if let Some(c) = FIELD.captures(line)
            && secret_name(&c[1])
            && let Some(value) = written_out(&c[2])
            // A shape already said what it is.
            && !SHAPES.iter().any(|(shape, _)| shape.is_match(value))
        {
            add(&c[1], value);
        }
    }
    found
}

/// The secret-looking values `new` has that `old` didn't: what saving
/// would add.
pub fn added(old: &str, new: &str) -> Vec<Finding> {
    let before: HashSet<String> = scan(old).into_iter().map(|f| f.value).collect();
    scan(new)
        .into_iter()
        .filter(|f| !before.contains(&f.value))
        .collect()
}

/// The files of a collection: requests, tests, settings, recordings.
const SCANNED: &[&str] = &["bru", "toml", "yml", "yaml", "http", "rest", "json"];

/// Scans a file, or every collection file in a folder (not `.env` files,
/// hidden folders, `node_modules` or `target`). Gives each finding with
/// its file, in order.
pub fn scan_tree(path: &Path) -> Vec<(PathBuf, Finding)> {
    let mut out = Vec::new();
    let mut todo = vec![path.to_path_buf()];
    while let Some(next) = todo.pop() {
        if next.is_dir() {
            let mut entries: Vec<PathBuf> = std::fs::read_dir(&next)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    !name.starts_with('.') && name != "node_modules" && name != "target"
                })
                .collect();
            // Popped from the end: sorted backwards reads in order.
            entries.sort();
            entries.reverse();
            todo.extend(entries);
            continue;
        }
        let known = next
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| SCANNED.contains(&e));
        let small = next.metadata().is_ok_and(|m| m.len() < 4 * 1024 * 1024);
        let name = next.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let packages =
            name == "package.json" || name.ends_with("-lock.json") || name.ends_with(".lock");
        if !known || !small || packages || holds_secrets(&next) {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(&next) {
            out.extend(scan(&text).into_iter().map(|f| (next.clone(), f)));
        }
    }
    out
}

/// True for files that are meant to hold secrets: `.env` and its kin.
pub fn holds_secrets(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with(".env") || n.ends_with(".private.env.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whats(text: &str) -> Vec<String> {
        scan(text).into_iter().map(|f| f.what).collect()
    }

    #[test]
    fn finds_secrets_written_out() {
        // .bru, TOML, YAML, JSON and .http ways of writing a field.
        assert_eq!(
            whats("auth:basic {\n  username: ada\n  password: hunter22\n}"),
            ["password"]
        );
        assert_eq!(whats("[auth]\nbearer = \"abc123def456\""), ["bearer"]);
        assert_eq!(whats("  clientSecret: s3cr3t-value"), ["clientSecret"]);
        assert_eq!(whats(r#"  "api_key": "0123456789abcdef","#), ["api_key"]);
        assert_eq!(
            whats("Authorization: Bearer abc123def456"),
            ["Authorization"]
        );
        assert_eq!(whats("@token = abc123def456"), ["token"]);
        // Keys with a shape, wherever they are.
        assert_eq!(
            whats("url: https://x.test/?k=ghp_0123456789abcdefghijklmnopqrstuvwxyz"),
            ["a GitHub token"]
        );
        assert_eq!(whats("x-key: AKIAIOSFODNN7EXAMPLE"), ["an AWS access key"]);
        assert_eq!(
            whats("token: eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abcdefghijk"),
            ["a signed token (JWT)"]
        );
    }

    #[test]
    fn leaves_variables_and_settings_alone() {
        for line in [
            "  password: {{password}}",
            "  token: {{process.env.TOKEN}}",
            "Authorization: Bearer {{token}}",
            "  token_placement: header",
            "  token_header_prefix: Bearer",
            "  access_token_url: https://auth.example.com/oauth/token",
            "  password:",
            "  auth: bearer",
            "token = res.body.token;",
            "  bru.setVar(\"token\", res.body.access_token);",
            "secret = \"<<secret>>\"",
            "  \"jsonwebtoken\": \"^9.0.2\",",
            "  tokenizer: whitespace-split",
            "stripe_secret = \"whsec_0123456789abcdefgh\" # hermetic:allow-secret",
            "  client_secret: $CLIENT_SECRET",
            "  pw: abc",
        ] {
            assert!(scan(line).is_empty(), "{line}: {:?}", scan(line));
        }
    }

    #[test]
    fn only_what_a_change_adds() {
        let old = "password: hunter22\n";
        assert!(added(old, "# note\npassword: hunter22\n").is_empty());
        let new = added(old, "password: hunter22\ntoken: abc123def456\n");
        assert_eq!(new.len(), 1);
        assert_eq!((new[0].line, new[0].what.as_str()), (2, "token"));
        // The value never leaves: it isn't serialized.
        assert_eq!(
            serde_json::to_string(&new[0]).unwrap(),
            r#"{"line":2,"what":"token"}"#
        );
    }

    #[test]
    fn env_files() {
        let dir = std::env::temp_dir().join(format!("hermetic-secrets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("api/users")).unwrap();
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(dir.join("api/.env"), "TOKEN=abc\n").unwrap();
        let vars = env_vars(&dir.join("api/users")).unwrap();
        assert_eq!(vars["process.env.TOKEN"], "abc");
        // Not above the repository.
        assert!(nearest_env(&dir).is_none());
        assert!(holds_secrets(&dir.join("api/.env")));
        assert!(holds_secrets(Path::new(".env.local")));
        assert!(!holds_secrets(Path::new("users.bru")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
