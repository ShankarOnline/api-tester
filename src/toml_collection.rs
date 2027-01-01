//! Hermetic's own collections: a folder of `.toml` test files, with a
//! `hermetic.toml` at the top and (optionally) a `folder.toml` in any folder
//! below. Both hold settings that every test file under them inherits:
//!
//! ```toml
//! name = "Shop API"            # hermetic.toml only: the collection's name
//!
//! [vars]
//! base_url = "http://localhost:3000"
//!
//! [env.staging]                # an environment every file below can use
//! base_url = "https://staging.example.com"
//!
//! [headers]                    # sent with every test below (a test's own wins)
//! Authorization = "Bearer {{token}}"
//! ```
//!
//! A test file's own `[vars]` and `[env.NAME]` win over its folder's, and a
//! folder's over the collection's.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::bruno::Node;
use crate::testfile::TestFile;
use crate::vars::Vars;

/// The file that makes a folder a Hermetic collection.
pub const MARKER: &str = "hermetic.toml";
/// A folder's settings inside a collection.
pub const FOLDER: &str = "folder.toml";

/// What a collection or folder passes down.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub name: Option<String>,
    #[serde(default)]
    pub vars: Vars,
    #[serde(default)]
    pub env: BTreeMap<String, Vars>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// `bearer = "..."` or `basic = { username, password }`: sent by every
    /// test below that doesn't send its own Authorization.
    pub auth: Option<Auth>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Auth {
    pub bearer: Option<String>,
    pub basic: Option<Basic>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Basic {
    pub username: String,
    #[serde(default)]
    pub password: String,
}

impl Settings {
    pub fn read(path: &Path) -> Result<Settings> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("could not read {}", path.display()))?;
        toml::from_str(&text).with_context(|| format!("invalid settings in {}", path.display()))
    }

    /// These settings with `inner`'s over them.
    fn with(mut self, inner: Settings) -> Settings {
        self.vars.extend(inner.vars);
        for (name, vars) in inner.env {
            self.env.entry(name).or_default().extend(vars);
        }
        for (k, v) in inner.headers {
            self.headers.retain(|old, _| !old.eq_ignore_ascii_case(&k));
            self.headers.insert(k, v);
        }
        if inner.name.is_some() {
            self.name = inner.name;
        }
        if inner.auth.is_some() {
            self.auth = inner.auth;
        }
        self
    }
}

/// The collection holding `path` (a file or folder): the nearest folder at
/// or above it with a `hermetic.toml`.
pub fn find_root(path: &Path) -> Option<PathBuf> {
    let path = path.canonicalize().ok()?;
    let start = if path.is_dir() {
        path.as_path()
    } else {
        path.parent()?
    };
    start
        .ancestors()
        .find(|dir| dir.join(MARKER).is_file())
        .map(Path::to_path_buf)
}

/// The settings that apply in `dir`: the collection's, then each folder's
/// down to `dir`. None outside a collection.
pub fn settings_for(dir: &Path) -> Result<Option<Settings>> {
    let Some(root) = find_root(dir) else {
        return Ok(None);
    };
    let dir = dir.canonicalize()?;
    let mut settings = Settings::read(&root.join(MARKER))?;
    let below: Vec<&Path> = dir.ancestors().take_while(|d| *d != root).collect();
    for folder in below.into_iter().rev() {
        let file = folder.join(FOLDER);
        if file.is_file() {
            settings = settings.with(Settings::read(&file)?);
        }
    }
    Ok(Some(settings))
}

