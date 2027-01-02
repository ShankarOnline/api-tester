//! Bruno collections, run by Hermetic as they are.
//!
//! A Bruno collection is a folder with a `bruno.json`. Each `.bru` file in
//! it (or in its subfolders) is a request; `collection.bru` and each
//! folder's `folder.bru` hold headers, auth and variables shared by what's
//! inside; `environments/*.bru` are the environments; a `.env` file next to
//! `bruno.json` gives `{{process.env.NAME}}` values.
//!
//! Bruno's newer OpenCollection YAML layout works the same way: an
//! `opencollection.yml` instead of `bruno.json` and `collection.bru`, and
//! `.yml` files instead of `.bru` ones (see [`crate::opencollection`]).
//!
//! Loading turns all of it into an ordinary Hermetic [`TestFile`]: the
//! runner, the CLI and the app don't need to know it came from Bruno.
//! What Hermetic can't run yet (some auth modes, multipart bodies)
//! is listed in notes rather than silently skipped.
//!
//! The layout and rules follow Bruno (<https://github.com/usebruno/bruno>),
//! Copyright (c) 2022 Anoop M D, Anusree P S and Contributors, MIT License.
//! See THIRD_PARTY.md.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::assert::{Assertion, Expr};
use crate::bru::{Block, BruFile, Pair};
use crate::opencollection;
use crate::script::{Script, Scripts};
use crate::testfile::{TestCase, TestFile};
use crate::vars::{PROCESS_ENV, Vars};

/// The file that marks a folder as a Bruno collection.
pub const MARKER: &str = "bruno.json";

/// The Bruno collection `path` is in (a folder holding `bruno.json` or
/// `opencollection.yml`), if any: `path` itself, or a folder above it.
pub fn find_root(path: &Path) -> Option<PathBuf> {
    let start = if path.is_dir() { path } else { path.parent()? };
    start
        .ancestors()
        .find(|dir| dir.join(MARKER).is_file() || dir.join(opencollection::MARKER).is_file())
        .map(Path::to_path_buf)
}

/// True if the collection at `root` is OpenCollection YAML.
pub fn is_yaml_collection(root: &Path) -> bool {
    root.join(opencollection::MARKER).is_file()
}

/// True if `path` should be run as (part of) a Bruno collection: a `.bru`
/// file, a `.yml` request in a collection, or a folder inside one.
pub fn is_bruno_path(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "bru")
        || (path.is_dir() && find_root(path).is_some())
        || (opencollection::is_yaml(path)
            && find_root(path).is_some_and(|r| is_yaml_collection(&r)))
}

/// True for a file name that is a request (not settings or the marker).
fn is_request_file(name: &str) -> bool {
    let shared = [
        "folder.bru",
        "collection.bru",
        "folder.yml",
        "folder.yaml",
        opencollection::MARKER,
    ];
    (name.ends_with(".bru") || name.ends_with(".yml") || name.ends_with(".yaml"))
        && !shared.contains(&name)
}

/// A folder's (or the collection's) shared settings file, if it has one.
fn settings_file(dir: &Path, names: &[&str]) -> Option<PathBuf> {
    names.iter().map(|n| dir.join(n)).find(|p| p.is_file())
}

fn folder_file(dir: &Path) -> Option<PathBuf> {
    settings_file(dir, &["folder.bru", "folder.yml", "folder.yaml"])
}

/// Loads the requests at `path`: a whole collection, one of its folders,
/// or one `.bru` file. Shared settings come from the collection and the
/// folders above, whichever part is run.
pub fn load(path: &Path) -> Result<TestFile> {
    load_with(path, None)
}

/// Loads one request whose text is being edited (and may not be saved):
/// `file` stands in for what's on disk at `path`, with everything it
/// inherits from the folders above.
pub fn load_edited(path: &Path, file: &BruFile) -> Result<TestFile> {
    let canonical = path
        .canonicalize()
        .with_context(|| format!("could not open {}", path.display()))?;
    load_with(path, Some((&canonical, file)))
}

fn load_with(path: &Path, edited: Option<(&Path, &BruFile)>) -> Result<TestFile> {
    let root = find_root(path).with_context(|| {
        format!(
            "{} is not in a Bruno collection (no {MARKER} in it or a folder above it)",
            path.display()
        )
    })?;
    let path = path
        .canonicalize()
        .with_context(|| format!("could not open {}", path.display()))?;
    let root = root.canonicalize()?;

    let mut notes = Vec::new();
    let mut vars = dot_env(&root.join(".env"))?;
    let mut scope = Scope::default();
    if let Some(collection_bru) = settings_file(&root, &["collection.bru", opencollection::MARKER])
    {
        let file = read(&collection_bru)?;
        vars.extend(typed_vars(file.block("vars:pre-request")));
        scope = scope.inside(&file, "the collection", &mut notes);
    }
    let env = environments(&root.join("environments"))?;

    let mut tests = Vec::new();
    walk(&root, &root, &path, edited, &scope, &mut tests, &mut notes)?;
    if tests.is_empty() {
        bail!("no requests found in {}", path.display());
    }
    let mut file = TestFile::from_parts(vars, env, tests)?;
    file.notes = notes;
    file.bruno = true;
    Ok(file)
}

/// What a folder passes down to what's inside it.
#[derive(Debug, Clone, Default)]
struct Scope {
    /// Folder names from the collection down, for test names.
    path: Vec<String>,
    headers: Vec<(String, String)>,
    /// The auth that `auth: inherit` means here.
    auth: Option<Auth>,
    /// Folder variables (the collection's are the file's own).
    vars: Vars,
    /// Scripts from the collection and folders, in the order they run
    /// around a request's own: pre from the outside in, post and tests from
    /// the inside out (Bruno's "sandwich").
    scripts: Scripts,
}

impl Scope {
    /// The scope inside a folder (or the collection) with this `.bru` file.
    fn inside(&self, file: &BruFile, what: &str, notes: &mut Vec<String>) -> Scope {
        let mut scope = self.clone();
        for pair in enabled(file.block("headers")) {
            set_header(&mut scope.headers, &pair.key, &pair.value.text());
        }
        match file.block("auth").and_then(|b| b.get("mode")).as_deref() {
            None | Some("inherit") => {}
            Some(mode) => scope.auth = Some(Auth::read(mode, file)),
        }
        if what != "the collection" {
            scope
                .vars
                .extend(typed_vars(file.block("vars:pre-request")));
        }
        let _ = notes;
        let text = |name: &str| {
            file.block(name)
                .and_then(Block::text)
                .filter(|t| !t.trim().is_empty())
                .map(str::to_string)
        };
        if let Some(code) = text("script:pre-request") {
            scope.scripts.pre.push(Script::new(code, what));
        }
        if let Some(code) = text("script:post-response") {
            scope.scripts.post.insert(0, Script::new(code, what));
        }
        if let Some(code) = text("tests") {
            scope.scripts.tests.insert(0, Script::new(code, what));
        }
        scope
    }
}

fn walk(
    root: &Path,
    dir: &Path,
    only: &Path,
    edited: Option<(&Path, &BruFile)>,
    scope: &Scope,
    tests: &mut Vec<TestCase>,
    notes: &mut Vec<String>,
) -> Result<()> {
    let mut requests = Vec::new();
    let mut folders = Vec::new();
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("could not read {}", dir.display()))?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    entries.sort();
    for path in entries {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if path.is_dir() {
            let skip = name.starts_with('.')
                || matches!(name, "node_modules" | "environments") && dir == root;
            if !skip {
                folders.push(path);
            }
        } else if is_request_file(name) {
            requests.push(path);
        }
    }

    // Requests by their `seq`, then folders by theirs (or by name).
    let mut items = Vec::new();
    for path in requests {
        // Only the part asked for runs: one file, or a folder's requests.
        if !(only == root || path.starts_with(only)) {
            continue;
        }
        let file = match edited {
            Some((at, file)) if at == path => file.clone(),
            _ => read(&path)?,
        };
        let seq = seq_of(&file);
        items.push((0, seq, path, Some(file)));
    }
    for path in folders {
        // Folders on the way to `only`, or inside it.
        if !(path.starts_with(only) || only.starts_with(&path)) {
            continue;
        }
        let seq = match folder_file(&path) {
            Some(folder_bru) => seq_of(&read(&folder_bru)?),
            None => f64::MAX,
        };
        items.push((1, seq, path, None));
    }
    items.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));

    for (_, _, path, file) in items {
        match file {
            Some(file) => {
                if let Some(case) = request(&path, &file, scope, notes)? {
                    tests.push(case);
                }
            }
            None => {
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let mut inner = if let Some(folder_bru) = folder_file(&path) {
                    let file = read(&folder_bru)?;
                    let label = file
                        .block("meta")
                        .and_then(|m| m.get("name"))
                        .unwrap_or_else(|| name.clone());
                    let mut s = scope.inside(&file, &format!("folder {label:?}"), notes);
                    s.path.push(label);
                    s
                } else {
                    let mut s = scope.clone();
                    s.path.push(name);
                    s
                };
                inner.path.retain(|p| !p.is_empty());
                walk(root, &path, only, edited, &inner, tests, notes)?;
            }
        }
    }
    Ok(())
}

/// A folder or request in a collection, for the app's sidebar.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Node {
    pub name: String,
    pub path: PathBuf,
    /// "folder" or "request".
    pub kind: &'static str,
    /// For a request: GET, POST..., WS for a WebSocket request, or GRPC (not
    /// sent yet).
    pub method: Option<String>,
    pub children: Vec<Node>,
}

/// The collection's folders and requests, in run order.
pub fn tree(root: &Path) -> Result<Node> {
    folder_node(root, root, name(root))
}

/// The collection's name: from `bruno.json` or `opencollection.yml`, or
/// its folder's name.
pub fn name(root: &Path) -> String {
    std::fs::read_to_string(root.join(MARKER))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.get("name").and_then(Value::as_str).map(String::from))
        .or_else(|| {
            std::fs::read_to_string(root.join(opencollection::MARKER))
                .ok()
                .and_then(|t| opencollection::collection_name(&t))
        })
        .unwrap_or_else(|| {
            root.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        })
}