/// Puts what the collection and folders above `path` set into a test file
/// loaded from it: their variables and environments under the file's own,
/// and their headers on every test that doesn't set the same one.
pub fn inherit(file: &mut TestFile, path: &Path) -> Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let Some(settings) = settings_for(dir)? else {
        return Ok(());
    };
    let mut vars = settings.vars;
    vars.extend(std::mem::take(&mut file.vars));
    file.vars = vars;
    let mut env = settings.env;
    for (name, vars) in std::mem::take(&mut file.env) {
        env.entry(name).or_default().extend(vars);
    }
    file.env = env;
    for test in &mut file.tests {
        let has_auth = test.basic_auth.is_some()
            || test
                .headers
                .keys()
                .any(|h| h.eq_ignore_ascii_case("authorization"));
        match &settings.auth {
            Some(Auth {
                bearer: Some(token),
                ..
            }) if !has_auth => {
                test.headers
                    .insert("Authorization".into(), format!("Bearer {token}"));
            }
            Some(Auth { basic: Some(b), .. }) if !has_auth => {
                test.basic_auth = Some((b.username.clone(), b.password.clone()));
            }
            _ => {}
        }
        for (k, v) in &settings.headers {
            if !test.headers.keys().any(|h| h.eq_ignore_ascii_case(k)) {
                test.headers.insert(k.clone(), v.clone());
            }
        }
    }
    Ok(())
}

/// A `.toml` file with `[[test]]` tables (not settings, not a fixture).
pub fn is_test_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if !name.ends_with(".toml") || name == MARKER || name == FOLDER {
        return false;
    }
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
        .is_some_and(|t| t.contains_key("test"))
}

fn skipped(dir: &Path) -> bool {
    let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    name.starts_with('.') || matches!(name, "node_modules" | "target" | "dist" | "build")
}

fn sorted_entries(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    paths.sort();
    paths
}

/// The test files in `dir` and the folders below it, in order: a folder's
/// own files first, then its folders.
pub fn files_in(dir: &Path) -> Vec<PathBuf> {
    let paths = sorted_entries(dir);
    let mut out: Vec<PathBuf> = paths
        .iter()
        .filter(|p| p.is_file() && is_test_file(p))
        .cloned()
        .collect();
    for sub in paths.iter().filter(|p| p.is_dir() && !skipped(p)) {
        out.extend(files_in(sub));
    }
    out
}