fn folder_node(root: &Path, dir: &Path, name: String) -> Result<Node> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("could not read {}", dir.display()))?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    entries.sort();
    let mut items: Vec<(u8, f64, Node)> = Vec::new();
    for path in entries {
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        if path.is_dir() {
            if file_name.starts_with('.')
                || (dir == root && matches!(file_name.as_str(), "node_modules" | "environments"))
            {
                continue;
            }
            let (label, seq) = match folder_file(&path).map(|f| read(&f)).transpose()? {
                Some(f) => (
                    f.block("meta")
                        .and_then(|m| m.get("name"))
                        .unwrap_or(file_name.clone()),
                    seq_of(&f),
                ),
                None => (file_name.clone(), f64::MAX),
            };
            items.push((1, seq, folder_node(root, &path, label)?));
        } else if is_request_file(&file_name) {
            let stem = path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            // A file that doesn't read still shows, so it can be found.
            let (label, method, seq) = match read(&path) {
                Ok(f) => {
                    let label = f
                        .block("meta")
                        .and_then(|m| m.get("name"))
                        .unwrap_or_else(|| stem.clone());
                    let method = f
                        .blocks
                        .iter()
                        .find_map(|b| match b.name.as_str() {
                            "http" => b.get("method"),
                            "grpc" | "ws" => Some(b.name.clone()),
                            n if [
                                "get", "post", "put", "delete", "patch", "options", "head",
                                "connect", "trace",
                            ]
                            .contains(&n) =>
                            {
                                Some(n.to_string())
                            }
                            _ => None,
                        })
                        .unwrap_or_else(|| "get".into())
                        .to_uppercase();
                    (label, method, seq_of(&f))
                }
                Err(_) => (stem, "?".into(), f64::MAX),
            };
            items.push((
                0,
                seq,
                Node {
                    name: label,
                    path,
                    kind: "request",
                    method: Some(method),
                    children: Vec::new(),
                },
            ));
        }
    }
    items.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.total_cmp(&b.1))
            .then(a.2.path.cmp(&b.2.path))
    });
    Ok(Node {
        name,
        path: dir.to_path_buf(),
        kind: "folder",
        method: None,
        children: items.into_iter().map(|(_, _, n)| n).collect(),
    })
}

/// The next free `seq` in a folder: one more than the highest.
pub fn next_seq(dir: &Path) -> u32 {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(is_request_file)
        })
        .filter_map(|p| read(&p).ok())
        .map(|f| seq_of(&f))
        .filter(|s| s.is_finite() && *s < 1e9)
        .fold(0.0, f64::max) as u32
        + 1
}

/// Reads a `.bru` file, or an OpenCollection `.yml` as the `.bru` it
/// stands for.
pub fn read(path: &Path) -> Result<BruFile> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("could not read {}", path.display()))?;
    let file = if opencollection::is_yaml(path) {
        if path.parent().is_some_and(|p| p.ends_with("environments")) {
            opencollection::env_to_bru(&text)
        } else {
            opencollection::to_bru(&text)
        }
    } else {
        BruFile::parse(&text)
    };
    file.with_context(|| format!("in {}", path.display()))
}

fn seq_of(file: &BruFile) -> f64 {
    file.block("meta")
        .and_then(|m| m.get("seq"))
        .and_then(|s| s.parse().ok())
        .unwrap_or(f64::MAX)
}

/// The pairs of a block that are switched on.
fn enabled(block: Option<&Block>) -> impl Iterator<Item = &Pair> {
    block
        .into_iter()
        .flat_map(|b| b.pairs())
        .filter(|p| p.enabled)
}

/// Sets a header, replacing one of the same name in any case.
fn set_header(headers: &mut Vec<(String, String)>, name: &str, value: &str) {
    headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
    headers.push((name.to_string(), value.to_string()));
}

/// Variables with their types: `@number`, `@boolean` and `@object` above a
/// value make it a number, true/false, or JSON.
fn typed_vars(block: Option<&Block>) -> Vars {
    enabled(block)
        .map(|pair| {
            let text = pair.value.text();
            let value = if pair.annotation("number").is_some() {
                serde_json::from_str::<serde_json::Number>(text.trim())
                    .map(Value::Number)
                    .unwrap_or(Value::from(text))
            } else if pair.annotation("boolean").is_some() {
                match text.trim() {
                    "true" => Value::Bool(true),
                    "false" => Value::Bool(false),
                    _ => Value::from(text),
                }
            } else if pair.annotation("object").is_some() {
                serde_json::from_str(&text).unwrap_or(Value::from(text))
            } else {
                Value::from(text)
            };
            (pair.key.clone(), value)
        })
        .collect()
}

/// Environments: each `environments/NAME.bru` (or `.yml`) file's `vars`.
fn environments(dir: &Path) -> Result<BTreeMap<String, Vars>> {
    let mut envs = BTreeMap::new();
    if !dir.is_dir() {
        return Ok(envs);
    }
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "bru") || opencollection::is_yaml(&path) {
            let name = path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let file = read(&path)?;
            envs.insert(name, typed_vars(file.block("vars")));
        }
    }
    Ok(envs)
}

/// A `.env` file's `NAME=value` lines, as `process.env.NAME` variables.
pub(crate) fn dot_env(path: &Path) -> Result<Vars> {
    let mut vars = Vars::new();
    if !path.is_file() {
        return Ok(vars);
    }
    let text = std::fs::read_to_string(path)?;
    for line in text.lines() {
        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((name, value)) = line.split_once('=') {
            let value = value.trim();
            let value = ['"', '\'']
                .iter()
                .find_map(|q| value.strip_prefix(*q).and_then(|v| v.strip_suffix(*q)))
                .unwrap_or(value);
            vars.insert(format!("{PROCESS_ENV}{}", name.trim()), Value::from(value));
        }
    }
    Ok(vars)
}

/// The auth modes Hermetic sends itself.
#[derive(Debug, Clone)]
enum Auth {
    None,
    Basic {
        username: String,
        password: String,
    },
    Bearer(String),
    ApiKey {
        key: String,
        value: String,
        in_query: bool,
    },
    /// Digest, OAuth 2 or AWS Signature, done as the request is sent.
    Sent(crate::auth::Auth),
    /// A mode Hermetic can't do yet.
    Other(String),
}

impl Auth {
    fn read(mode: &str, file: &BruFile) -> Auth {
        let get = |block: &str, key: &str| {
            file.block(block)
                .and_then(|b| b.get(key))
                .unwrap_or_default()
        };
        match mode {
            "none" => Auth::None,
            "basic" => Auth::Basic {
                username: get("auth:basic", "username"),
                password: get("auth:basic", "password"),
            },
            "bearer" => Auth::Bearer(get("auth:bearer", "token")),
            "apikey" => Auth::ApiKey {
                key: get("auth:apikey", "key"),
                value: get("auth:apikey", "value"),
                in_query: get("auth:apikey", "placement") == "queryparams",
            },
            other => {
                match crate::auth::Auth::from_fields(other, |k| get(&format!("auth:{other}"), k)) {
                    Some(auth) => Auth::Sent(auth),
                    None => Auth::Other(other.to_string()),
                }
            }
        }
    }
}

/// The folders a Bruno collection's `.proto` files import from: the
/// collection's own, and the ones `bruno.json` lists (under `protobuf`,
/// `importPaths`) that are switched on.
fn proto_paths(root: &Path) -> Vec<PathBuf> {
    let mut paths = vec![root.to_path_buf()];
    let listed = std::fs::read_to_string(root.join(MARKER))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let listed = listed
        .as_ref()
        .and_then(|json| json.pointer("/protobuf/importPaths"))
        .and_then(Value::as_array);
    for item in listed.into_iter().flatten() {
        let enabled = item.get("enabled").and_then(Value::as_bool) != Some(false);
        if let Some(path) = item.get("path").and_then(Value::as_str).filter(|_| enabled) {
            let path = root.join(path);
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
    }
    paths
}

/// One `.bru` request as a Hermetic test. None for a request that can't
/// be sent (a kind Hermetic doesn't know, a gRPC request with no method),
/// which gets a note instead.
fn request(
    path: &Path,
    file: &BruFile,
    scope: &Scope,
    notes: &mut Vec<String>,
) -> Result<Option<TestCase>> {
    let meta = file.block("meta");
    let file_name = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let label = meta.and_then(|m| m.get("name")).unwrap_or(file_name);
    let mut name_parts = scope.path.clone();
    name_parts.push(label);
    let name = name_parts.join(" / ");

    let kind = meta
        .and_then(|m| m.get("type"))
        .unwrap_or_else(|| "http".into());
    const METHODS: [&str; 9] = [
        "get", "post", "put", "delete", "patch", "options", "head", "connect", "trace",
    ];
    // A WebSocket request: a `ws` block, and its messages in `body:ws`
    // blocks.
    let is_ws = matches!(kind.as_str(), "ws" | "ws-request" | "websocket");
    // A gRPC request: a `grpc` block, its metadata (headers) in
    // `metadata`, and its messages in `body:grpc` blocks.
    let is_grpc = matches!(kind.as_str(), "grpc" | "grpc-request");
    let grpc_method = file
        .block("grpc")
        .and_then(|b| b.get("method"))
        .filter(|m| !m.trim().is_empty());
    if is_grpc && file.block("grpc").is_some() && grpc_method.is_none() {
        notes.push(format!(
            "{name}: this gRPC request names no method to call; skipped"
        ));
        return Ok(None);
    }
    let http = if is_ws {
        file.block("ws")
    } else if is_grpc {
        file.block("grpc")
    } else {
        file.blocks
            .iter()
            .find(|b| METHODS.contains(&b.name.as_str()) || b.name == "http")
            .filter(|_| {
                matches!(
                    kind.as_str(),
                    "http" | "http-request" | "graphql" | "graphql-request"
                )
            })
    };
    let Some(http) = http else {
        notes.push(format!("{name}: {kind} requests are not sent yet; skipped"));
        return Ok(None);
    };
    let method = if is_ws {
        "GET".to_string()
    } else if is_grpc {
        "POST".to_string()
    } else if http.name == "http" {
        http.get("method").unwrap_or_else(|| "GET".into())
    } else {
        http.name.clone()
    };

    // Path parameters: `/users/:id` with `params:path { id: 7 }`.
    let mut url = http.get("url").unwrap_or_default();
    for pair in enabled(file.block("params:path")) {
        url = replace_path_param(&url, &pair.key, &pair.value.text());
    }
    let mut case = TestCase::new(&name, &method, url);
    let mut own_notes = Vec::new();

    // Headers: the collection's, then each folder's, then the request's.
    let mut headers = scope.headers.clone();
    for pair in enabled(file.block("headers")) {
        set_header(&mut headers, &pair.key, &pair.value.text());
    }
    if is_grpc {
        for pair in enabled(file.block("metadata")) {
            set_header(&mut headers, &pair.key, &pair.value.text());
        }
    }

    // Auth: the request's mode, or the folder's (and so on up) if it
    // inherits.
    let auth = match http.get("auth").as_deref() {
        None | Some("inherit") => scope.auth.clone(),
        Some(mode) => Some(Auth::read(mode, file)),
    };
    match auth {
        None | Some(Auth::None) => {}
        Some(Auth::Basic { username, password }) => case.basic_auth = Some((username, password)),
        Some(Auth::Bearer(token)) => {
            set_header(&mut headers, "Authorization", &format!("Bearer {token}"))
        }
        Some(Auth::ApiKey {
            key,
            value,
            in_query,
        }) => {
            if in_query {
                case.query.insert(key, value);
            } else if !key.is_empty() {
                set_header(&mut headers, &key, &value);
            }
        }
        Some(Auth::Sent(auth)) => case.auth = Some(auth),
        Some(Auth::Other(mode)) => own_notes.push(format!("{mode} auth is not sent yet")),
    }

    // The body, by the mode the request picked.
    let mode = http.get("body").unwrap_or_else(|| "none".into());
    let text_of = |block: &str| file.block(block).and_then(Block::text).map(str::to_string);
    let content_type = |headers: &mut Vec<(String, String)>, ct: &str| {
        if !headers
            .iter()
            .any(|(n, _)| n.eq_ignore_ascii_case("content-type"))
        {
            headers.push(("Content-Type".into(), ct.into()));
        }
    };
    // How many messages (or subscription results) to wait for, and for
    // how long: `receive` in the request's block is Hermetic's own key,
    // and `timeout` (milliseconds) in `settings` is Bruno's.
    let receive = http.get("receive").and_then(|n| n.trim().parse().ok());
    let wait_ms = file
        .block("settings")
        .and_then(|s| s.get("timeout"))
        .and_then(|t| t.trim().parse::<u64>().ok())
        .filter(|ms| *ms > 0);
    let to_socket = |url: &str| crate::websocket::is_websocket(url);
    match mode.as_str() {
        _ if is_ws => {
            let messages: Vec<Value> = file
                .blocks
                .iter()
                .filter(|b| b.name == "body:ws")
                .filter_map(|b| b.get("content"))
                .filter(|content| !content.trim().is_empty())
                .map(Value::from)
                .collect();
            // An answer to each message, unless it says how many.
            case.receive = Some(receive.unwrap_or(messages.len().max(1)));
            case.wait_ms = wait_ms;
            case.send = messages;
        }
        _ if is_grpc => {
            case.grpc = grpc_method.clone();
            case.send = file
                .blocks
                .iter()
                .filter(|b| b.name == "body:grpc")
                .filter_map(|b| b.get("content"))
                .filter(|content| !content.trim().is_empty())
                .map(Value::from)
                .collect();
            case.receive = receive;
            case.wait_ms = wait_ms;
            // The .proto file is written from the collection's folder.
            // With none, the server is asked (reflection).
            let dir = path.parent().unwrap_or(Path::new(""));
            let root = find_root(path).unwrap_or_else(|| dir.to_path_buf());
            if let Some(proto) = http.get("protoPath").filter(|p| !p.trim().is_empty()) {
                let proto = proto.trim();
                let from_root = root.join(proto);
                case.proto_file = Some(if !from_root.is_file() && dir.join(proto).is_file() {
                    dir.join(proto)
                } else {
                    from_root
                });
            }
            case.proto_paths = proto_paths(&root);
            if file
                .blocks
                .iter()
                .any(|b| b.name.starts_with("script:grpc:"))
            {
                own_notes.push(
                    "its gRPC scripts (before-call-start and the like) are not run".to_string(),
                );
            }
        }
        "none" => {}
        "json" => {
            case.body = text_of("body:json");
            content_type(&mut headers, "application/json");
        }
        "text" => {
            case.body = text_of("body:text");
            content_type(&mut headers, "text/plain");
        }
        "xml" => {
            case.body = text_of("body:xml");
            content_type(&mut headers, "application/xml");
        }
        "sparql" => {
            case.body = text_of("body:sparql");
            content_type(&mut headers, "application/sparql-query");
        }
        "formUrlEncoded" => {
            case.form = enabled(file.block("body:form-urlencoded"))
                .map(|p| (p.key.clone(), p.value.text()))
                .collect();
        }
        "graphql" => {
            let query = text_of("body:graphql").unwrap_or_default();
            let variables = text_of("body:graphql:vars").filter(|v| !v.trim().is_empty());
            // The variables are JSON text that may hold {{placeholders}},
            // so the body is put together as text.
            case.body = Some(format!(
                "{{\"query\":{},\"variables\":{}}}",
                Value::from(query),
                variables.as_deref().unwrap_or("{}")
            ));
            content_type(&mut headers, "application/json");
            // `errors` in the response fail it; to a ws:// URL, it's a
            // subscription.
            case.is_graphql = true;
            case.receive = receive;
            if to_socket(&case.url) {
                case.wait_ms = wait_ms;
            }
        }
        other => own_notes.push(format!(
            "{other} bodies are not sent yet; sent without a body"
        )),
    }
    case.headers = headers.into_iter().collect();

    // Variables: the folders', then the request's own.
    case.vars = scope.vars.clone();
    case.vars.extend(typed_vars(file.block("vars:pre-request")));
    // Post-response variables Hermetic reads itself, or JavaScript
    // expressions run as a script (before the request's own).
    let mut js_vars = String::new();
    for pair in enabled(file.block("vars:post-response")) {
        match Expr::parse(&pair.value.text()) {
            Some(expr) => {
                case.save_from.insert(pair.key.clone(), expr);
            }
            None => js_vars.push_str(&format!(
                "bru.setVar({}, ({}));\n",
                Value::from(pair.key.as_str()),
                pair.value.text()
            )),
        }
    }
    let text = |name: &str| {
        file.block(name)
            .and_then(Block::text)
            .filter(|t| !t.trim().is_empty())
            .map(str::to_string)
    };
    case.scripts = scope.scripts.clone();
    if let Some(code) = text("script:pre-request") {
        case.scripts.pre.push(Script::new(code, ""));
    }
    if let Some(code) = text("script:post-response") {
        case.scripts.post.insert(0, Script::new(code, ""));
    }
    if !js_vars.is_empty() {
        case.scripts
            .post
            .insert(0, Script::new(js_vars, "its post-response variables"));
    }
    if let Some(code) = text("tests") {
        case.scripts.tests.insert(0, Script::new(code, ""));
    }
    for pair in enabled(file.block("assert")) {
        match Assertion::parse(&pair.key, &pair.value.text()) {
            Ok(assertion) => case.asserts.push(assertion),
            Err(why) => own_notes.push(format!("not checked: {why}")),
        }
    }
    for note in own_notes {
        notes.push(format!("{name}: {note}"));
        case.notes.push(note);
    }
    Ok(Some(case))
}

/// `/users/:id/posts` with id = 7 is `/users/7/posts`.
fn replace_path_param(url: &str, name: &str, value: &str) -> String {
    let (base, query) = match url.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (url, None),
    };
    let target = format!(":{name}");
    let replaced: Vec<String> = base
        .split('/')
        .map(|seg| {
            if seg == target {
                value.to_string()
            } else {
                seg.to_string()
            }
        })
        .collect();
    let mut out = replaced.join("/");
    if let Some(q) = query {
        out.push('?');
        out.push_str(q);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small collection on disk, removed when dropped.
    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn collection(name: &str, files: &[(&str, &str)]) -> Dir {
        let dir =
            std::env::temp_dir().join(format!("hermetic-bruno-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (path, text) in files {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        Dir(dir)
    }

    fn users(test: &str) -> Dir {
        collection(
            &format!("users-{test}"),
            &[
                (
                    "bruno.json",
                    r#"{ "version": "1", "name": "users", "type": "collection" }"#,
                ),
                (".env", "API_TOKEN=s3cret\n"),
                (
                    "collection.bru",
                    "headers {\n  x-app: hermetic\n}\n\nauth {\n  mode: bearer\n}\n\nauth:bearer {\n  token: {{process.env.API_TOKEN}}\n}\n\nvars:pre-request {\n  @number\n  page: 1\n}\n",
                ),
                (
                    "environments/Local.bru",
                    "vars {\n  host: http://localhost:3000\n  ~off: no\n}\nvars:secret [\n  password\n]\n",
                ),
                (
                    "users/folder.bru",
                    "meta {\n  name: Users\n  seq: 1\n}\n\nheaders {\n  x-folder: users\n}\n\nvars:pre-request {\n  path: users\n}\n",
                ),
                (
                    "users/Create user.bru",
                    "meta {\n  name: Create user\n  type: http\n  seq: 1\n}\n\npost {\n  url: {{host}}/{{path}}\n  body: json\n  auth: inherit\n}\n\nbody:json {\n  {\"name\": \"Ada\", \"page\": {{page}}}\n}\n\nvars:post-response {\n  user_id: res.body.id\n  odd: res.body.items.map(x => x)\n}\n\nassert {\n  res.status: eq 201\n  res.body.id: isNumber\n}\n\ntests {\n  test(\"x\", () => {});\n}\n",
                ),
                (
                    "users/Get user.bru",
                    "meta {\n  name: Get user\n  seq: 2\n}\n\nget {\n  url: {{host}}/users/:id?fields=name\n  body: none\n  auth: none\n}\n\nparams:path {\n  id: {{user_id}}\n}\n\nheaders {\n  ~x-off: 1\n  X-Folder: overridden\n}\n",
                ),
                (
                    "Login.bru",
                    "meta {\n  name: Login\n  seq: 5\n}\n\npost {\n  url: {{host}}/login\n  body: formUrlEncoded\n  auth: basic\n}\n\nauth:basic {\n  username: ada\n  password: {{password}}\n}\n\nbody:form-urlencoded {\n  user: ada\n  ~skip: 1\n}\n",
                ),
                (
                    "Stream.bru",
                    "meta {\n  name: Stream\n  type: grpc\n  seq: 9\n}\n\ngrpc {\n  url: localhost:50051\n}\n",
                ),
            ],
        )
    }

    /// The same kind of collection in OpenCollection YAML.
    #[test]
    fn loads_an_opencollection_yaml_collection() {
        let dir = collection(
            "yaml",
            &[
                (
                    "opencollection.yml",
                    "opencollection: 1.0.0\ninfo:\n  name: Shop\nrequest:\n  headers:\n    - name: x-app\n      value: hermetic\n  auth:\n    type: bearer\n    token: \"{{token}}\"\n",
                ),
                (
                    "environments/local.yml",
                    "name: local\nvariables:\n  - name: host\n    value: http://localhost:3000\n  - secret: true\n    name: token\n",
                ),
                (
                    "users/folder.yml",
                    "info:\n  name: Users\n  type: folder\n  seq: 1\nrequest:\n  headers:\n    - name: x-folder\n      value: users\n",
                ),
                (
                    "users/Get user.yml",
                    "info:\n  name: Get user\n  type: http\n  seq: 2\nhttp:\n  method: GET\n  url: \"{{host}}/users/{{user_id}}\"\n  auth: inherit\nruntime:\n  assertions:\n    - expression: res.status\n      operator: eq\n      value: \"200\"\n",
                ),
                (
                    "users/Create user.yml",
                    "info:\n  name: Create user\n  type: http\n  seq: 1\nhttp:\n  method: POST\n  url: \"{{host}}/users\"\n  body:\n    type: json\n    data: '{\"name\": \"Ada\"}'\n  auth: inherit\nruntime:\n  actions:\n    - type: set-variable\n      phase: after-response\n      selector:\n        expression: res.body.id\n      variable:\n        name: user_id\n",
                ),
            ],
        );
        let file = load(&dir.0).unwrap();
        let names: Vec<&str> = file.tests.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Users / Create user", "Users / Get user"]);
        let create = &file.tests[0];
        assert_eq!(create.method().unwrap(), "POST");
        assert_eq!(create.headers["x-app"], "hermetic");
        assert_eq!(create.headers["x-folder"], "users");
        assert_eq!(create.headers["Authorization"], "Bearer {{token}}");
        assert_eq!(create.save_from["user_id"], Expr::Body(vec!["id".into()]));
        assert_eq!(file.tests[1].asserts.len(), 1);
        assert_eq!(file.env["local"]["host"], "http://localhost:3000");
        assert!(is_yaml_collection(&dir.0));
        assert!(is_bruno_path(&dir.0.join("users/Get user.yml")));
        assert_eq!(tree(&dir.0).unwrap().name, "Shop");
        assert_eq!(
            load(&dir.0.join("users/Get user.yml")).unwrap().tests.len(),
            1
        );
    }

    /// Bruno's own WebSocket fixtures (`.bru` and YAML) load as tests
    /// that send their messages.
    #[test]
    fn bruno_websocket_fixtures() {
        let Ok(root) = std::env::var("BRUNO_E2E") else {
            return;
        };
        let out = std::process::Command::new("grep")
            .args([
                "-rlE",
                "type: (ws|websocket)$",
                "--include=*.bru",
                "--include=*.yml",
            ])
            .arg(format!("{root}/websockets"))
            .output()
            .unwrap();
        let mut seen = 0;
        for path in String::from_utf8_lossy(&out.stdout).lines() {
            let path = Path::new(path);
            if find_root(path).is_none() {
                continue;
            }
            let file = load(path).unwrap_or_else(|e| panic!("{}: {e:#}", path.display()));
            assert!(
                file.notes.is_empty(),
                "{}: {:?}",
                path.display(),
                file.notes
            );
            let case = &file.tests[0];
            assert!(case.url.contains("ws"), "{}", path.display());
            assert!(!case.send.is_empty(), "{}", path.display());
            assert_eq!(case.receive, Some(case.send.len()), "{}", path.display());
            seen += 1;
        }
        assert!(seen >= 10, "only {seen} WebSocket fixtures found");
    }

    #[test]
    fn loads_a_collection_with_everything_inherited() {
        let dir = users("all");
        let file = load(&dir.0).unwrap();
        let names: Vec<&str> = file.tests.iter().map(|t| t.name.as_str()).collect();
        // Requests first, by seq, then folders by seq.
        assert_eq!(names, ["Login", "Users / Create user", "Users / Get user"]);

        let create = &file.tests[1];
        assert_eq!(create.method().unwrap(), "POST");
        assert_eq!(create.url, "{{host}}/{{path}}");
        assert_eq!(create.headers["x-app"], "hermetic");
        assert_eq!(create.headers["x-folder"], "users");
        assert_eq!(
            create.headers["Authorization"],
            "Bearer {{process.env.API_TOKEN}}"
        );
        assert_eq!(create.headers["Content-Type"], "application/json");
        assert_eq!(create.vars["path"], "users");
        assert_eq!(create.save_from["user_id"], Expr::Body(vec!["id".into()]));
        assert_eq!(create.asserts.len(), 2);
        // JavaScript runs as scripts: the post-response variable that
        // isn't a plain path, then the request's tests.
        assert_eq!(
            create.scripts.post[0].code,
            "bru.setVar(\"odd\", (res.body.items.map(x => x)));\n"
        );
        assert_eq!(create.scripts.tests[0].code, "test(\"x\", () => {});");
        assert!(create.notes.is_empty(), "{:?}", create.notes);

        let get = &file.tests[2];
        assert_eq!(get.url, "{{host}}/users/{{user_id}}?fields=name");
        assert!(!get.headers.contains_key("Authorization"));
        assert!(!get.headers.contains_key("x-off"));
        assert_eq!(
            get.headers.get("X-Folder").map(String::as_str),
            Some("overridden")
        );
        assert!(!get.headers.contains_key("x-folder"));

        let login = &file.tests[0];
        assert_eq!(login.form, [("user".to_string(), "ada".to_string())]);
        assert_eq!(
            login.basic_auth,
            Some(("ada".into(), "{{password}}".into()))
        );

        assert_eq!(file.vars["process.env.API_TOKEN"], "s3cret");
        assert_eq!(file.vars["page"], 1);
        assert_eq!(file.env["Local"]["host"], "http://localhost:3000");
        assert!(!file.env["Local"].contains_key("off"));
        assert!(
            file.notes
                .iter()
                .any(|n| n.contains("Stream: this gRPC request names no method to call")),
            "{:?}",
            file.notes
        );
    }

    #[test]
    fn loads_a_grpc_request() {
        let dir = collection(
            "grpc",
            &[
                (
                    "bruno.json",
                    r#"{"name": "g", "protobuf": {"importPaths": [{"path": "./shared", "enabled": true}, {"path": "./off", "enabled": false}]}}"#,
                ),
                (
                    "Hello.bru",
                    "meta {\n  name: Hello\n  type: grpc\n  seq: 10\n}\n\ngrpc {\n  url: {{grpc_host}}\n  method: /hello.Greeter/LotsOfGreetings\n  body: grpc\n  auth: inherit\n  methodType: client-streaming\n  protoPath: protos/hello.proto\n}\n\nmetadata {\n  x-token: t0k\n  ~x-off: 1\n}\n\nbody:grpc {\n  name: message 1\n  content: '''\n    {\n      \"name\": \"Ada\"\n    }\n  '''\n}\n\nbody:grpc {\n  name: message 2\n  content: '''\n    {\"name\": \"Grace\"}\n  '''\n}\n\nscript:grpc:after-call-end {\n  console.log(1);\n}\n",
                ),
            ],
        );
        let file = load(&dir.0).unwrap();
        // A gRPC request: method, metadata, messages, .proto file.
        let hello = file
            .tests
            .iter()
            .find(|t| t.name.ends_with("Hello"))
            .unwrap();
        assert_eq!(
            hello.grpc.as_deref(),
            Some("/hello.Greeter/LotsOfGreetings")
        );
        assert_eq!(hello.url, "{{grpc_host}}");
        assert_eq!(hello.headers["x-token"], "t0k");
        assert!(!hello.headers.contains_key("x-off"));
        assert_eq!(
            hello.send,
            [
                Value::from("{\n  \"name\": \"Ada\"\n}"),
                Value::from("{\"name\": \"Grace\"}")
            ]
        );
        // The collection's folder is read by its real path (macOS and Windows
        // both give temporary folders a second name), so compare with that.
        let root = dir.0.canonicalize().unwrap();
        assert_eq!(
            hello.proto_file.as_deref(),
            Some(root.join("protos").join("hello.proto").as_path())
        );
        assert_eq!(hello.proto_paths, [root.clone(), root.join("shared")]);
        assert!(hello.notes[0].contains("gRPC scripts"), "{:?}", hello.notes);
    }

    #[test]
    fn runs_one_folder_or_one_file_with_shared_settings() {
        let dir = users("part");
        let folder = load(&dir.0.join("users")).unwrap();
        assert_eq!(folder.tests.len(), 2);
        assert_eq!(folder.tests[0].headers["x-app"], "hermetic");
        let one = load(&dir.0.join("users/Get user.bru")).unwrap();
        assert_eq!(one.tests.len(), 1);
        assert_eq!(one.tests[0].name, "Users / Get user");
    }

    #[test]
    fn explains_problems() {
        let dir = collection(
            "bad",
            &[("bruno.json", "{}"), ("Bad.bru", "get {\n  url x\n}\n")],
        );
        let err = format!("{:#}", load(&dir.0).unwrap_err());
        assert!(
            err.contains("Bad.bru") && err.contains("key: value"),
            "{err}"
        );
        let err = format!("{:#}", load(&std::env::temp_dir()).unwrap_err());
        assert!(err.contains("not in a Bruno collection"), "{err}");
    }

    #[test]
    fn the_tree_is_in_run_order() {
        let dir = users("tree");
        let root = tree(&dir.0).unwrap();
        assert_eq!(root.name, "users");
        let names: Vec<(&str, Option<&str>)> = root
            .children
            .iter()
            .map(|n| (n.name.as_str(), n.method.as_deref()))
            .collect();
        assert_eq!(
            names,
            [
                ("Login", Some("POST")),
                ("Stream", Some("GRPC")),
                ("Users", None)
            ]
        );
        let users = &root.children[2];
        assert_eq!(users.children.len(), 2);
        assert_eq!(users.children[1].name, "Get user");
        assert_eq!(next_seq(&dir.0.join("users")), 3);
    }

    #[test]
    fn an_edited_request_is_sent_with_what_it_inherits() {
        let dir = users("edited");
        let path = dir.0.join("users/Get user.bru");
        let mut file = read(&path).unwrap();
        let mut request = crate::bruno_edit::BruRequest::read(&file, "x");
        request.url = "{{host}}/edited".into();
        request.apply(&mut file);
        let loaded = load_edited(&path, &file).unwrap();
        assert_eq!(loaded.tests.len(), 1);
        assert_eq!(loaded.tests[0].url, "{{host}}/edited");
        assert_eq!(loaded.tests[0].headers["x-app"], "hermetic");
        // Not saved: the file on disk is as it was.
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("/users/:id")
        );
    }

    #[test]
    fn path_params_leave_the_rest_alone() {
        assert_eq!(
            replace_path_param("{{h}}/a/:id/b/:idx?q=:id", "id", "7"),
            "{{h}}/a/7/b/:idx?q=:id"
        );
    }

    /// Bruno's own test collection loads. Set BRUNO_COLLECTION to a
    /// checkout of packages/bruno-tests/collection to run it.
    #[test]
    fn bruno_test_collection_loads() {
        let Ok(root) = std::env::var("BRUNO_COLLECTION") else {
            return;
        };
        let file = load(Path::new(&root)).unwrap();
        eprintln!(
            "{} requests, {} notes, envs {:?}",
            file.tests.len(),
            file.notes.len(),
            file.env.keys().collect::<Vec<_>>()
        );
        for note in file.notes.iter().take(15) {
            eprintln!("  {note}");
        }
        assert!(file.tests.len() > 150);
    }
}