/// A file's path inside `dir`, for test names: with `/` on every system,
/// so names (and the reports they go in) are the same on Windows.
pub(crate) fn label(path: &Path, dir: &Path) -> String {
    path.strip_prefix(dir)
        .unwrap_or(path)
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Every test file in a collection folder, as one run: test names start
/// with the file's path.
pub fn load_dir(dir: &Path) -> Result<TestFile> {
    let files = files_in(dir);
    if files.is_empty() {
        bail!("no test files in {}", dir.display());
    }
    let mut tests = Vec::new();
    let mut vars = Vars::new();
    let mut env: BTreeMap<String, Vars> = BTreeMap::new();
    for path in &files {
        let file = TestFile::load(path)?;
        let label = label(path, dir);
        for (k, v) in file.vars {
            vars.entry(k).or_insert(v);
        }
        for (name, values) in file.env {
            let slot = env.entry(name).or_default();
            for (k, v) in values {
                slot.entry(k).or_insert(v);
            }
        }
        for mut case in file.tests {
            case.name = format!("{label} / {}", case.name);
            tests.push(case);
        }
    }
    TestFile::from_parts(vars, env, tests)
}

/// `api.toml#2`: the second test in `api.toml`. Gives the file and the
/// test's index (from 0).
pub fn split_test_path(path: &str) -> Option<(PathBuf, usize)> {
    let (file, n) = path.rsplit_once('#')?;
    let n: usize = n.parse().ok()?;
    let file = PathBuf::from(file);
    (file.extension().is_some_and(|e| e == "toml") && n >= 1).then_some((file, n - 1))
}

/// The app's name for test `index` (from 0) of `file`.
pub fn test_path(file: &Path, index: usize) -> String {
    format!("{}#{}", file.display(), index + 1)
}

/// The collection's folders, test files and tests, for the app's sidebar.
pub fn tree(root: &Path) -> Result<Node> {
    let settings = Settings::read(&root.join(MARKER))?;
    let name = settings.name.unwrap_or_else(|| {
        root.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    });
    Ok(dir_node(root, name.clone()).unwrap_or(Node {
        name,
        path: root.to_path_buf(),
        kind: "folder",
        method: None,
        children: Vec::new(),
    }))
}

fn dir_node(dir: &Path, name: String) -> Option<Node> {
    let paths = sorted_entries(dir);
    let mut children = Vec::new();
    for path in paths.iter().filter(|p| p.is_file() && is_test_file(p)) {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let tests = crate::edit::read(&text)
            .map(|doc| doc.tests)
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(i, t)| Node {
                name: t.name,
                path: PathBuf::from(test_path(path, i)),
                kind: "request",
                method: Some(if t.method.is_empty() {
                    "GET".into()
                } else {
                    t.method.to_uppercase()
                }),
                children: Vec::new(),
            })
            .collect();
        children.push(Node {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            path: path.clone(),
            kind: "folder",
            method: None,
            children: tests,
        });
    }
    for path in paths.iter().filter(|p| p.is_dir() && !skipped(p)) {
        let sub = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if let Some(node) = dir_node(path, sub) {
            children.push(node);
        }
    }
    (!children.is_empty() || dir.join(MARKER).is_file()).then(|| Node {
        name,
        path: dir.to_path_buf(),
        kind: "folder",
        method: None,
        children,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_inherit_from_folders_and_the_collection() {
        let dir = std::env::temp_dir().join(format!("hermetic-toml-col-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("users/admin")).unwrap();
        std::fs::create_dir_all(dir.join("fixtures")).unwrap();
        std::fs::write(
            dir.join(MARKER),
            "name = \"Shop\"\n[auth]\nbearer = \"{{token}}\"\n[vars]\nbase_url = \"http://a.test\"\nteam = \"core\"\n[env.staging]\nbase_url = \"http://staging.test\"\n[headers]\nX-App = \"hermetic\"\nAccept = \"*/*\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("users/folder.toml"),
            "[vars]\nteam = \"users\"\n[headers]\naccept = \"application/json\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("users/admin/admin.toml"),
            "[vars]\nrole = \"admin\"\n[env.staging]\nrole = \"viewer\"\n[[test]]\nname = \"List\"\nurl = \"/users\"\nheaders = { X-App = \"mine\" }\n[[test]]\nname = \"Make\"\nmethod = \"post\"\nurl = \"/users\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("health.toml"),
            "[[test]]\nname = \"Health\"\nurl = \"/health\"\n",
        )
        .unwrap();
        // A recorded fixture is TOML too, but not a test file.
        std::fs::write(
            dir.join("fixtures/001-post.toml"),
            "method = \"POST\"\npath = \"/x\"\n",
        )
        .unwrap();

        let file = TestFile::load(&dir.join("users/admin/admin.toml")).unwrap();
        assert_eq!(file.vars["base_url"], "http://a.test");
        assert_eq!(file.vars["team"], "users");
        assert_eq!(file.vars["role"], "admin");
        assert_eq!(file.env["staging"]["base_url"], "http://staging.test");
        assert_eq!(file.env["staging"]["role"], "viewer");
        let list = &file.tests[0];
        assert_eq!(list.headers["X-App"], "mine");
        assert_eq!(list.headers["accept"], "application/json");
        assert!(!list.headers.contains_key("Accept"));
        assert_eq!(list.headers["Authorization"], "Bearer {{token}}");

        let names: Vec<String> = files_in(&dir).iter().map(|p| label(p, &dir)).collect();
        assert_eq!(names, ["health.toml", "users/admin/admin.toml"]);
        let all = TestFile::load_any(&dir.join("users")).unwrap();
        assert_eq!(all.tests.len(), 2);
        assert_eq!(all.tests[0].name, "admin/admin.toml / List");

        let tree = tree(&dir).unwrap();
        assert_eq!(tree.name, "Shop");
        let names: Vec<&str> = tree.children.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["health.toml", "users"]);
        let admin = &tree.children[1].children[0].children[0];
        assert_eq!(admin.children[1].method.as_deref(), Some("POST"));
        let (file, i) = split_test_path(&admin.children[1].path.to_string_lossy()).unwrap();
        assert_eq!(
            (file.file_name().unwrap().to_str().unwrap(), i),
            ("admin.toml", 1)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
