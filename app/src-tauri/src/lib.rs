//! Hermetic's desktop app, the Rust side. The window (app/src) calls the
//! commands below and listens for "webhook" events. The work itself is done
//! by the same library the `hermetic` command uses.

mod menu;

use std::collections::BTreeMap;
use std::error::Error;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, UNIX_EPOCH};

use hermetic::bru::BruFile;
use hermetic::bruno::{self, Node};
use hermetic::bruno_edit::BruRequest;
use hermetic::catcher::{self, Captured};
use hermetic::edit::{self, EditDoc, EditTest};
use hermetic::fixture::Fixture;
use hermetic::opencollection;
use hermetic::runner::{self, Exchange, Tally, TestResult};
use hermetic::signature::Scheme;
use hermetic::testfile::TestFile;
use hermetic::vars::Vars;
use hermetic::{http_edit, http_file, settings_edit, toml_bru, toml_collection};
use http::StatusCode;
use serde::{Deserialize, Serialize};
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter, Manager, State};

/// The app's state, shared by every command (Tauri hands it to them).
#[derive(Default)]
struct Inspector {
    /// The task forwarding the running catcher's webhooks. It owns the
    /// catcher, so aborting it drops the catcher, which stops its server.
    forwarder: Mutex<Option<JoinHandle<()>>>,
    /// Everything caught or loaded. Kept here, not in the window, so saves
    /// and replays use the exact bytes.
    entries: Mutex<Entries>,
    /// For replays. One client reuses connections across them.
    client: reqwest::Client,
}

/// Webhooks by id. Ids are never reused, so the window's ids stay valid
/// when entries are removed.
#[derive(Default)]
struct Entries {
    next_id: usize,
    all: BTreeMap<usize, Entry>,
}

enum Entry {
    /// Received by the catcher.
    Caught(Captured),
    /// Read from a fixture file.
    Loaded(Fixture),
}

impl Entries {
    fn add(&mut self, entry: Entry) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        self.all.insert(id, entry);
        id
    }

    /// The webhook as a fixture: what save and replay work from.
    fn fixture(&self, id: usize) -> Result<Fixture, String> {
        match self.all.get(&id) {
            Some(Entry::Caught(captured)) => Ok(Fixture::from_captured(captured)),
            Some(Entry::Loaded(fixture)) => Ok(fixture.clone()),
            None => Err("that webhook is no longer here".to_string()),
        }
    }

    /// Forgets every caught webhook, or every loaded fixture.
    fn remove_all(&mut self, caught: bool) {
        self.all
            .retain(|_, entry| matches!(entry, Entry::Caught(_)) != caught);
    }
}

/// Give up on a replay after this long.
const REPLAY_TIMEOUT: Duration = Duration::from_secs(30);

/// Give up on one test's request after this long (like the CLI's default).
const TEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Show at most this much of a replay's response body.
const SHOWN_BODY: usize = 256 * 1024;

/// How to re-sign a replay. The secret lives only in this request: it is
/// never written anywhere.
#[derive(Deserialize)]
struct Sign {
    scheme: Scheme,
    secret: String,
}

/// What came back from a replay.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReplayResult {
    status: u16,
    /// Like "OK" or "Not Found".
    reason: String,
    ms: u64,
    headers: Vec<(String, String)>,
    /// The body as text (at most SHOWN_BODY bytes), or None when not UTF-8.
    body_text: Option<String>,
    size: usize,
}

/// A webhook as the window sees it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Webhook {
    id: usize,
    method: String,
    path: String,
    query: Option<String>,
    headers: Vec<(String, String)>,
    /// The body as text, or None when it is not UTF-8.
    body_text: Option<String>,
    size: usize,
    /// Who sent it (an IP address), or the fixture's file name.
    from: String,
    /// When it was caught; None for a fixture.
    received_ms: Option<u64>,
    /// The fixture file it was read from; None when caught.
    file: Option<String>,
}

impl Webhook {
    fn new(id: usize, c: &Captured) -> Self {
        Webhook {
            id,
            method: c.method.to_string(),
            path: c.uri.path().to_string(),
            query: c.uri.query().map(str::to_string),
            headers: c
                .headers
                .iter()
                .map(|(name, value)| {
                    let value = String::from_utf8_lossy(value.as_bytes()).into_owned();
                    (name.to_string(), value)
                })
                .collect(),
            body_text: std::str::from_utf8(&c.body).ok().map(str::to_string),
            size: c.body.len(),
            from: c.from.ip().to_string(),
            received_ms: Some(
                c.received_at
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis() as u64),
            ),
            file: None,
        }
    }

    /// A webhook from a fixture file. Fails when its body can't be decoded.
    fn from_fixture(id: usize, file: &Path, f: &Fixture) -> Result<Self, String> {
        let body = f.body_bytes().map_err(|e| format!("{e:#}"))?;
        let (path, query) = match f.path.split_once('?') {
            Some((path, query)) => (path, Some(query.to_string())),
            None => (f.path.as_str(), None),
        };
        Ok(Webhook {
            id,
            method: f.method.clone(),
            path: path.to_string(),
            query,
            headers: f
                .headers
                .iter()
                .map(|(n, v)| (n.clone(), v.clone()))
                .collect(),
            body_text: String::from_utf8(body.clone()).ok(),
            size: body.len(),
            from: file_name(file),
            received_ms: None,
            file: Some(file.display().to_string()),
        })
    }
}

/// A many-line error, like TOML's (which draws the bad line), as one line:
/// its first line and its last, which says what is wrong.
fn one_line(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    match lines.as_slice() {
        [] => String::new(),
        [only] => only.to_string(),
        [first, .., last] => format!("{first}: {last}"),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Starts the catcher (stopping one already running) and returns its URL.
#[tauri::command]
async fn start_catcher(
    app: AppHandle,
    state: State<'_, Inspector>,
    host: String,
    port: u16,
    status: u16,
) -> Result<String, String> {
    stop(&state);
    let host: IpAddr = host
        .trim()
        .parse()
        .map_err(|_| format!("{host:?} is not an IP address, like 127.0.0.1"))?;
    let status = StatusCode::from_u16(status).map_err(|e| e.to_string())?;
    let mut running = catcher::start(SocketAddr::new(host, port), status)
        .await
        .map_err(|e| format!("{e:#}"))?;
    let url = running.url();

    let forwarder = tauri::async_runtime::spawn(async move {
        while let Some(captured) = running.requests.recv().await {
            let webhook = {
                // The lock is held only for this block: never across an await.
                let inspector = app.state::<Inspector>();
                let mut entries = inspector.entries.lock().unwrap();
                let webhook = Webhook::new(entries.next_id, &captured);
                entries.add(Entry::Caught(captured));
                webhook
            };
            let _ = app.emit("webhook", webhook);
        }
    });
    *state.forwarder.lock().unwrap() = Some(forwarder);
    Ok(url)
}

#[tauri::command]
fn stop_catcher(state: State<'_, Inspector>) {
    stop(&state);
}

fn stop(inspector: &Inspector) {
    if let Some(forwarder) = inspector.forwarder.lock().unwrap().take() {
        forwarder.abort();
    }
}

/// Forgets every webhook caught so far (loaded fixtures stay).
#[tauri::command]
fn clear(state: State<'_, Inspector>) {
    state.entries.lock().unwrap().remove_all(true);
}

/// A folder of fixtures, as the window sees it.
#[derive(Debug, Serialize)]
struct Folder {
    webhooks: Vec<Webhook>,
    /// Files that could not be read, as "name: reason".
    problems: Vec<String>,
}

/// Loads every fixture in `dir`, in place of any loaded before.
#[tauri::command]
fn open_fixtures(state: State<'_, Inspector>, dir: String) -> Result<Folder, String> {
    let (loaded, problems) = read_folder(Path::new(&dir))?;
    let mut entries = state.entries.lock().unwrap();
    entries.remove_all(false);
    let mut webhooks = Vec::new();
    for (fixture, webhook) in loaded {
        let id = entries.add(Entry::Loaded(fixture));
        webhooks.push(Webhook { id, ..webhook });
    }
    Ok(Folder { webhooks, problems })
}

/// Forgets the loaded fixtures (the files stay).
#[tauri::command]
fn close_fixtures(state: State<'_, Inspector>) {
    state.entries.lock().unwrap().remove_all(false);
}

type Loaded = (Fixture, Webhook);

/// Reads the `.toml` files in `dir`, sorted by name: the numbers `save_in`
/// gives them keep them in the order they were caught. A file that fails is
/// reported, not fatal; other kinds of file are skipped. Webhook ids are 0
/// here; the caller sets them.
fn read_folder(dir: &Path) -> Result<(Vec<Loaded>, Vec<String>), String> {
    let listing =
        std::fs::read_dir(dir).map_err(|e| format!("Can't open {}: {e}", dir.display()))?;
    let mut files: Vec<PathBuf> = listing
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.is_file() && path.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort();
    let mut loaded = Vec::new();
    let mut problems = Vec::new();
    for file in files {
        let result = Fixture::load(&file)
            .map_err(|e| one_line(&e.root_cause().to_string()))
            .and_then(|fixture| {
                let webhook = Webhook::from_fixture(0, &file, &fixture)?;
                Ok((fixture, webhook))
            });
        match result {
            Ok(pair) => loaded.push(pair),
            Err(e) => problems.push(format!("{}: {e}", file_name(&file))),
        }
    }
    Ok((loaded, problems))
}

/// Saves a webhook as a fixture file in `dir`; returns the file's path.
#[tauri::command]
fn save_fixture(state: State<'_, Inspector>, id: usize, dir: String) -> Result<String, String> {
    let fixture = state.entries.lock().unwrap().fixture(id)?;
    let path = fixture
        .save_in(Path::new(&dir))
        .map_err(|e| format!("{e:#}"))?;
    Ok(path.display().to_string())
}

/// Sends a caught webhook again, to `url`, optionally re-signed.
#[tauri::command]
async fn replay(
    state: State<'_, Inspector>,
    id: usize,
    url: String,
    sign: Option<Sign>,
) -> Result<ReplayResult, String> {
    let fixture = state.entries.lock().unwrap().fixture(id)?;
    send_replay(&state.client, &fixture, &url, sign.as_ref()).await
}

/// The replay itself, apart from Tauri so tests can run it. It goes through
/// the same `Fixture::request` as `hermetic replay`: same bytes either way.
async fn send_replay(
    client: &reqwest::Client,
    fixture: &Fixture,
    url: &str,
    sign: Option<&Sign>,
) -> Result<ReplayResult, String> {
    let url = url.trim();
    if url.is_empty() {
        return Err("Enter the URL to send it to.".to_string());
    }
    if sign.is_some_and(|s| s.secret.is_empty()) {
        return Err("Enter the signing secret, or choose not to sign.".to_string());
    }
    let request = fixture
        .request(client, url, sign.map(|s| (s.scheme, s.secret.as_str())))
        .map_err(|e| format!("{e:#}"))?
        .timeout(REPLAY_TIMEOUT);

    let started = Instant::now();
    let response = request.send().await.map_err(|e| with_causes(&e))?;
    let status = response.status();
    let headers = response
        .headers()
        .iter()
        .map(|(name, value)| {
            let value = String::from_utf8_lossy(value.as_bytes()).into_owned();
            (name.to_string(), value)
        })
        .collect();
    let body = response.bytes().await.map_err(|e| with_causes(&e))?;
    let ms = started.elapsed().as_millis() as u64;

    let shown = &body[..body.len().min(SHOWN_BODY)];
    Ok(ReplayResult {
        status: status.as_u16(),
        reason: status.canonical_reason().unwrap_or("").to_string(),
        ms,
        headers,
        // A cut can land inside a character: keep the text up to there.
        body_text: match std::str::from_utf8(shown) {
            Ok(text) => Some(text.to_string()),
            Err(e) if e.error_len().is_none() => {
                Some(String::from_utf8_lossy(&shown[..e.valid_up_to()]).into_owned())
            }
            Err(_) => None,
        },
        size: body.len(),
    })
}

/// "error sending request: Connection refused", not just the first part:
/// the useful reason is usually at the end of the chain.
fn with_causes(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if !text.contains(&cause_text) {
            text = format!("{text}: {cause_text}");
        }
        source = cause.source();
    }
    text
}

/// A test file as the window lists it before running: its tests' names.
#[derive(Debug, Serialize)]
struct TestFileInfo {
    path: String,
    name: String,
    tests: Vec<String>,
    /// Its environments' names.
    envs: Vec<String>,
}

/// Reads a test file, without running it.
#[tauri::command]
fn load_test_file(path: String, env: Option<String>) -> Result<TestFileInfo, String> {
    let (file, _) = load_tests(&path, env.as_deref())?;
    Ok(TestFileInfo {
        name: file_name(Path::new(&path)),
        tests: file.tests.iter().map(|test| test.name.clone()).collect(),
        envs: file.env.keys().cloned().collect(),
        path,
    })
}

/// Loads a test file and checks its variables are all set in environment
/// `env`, as `hermetic test` does before sending anything. Also returns
/// the values that replace its [vars] (the environment's).
fn load_tests(path: &str, env: Option<&str>) -> Result<(TestFile, Vars), String> {
    let file = TestFile::load_any(Path::new(path)).map_err(|e| one_line(&format!("{e:#}")))?;
    let overrides = file
        .overrides(env, &Vars::new())
        .and_then(|vars| file.check_variables(&vars).map(|()| vars))
        .map_err(|e| format!("{e:#}"))?;
    Ok((file, overrides))
}

/// One test's result, with the file it belongs to.
#[derive(Clone, Serialize)]
struct FileResult<'a> {
    path: &'a str,
    /// Which time through, counting from 1 (0 when it runs once).
    iteration: usize,
    #[serde(flatten)]
    result: &'a TestResult,
}

/// Runs a test file (or a collection's folder), sending each result to
/// the window as a "test-result" event as soon as it is known. Returns the
/// totals. As a suite: `iterations` times, or once per row of a `data`
/// file (CSV or JSON, its values as variables), stopping at the first
/// failure with `bail`.
#[tauri::command]
async fn run_test_file(
    app: AppHandle,
    path: String,
    env: Option<String>,
    developer: Option<bool>,
    bail: Option<bool>,
    iterations: Option<usize>,
    data: Option<String>,
) -> Result<Tally, String> {
    let rows = match data.as_deref().filter(|d| !d.is_empty()) {
        Some(d) => {
            hermetic::suite::load_data(Path::new(d)).map_err(|e| one_line(&format!("{e:#}")))?
        }
        None => Vec::new(),
    };
    let times = match (iterations.unwrap_or(0), rows.len()) {
        (0, 0) => 1,
        (0, r) => r,
        (n, _) => n,
    };
    let row = |i: usize| rows.get(i % rows.len().max(1)).cloned().unwrap_or_default();
    let mut file = TestFile::load_any(Path::new(&path)).map_err(|e| one_line(&format!("{e:#}")))?;
    file.overrides(env.as_deref(), &row(0))
        .and_then(|vars| file.check_variables(&vars))
        .map_err(|e| format!("{e:#}"))?;
    file.set_developer_mode(developer.unwrap_or(false));
    let client = test_client()?;
    let mut total = Tally::default();
    for i in 0..times {
        let overrides = file
            .overrides(env.as_deref(), &row(i))
            .map_err(|e| format!("{e:#}"))?;
        let iteration = if times > 1 { i + 1 } else { 0 };
        let (tally, stopped) = runner::run_file_inner(
            &client,
            &file,
            &overrides,
            bail.unwrap_or(false),
            |result| {
                // If the window has gone there is no one to tell: carry on.
                let _ = app.emit(
                    "test-result",
                    FileResult {
                        path: &path,
                        iteration,
                        result,
                    },
                );
                Ok(())
            },
        )
        .await
        .map_err(|e| one_line(&format!("{e:#}")))?;
        total.passed += tally.passed;
        total.failed += tally.failed;
        total.skipped += tally.skipped;
        if stopped {
            break;
        }
    }
    Ok(total)
}

fn test_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(TEST_TIMEOUT)
        .build()
        .map_err(|e| e.to_string())
}

/// A test file opened in the editor.
#[derive(Debug, Serialize)]
struct EditorFile {
    path: String,
    name: String,
    doc: EditDoc,
    /// Why `hermetic test` would not run it as it is, if it wouldn't.
    problem: Option<String>,
    /// The git branch of the repository the file is in, if it is in one.
    branch: Option<String>,
}

/// The current branch of the git repository holding `path`, read from
/// `.git/HEAD` (no git program needed): "main", or a short commit id when
/// no branch is checked out.
fn git_branch(path: &Path) -> Option<String> {
    let mut dir = path.parent();
    while let Some(d) = dir {
        let git = d.join(".git");
        // A worktree or submodule has a .git file pointing at the real one.
        let git_dir = if git.is_dir() {
            Some(git)
        } else if git.is_file() {
            std::fs::read_to_string(&git)
                .ok()
                .and_then(|t| t.strip_prefix("gitdir:").map(|p| d.join(p.trim())))
        } else {
            None
        };
        if let Some(git_dir) = git_dir {
            let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
            let head = head.trim();
            return Some(match head.strip_prefix("ref: refs/heads/") {
                Some(branch) => branch.to_string(),
                None => head.chars().take(7).collect(),
            });
        }
        dir = d.parent();
    }
    None
}

/// Opens a test file in the editor. It only has to be valid TOML: a file
/// with a mistake opens, with the mistake shown, so it can be fixed.
#[tauri::command]
fn open_editor(path: String) -> Result<EditorFile, String> {
    let text = std::fs::read_to_string(&path).map_err(|e| format!("could not read {path}: {e}"))?;
    let doc = edit::read(&text).map_err(|e| format!("{e:#}"))?;
    let problem = TestFile::load(Path::new(&path))
        .err()
        .map(|e| one_line(&format!("{e:#}")));
    Ok(EditorFile {
        name: file_name(Path::new(&path)),
        branch: git_branch(Path::new(&path)),
        path,
        doc,
        problem,
    })
}

/// The file's text with the editor's changes, checked: it must still be a
/// test file `hermetic test` can load.
fn edited(path: &str, doc: &EditDoc) -> Result<(String, TestFile), String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("could not read {path}: {e}")),
    };
    let new = edit::apply(&text, doc).map_err(|e| format!("{e:#}"))?;
    let dir = Path::new(path).parent().unwrap_or(Path::new(""));
    let file = TestFile::parse_in(&new, dir).map_err(|e| one_line(&format!("{e:#}")))?;
    Ok((new, file))
}

/// Saves the editor's changes into the file, keeping its comments and the
/// parts the editor doesn't show. Nothing is written if the result would
/// not load. Returns what (if anything) would stop it running, like a
/// variable that isn't set.
#[tauri::command]
fn save_editor(
    path: String,
    doc: EditDoc,
    allow_secrets: Option<bool>,
) -> Result<Option<String>, String> {
    let (text, file) = edited(&path, &doc)?;
    guard_secrets(Path::new(&path), &text, allow_secrets)?;
    // Write a new file and rename it over the old one, so a crash can't
    // leave half a file.
    let tmp = PathBuf::from(format!("{path}.hermetic-tmp"));
    std::fs::write(&tmp, text)
        .and_then(|()| std::fs::rename(&tmp, &path))
        .map_err(|e| format!("could not save {path}: {e}"))?;
    Ok(file
        .check_variables(&Vars::new())
        .err()
        .map(|e| format!("{e:#}")))
}

/// Makes a new test file with a starting point: a base URL, a local
/// environment and one request.
#[tauri::command]
fn new_test_file(path: String) -> Result<EditorFile, String> {
    if Path::new(&path).exists() {
        return open_editor(path);
    }
    let row = |name: &str, value: &str| edit::Row {
        name: name.into(),
        value: value.into(),
        json: false,
    };
    let doc = EditDoc {
        vars: vec![row("base_url", "https://api.example.com")],
        envs: vec![edit::EditEnv {
            name: "local".into(),
            vars: vec![row("base_url", "http://localhost:3000")],
        }],
        tests: vec![EditTest {
            name: "health check".into(),
            url: "/health".into(),
            status: "200".into(),
            ..EditTest::default()
        }],
    };
    let text = edit::apply("", &doc).map_err(|e| format!("{e:#}"))?;
    let text = format!(
        "# Hermetic test file: run it with `hermetic test {}`\n\n{text}",
        file_name(Path::new(&path))
    );
    std::fs::write(&path, text).map_err(|e| format!("could not create {path}: {e}"))?;
    open_editor(path)
}

/// One request from the editor (unsaved changes included), with its
/// variables filled in: the file's [vars], the environment's, then values
/// saved by earlier requests in this session.
fn editor_request(
    path: &str,
    doc: &EditDoc,
    index: usize,
    env: Option<&str>,
    saved: &Vars,
) -> Result<(hermetic::testfile::TestCase, Vars), String> {
    let (_, file) = edited(path, doc)?;
    let mut vars = file.vars.clone();
    vars.extend(file.overrides(env, saved).map_err(|e| format!("{e:#}"))?);
    let case = file
        .tests
        .get(index)
        .cloned()
        .ok_or("that request is not in the file")?;
    Ok((case, vars))
}

/// Sends one request from the editor and checks the response.
#[tauri::command]
async fn send_request(
    path: String,
    doc: EditDoc,
    index: usize,
    env: Option<String>,
    saved: Vars,
) -> Result<Exchange, String> {
    let (case, vars) = editor_request(&path, &doc, index, env.as_deref(), &saved)?;
    runner::send_one(&test_client()?, &case, &vars)
        .await
        .map_err(|e| {
            let text = format!("{e:#}");
            // reqwest's errors say the most at the end of their chain.
            match e.downcast_ref::<reqwest::Error>() {
                Some(re) => with_causes(re),
                None => text,
            }
        })
}

/// One request from the editor as a curl command, variables filled in.
#[tauri::command]
fn copy_as_curl(
    path: String,
    doc: EditDoc,
    index: usize,
    env: Option<String>,
    saved: Vars,
) -> Result<String, String> {
    let (case, vars) = editor_request(&path, &doc, index, env.as_deref(), &saved)?;
    let prepared = case
        .render(&vars)
        .and_then(|case| runner::prepare(&case))
        .map_err(|e| format!("{e:#}"))?;
    Ok(hermetic::curl::to_curl(&prepared))
}

/// A new request from a pasted curl command.
#[tauri::command]
fn import_curl(command: String) -> Result<EditTest, String> {
    let curl = hermetic::curl::parse(&command).map_err(|e| format!("{e:#}"))?;
    let path = reqwest::Url::parse(&curl.url)
        .map(|u| u.path().to_string())
        .unwrap_or_default();
    Ok(edit::test_from_curl(
        &format!("{} {path}", curl.method),
        &curl,
    ))
}

/// A Bruno collection opened in the app.
#[derive(Debug, Serialize)]
struct Collection {
    root: PathBuf,
    tree: Node,
    branch: Option<String>,
    /// Environment name -> its variable names.
    envs: BTreeMap<String, Vec<String>>,
    /// Variables every request has: the collection's and the `.env` file's.
    vars: Vec<String>,
    /// What can't run yet.
    notes: Vec<String>,
    /// OpenCollection YAML rather than .bru files.
    yaml: bool,
    /// A folder of `.http` files rather than a Bruno collection.
    http: bool,
    /// A Hermetic collection of `.toml` test files (with `hermetic.toml`).
    toml: bool,
}

/// Opens a Hermetic collection: the folder with `hermetic.toml`.
fn open_toml_collection(root: PathBuf) -> Result<Collection, String> {
    let tree = toml_collection::tree(&root).map_err(|e| one_line(&format!("{e:#}")))?;
    let settings = toml_collection::Settings::read(&root.join(toml_collection::MARKER))
        .map_err(|e| one_line(&format!("{e:#}")))?;
    let (mut vars, mut envs, notes): (Vec<String>, BTreeMap<String, Vec<String>>, Vec<String>) =
        match toml_collection::load_dir(&root) {
            Ok(file) => (
                file.vars.keys().cloned().collect(),
                file.env
                    .iter()
                    .map(|(name, vars)| (name.clone(), vars.keys().cloned().collect()))
                    .collect(),
                file.notes,
            ),
            Err(_) => (Vec::new(), BTreeMap::new(), Vec::new()),
        };
    // The collection's own, even with no test files yet.
    vars.extend(settings.vars.keys().cloned());
    for (name, values) in &settings.env {
        envs.entry(name.clone())
            .or_default()
            .extend(values.keys().cloned());
    }
    Ok(Collection {
        branch: git_branch(&root.join(toml_collection::MARKER)),
        yaml: false,
        http: false,
        toml: true,
        root,
        tree,
        envs,
        vars,
        notes,
    })
}

/// Opens a folder of `.http` files (or the folder of one) as a collection.
fn open_http_collection(path: &Path) -> Result<Collection, String> {
    let root = if path.is_file() {
        path.parent().unwrap_or(Path::new(".")).to_path_buf()
    } else {
        path.to_path_buf()
    };
    let tree = http_file::tree(&root).map_err(|e| one_line(&format!("{e:#}")))?;
    let (vars, envs, notes) = match http_file::load_dir(&root) {
        Ok(file) => (
            file.vars.keys().cloned().collect(),
            file.env
                .iter()
                .map(|(name, vars)| (name.clone(), vars.keys().cloned().collect()))
                .collect(),
            file.notes,
        ),
        Err(e) => (
            Vec::new(),
            BTreeMap::new(),
            vec![one_line(&format!("{e:#}"))],
        ),
    };
    Ok(Collection {
        branch: git_branch(&root.join(".")),
        yaml: false,
        http: true,
        toml: false,
        root,
        tree,
        envs,
        vars,
        notes,
    })
}

/// A collection made by an import.
#[derive(Serialize)]
struct ImportedCollection {
    root: String,
    requests: usize,
    notes: Vec<String>,
}

/// Imports a Postman collection or an OpenAPI file as a new Bruno
/// collection in a folder of its own inside `parent`.
#[tauri::command]
fn import_collection(file: String, parent: String) -> Result<ImportedCollection, String> {
    let made = hermetic::import::import_file(Path::new(&file), Path::new(&parent))
        .map_err(|e| format!("{e:#}"))?;
    Ok(ImportedCollection {
        root: made.root.to_string_lossy().into_owned(),
        requests: made.written.requests,
        notes: made.notes,
    })
}

/// Opens the Bruno collection holding `path` (its folder, or any folder
/// or file in it).
#[tauri::command]
fn open_collection(path: String) -> Result<Collection, String> {
    let Some(root) = bruno::find_root(Path::new(&path)) else {
        let p = Path::new(&path);
        if let Some(root) = toml_collection::find_root(p) {
            return open_toml_collection(root);
        }
        if http_file::is_http(p) || http_file::is_http_folder(p) {
            return open_http_collection(p);
        }
        return Err(format!(
            "{path} is not a collection: there's no bruno.json, opencollection.yml or hermetic.toml in it or above it, and no .http files in it"
        ));
    };
    let tree = bruno::tree(&root).map_err(|e| one_line(&format!("{e:#}")))?;
    // Loading checks every file; a collection with a broken file still
    // opens, with the problem as a note.
    let (vars, envs, notes) = match bruno::load(&root) {
        Ok(file) => (
            file.vars.keys().cloned().collect(),
            file.env
                .iter()
                .map(|(name, vars)| (name.clone(), vars.keys().cloned().collect()))
                .collect(),
            file.notes,
        ),
        Err(e) => (
            Vec::new(),
            BTreeMap::new(),
            vec![one_line(&format!("{e:#}"))],
        ),
    };
    Ok(Collection {
        branch: git_branch(&root.join(bruno::MARKER)),
        yaml: bruno::is_yaml_collection(&root),
        http: false,
        toml: false,
        root,
        tree,
        envs,
        vars,
        notes,
    })
}

/// A Bruno request opened in the editor.
#[derive(Debug, Serialize)]
struct BruOpened {
    request: BruRequest,
    /// What Hermetic can't run yet in this request.
    notes: Vec<String>,
    /// More names it can use: a `.http` file's variables, and
    /// `name.response` for each named request (for its response values).
    known: Vec<String>,
}

/// One request of a `.http` file: the file's text, the file and its index.
fn http_request(path: &str) -> Result<Option<(String, PathBuf, usize)>, String> {
    let Some((file, index)) = http_file::split_request_path(path) else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(&file)
        .map_err(|e| format!("could not read {}: {e}", file.display()))?;
    Ok(Some((text, file, index)))
}

/// One test of a `.toml` file: the file's text, the file and its index.
fn toml_test(path: &str) -> Result<Option<(String, PathBuf, usize)>, String> {
    let Some((file, index)) = toml_collection::split_test_path(path) else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(&file)
        .map_err(|e| format!("could not read {}: {e}", file.display()))?;
    Ok(Some((text, file, index)))
}

/// The test file's text with the editor's version of test `index` in it.
fn toml_with(text: &str, index: usize, request: &BruRequest) -> Result<String, String> {
    let mut doc = edit::read(text).map_err(|e| one_line(&format!("{e:#}")))?;
    let test = doc
        .tests
        .get_mut(index)
        .ok_or("that test isn't in the file any more: open the collection again")?;
    *test = toml_bru::write(test, request).map_err(|e| one_line(&format!("{e:#}")))?;
    edit::apply(text, &doc).map_err(|e| one_line(&format!("{e:#}")))
}

#[tauri::command]
fn open_bru(path: String) -> Result<BruOpened, String> {
    if let Some((text, _, index)) = toml_test(&path)? {
        let doc = edit::read(&text).map_err(|e| one_line(&format!("{e:#}")))?;
        let test = doc
            .tests
            .get(index)
            .ok_or("that test isn't in the file any more: open the collection again")?;
        return Ok(BruOpened {
            request: toml_bru::read(test),
            notes: test
                .other
                .iter()
                .map(|key| format!("its {key} is kept as it is: edit it on the Tests screen"))
                .collect(),
            known: doc.vars.iter().map(|r| r.name.clone()).collect(),
        });
    }
    if let Some((text, file, index)) = http_request(&path)? {
        let parsed = http_file::HttpFile::parse(&text);
        let request = parsed
            .requests
            .get(index)
            .ok_or("that request isn't in the file any more: open the folder again")?;
        let notes = http_file::load_text(&file, &text)
            .map(|f| {
                f.tests
                    .get(index)
                    .map(|t| t.notes.clone())
                    .unwrap_or_default()
            })
            .unwrap_or_else(|e| vec![one_line(&format!("{e:#}"))]);
        let known = parsed
            .vars
            .iter()
            .map(|(name, _)| name.clone())
            .chain(
                parsed
                    .requests
                    .iter()
                    .filter_map(|r| r.name.as_ref().map(|n| format!("{n}.response"))),
            )
            .collect();
        return Ok(BruOpened {
            request: http_edit::read(request),
            notes,
            known,
        });
    }
    let file = bruno::read(Path::new(&path)).map_err(|e| one_line(&format!("{e:#}")))?;
    let stem = Path::new(&path)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy();
    let notes = bruno::load(Path::new(&path))
        .map(|f| {
            f.tests
                .into_iter()
                .flat_map(|t| t.notes)
                .chain(f.notes)
                .collect()
        })
        .unwrap_or_else(|e| vec![one_line(&format!("{e:#}"))]);
    Ok(BruOpened {
        request: BruRequest::read(&file, &stem),
        notes,
        known: Vec::new(),
    })
}

/// The `.bru` file with the editor's request put into it.
fn bru_with(path: &str, request: &BruRequest) -> Result<(String, BruFile), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("could not read {path}: {e}"))?;
    // A .yml request is read as the .bru it stands for.
    let mut file = bruno::read(Path::new(path)).map_err(|e| one_line(&format!("{e:#}")))?;
    request.apply(&mut file);
    Ok((text, file))
}

fn is_bru(path: &str) -> bool {
    Path::new(path).extension().is_some_and(|e| e == "bru")
}

/// Saves a request into its `.bru` file, changing only what changed.
#[tauri::command]
fn save_bru(path: String, request: BruRequest, allow_secrets: Option<bool>) -> Result<(), String> {
    let write_atomically = |path: &Path, text: &str| {
        guard_secrets(path, text, allow_secrets)?;
        write_atomically(path, text)
    };
    if let Some((text, file, index)) = toml_test(&path)? {
        let new = toml_with(&text, index, &request)?;
        if new != text {
            write_atomically(&file, &new)?;
        }
        return Ok(());
    }
    if let Some((text, file, index)) = http_request(&path)? {
        // One request of a .http file: only its changed parts are rewritten.
        let saved =
            http_edit::apply(&text, index, &request).map_err(|e| one_line(&format!("{e:#}")))?;
        if let Some(new) = saved {
            write_atomically(&file, &new)?;
        }
        return Ok(());
    }
    if !is_bru(&path) {
        // OpenCollection YAML: only the parts that changed are rewritten.
        let text =
            std::fs::read_to_string(&path).map_err(|e| format!("could not read {path}: {e}"))?;
        let saved =
            opencollection::apply(&text, &request).map_err(|e| one_line(&format!("{e:#}")))?;
        if let Some(new) = saved {
            write_atomically(Path::new(&path), &new)?;
        }
        return Ok(());
    }
    let (old, file) = bru_with(&path, &request)?;
    let new = file.to_bru();
    if new != old {
        write_atomically(Path::new(&path), &new)?;
    }
    Ok(())
}

/// Stops a save that would write a secret (a password, token or key) into
/// a file git commits, unless the person has said to: the error starts
/// `secrets:` and lists what was found (never the values), for the page
/// to ask. Only what the save adds counts, and never in `.env` files.
fn guard_secrets(path: &Path, new: &str, allow: Option<bool>) -> Result<(), String> {
    if allow == Some(true) || hermetic::secrets::holds_secrets(path) {
        return Ok(());
    }
    let old = std::fs::read_to_string(path).unwrap_or_default();
    let found = hermetic::secrets::added(&old, new);
    if found.is_empty() || !hermetic::secrets::committed(path) {
        return Ok(());
    }
    let list = serde_json::to_string(&found).map_err(|e| e.to_string())?;
    Err(format!("secrets:{list}"))
}

/// Writes a file whole or not at all: a temporary file, then a rename.
fn write_atomically(path: &Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension("hermetic-tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("could not write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("could not save {}: {e}", path.display()))
}

/// The edited (maybe unsaved) request, ready to send, and its variables.
fn bru_request(
    path: &str,
    request: &BruRequest,
    env: Option<&str>,
    saved: &Vars,
) -> Result<(hermetic::testfile::TestCase, Vars), String> {
    if let Some((text, file, index)) = toml_test(path)? {
        let edited = toml_with(&text, index, request)?;
        let dir = file.parent().unwrap_or(Path::new("."));
        let mut loaded =
            TestFile::parse_in(&edited, dir).map_err(|e| one_line(&format!("{e:#}")))?;
        toml_collection::inherit(&mut loaded, &file).map_err(|e| one_line(&format!("{e:#}")))?;
        let mut vars = loaded.vars.clone();
        vars.extend(loaded.overrides(env, saved).map_err(|e| format!("{e:#}"))?);
        let case = loaded
            .tests
            .into_iter()
            .nth(index)
            .ok_or("that test isn't in the file any more")?;
        return Ok((case, vars));
    }
    if let Some((text, file, index)) = http_request(path)? {
        let edited = http_edit::apply(&text, index, request)
            .map_err(|e| one_line(&format!("{e:#}")))?
            .unwrap_or(text);
        let loaded =
            http_file::load_text(&file, &edited).map_err(|e| one_line(&format!("{e:#}")))?;
        let mut vars = loaded.vars.clone();
        vars.extend(loaded.overrides(env, saved).map_err(|e| format!("{e:#}"))?);
        let case = loaded
            .tests
            .into_iter()
            .nth(index)
            .ok_or("that request isn't in the file any more")?;
        return Ok((case, vars));
    }
    let (_, file) = bru_with(path, request)?;
    let loaded =
        bruno::load_edited(Path::new(path), &file).map_err(|e| one_line(&format!("{e:#}")))?;
    let mut vars = loaded.vars.clone();
    vars.extend(loaded.overrides(env, saved).map_err(|e| format!("{e:#}"))?);
    let case = loaded
        .tests
        .into_iter()
        .next()
        .ok_or("Hermetic can't send this kind of request yet")?;
    Ok((case, vars))
}

#[tauri::command]
async fn send_bru(
    path: String,
    request: BruRequest,
    env: Option<String>,
    saved: Vars,
    developer: Option<bool>,
) -> Result<Exchange, String> {
    let (mut case, vars) = bru_request(&path, &request, env.as_deref(), &saved)?;
    case.developer = developer.unwrap_or(false);
    runner::send_one(&test_client()?, &case, &vars)
        .await
        .map_err(|e| match e.downcast_ref::<reqwest::Error>() {
            Some(re) => with_causes(re),
            None => format!("{e:#}"),
        })
}

#[tauri::command]
fn curl_bru(
    path: String,
    request: BruRequest,
    env: Option<String>,
    saved: Vars,
) -> Result<String, String> {
    let (case, vars) = bru_request(&path, &request, env.as_deref(), &saved)?;
    let prepared = case
        .render(&vars)
        .and_then(|case| runner::prepare(&case))
        .map_err(|e| format!("{e:#}"))?;
    Ok(hermetic::curl::to_curl(&prepared))
}

/// Makes a new request in a collection folder, as Bruno does: a file named
/// after it, next in the folder's order. Returns its path.
#[tauri::command]
fn new_bru(dir: String, name: String) -> Result<String, String> {
    if bruno::find_root(Path::new(&dir)).is_none()
        && toml_collection::find_root(Path::new(&dir)).is_some()
    {
        return new_toml(&dir, &name);
    }
    if bruno::find_root(Path::new(&dir)).is_none() {
        return new_http(&dir, &name);
    }
    // A request in the collection's own format.
    let yaml = bruno::find_root(Path::new(&dir)).is_some_and(|r| bruno::is_yaml_collection(&r));
    let ext = if yaml { "yml" } else { "bru" };
    let name = name.trim();
    if name.is_empty() {
        return Err("give the request a name".into());
    }
    // A file name can't hold these on every system.
    let stem: String = name
        .chars()
        .map(|c| {
            if "<>:\"/\\|?*".contains(c) || c.is_control() {
                '-'
            } else {
                c
            }
        })
        .collect();
    let dir = Path::new(&dir);
    let mut path = dir.join(format!("{stem}.{ext}"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stem} {n}.{ext}"));
        n += 1;
    }
    let seq = bruno::next_seq(dir);
    let text = if yaml {
        opencollection::new_request(name, seq)
    } else {
        BruRequest::new_file(name, seq).to_bru()
    };
    std::fs::write(&path, text).map_err(|e| format!("could not create {}: {e}", path.display()))?;
    Ok(path.to_string_lossy().into_owned())
}

/// A collection's or folder's shared settings, for the settings panel.
#[derive(Serialize)]
struct SettingsOpened {
    /// The file they're in (or will be written to).
    file: String,
    /// The collection's own settings, rather than a folder's.
    top: bool,
    /// bru, yaml or toml.
    format: &'static str,
    settings: settings_edit::FolderSettings,
}

fn settings_place(dir: &str) -> Result<settings_edit::Place, String> {
    // A .toml or .http file is shown as a folder of its tests: its settings
    // are the folder's it's in.
    let path = Path::new(dir);
    let dir = if path.is_file() {
        path.parent().unwrap_or(path)
    } else {
        path
    };
    settings_edit::place(dir).ok_or_else(|| "only collections have settings".to_string())
}

#[tauri::command]
fn folder_settings(dir: String) -> Result<SettingsOpened, String> {
    let place = settings_place(&dir)?;
    let settings = settings_edit::read(&place).map_err(|e| one_line(&format!("{e:#}")))?;
    Ok(SettingsOpened {
        file: place.file.display().to_string(),
        top: place.top,
        format: match place.format {
            settings_edit::Format::Bru => "bru",
            settings_edit::Format::Yaml => "yaml",
            settings_edit::Format::Toml => "toml",
        },
        settings,
    })
}

#[tauri::command]
fn save_folder_settings(
    dir: String,
    settings: settings_edit::FolderSettings,
    allow_secrets: Option<bool>,
) -> Result<(), String> {
    let place = settings_place(&dir)?;
    let text = std::fs::read_to_string(&place.file).unwrap_or_default();
    let new =
        settings_edit::apply(&place, &text, &settings).map_err(|e| one_line(&format!("{e:#}")))?;
    if let Some(new) = new {
        guard_secrets(&place.file, &new, allow_secrets)?;
        write_atomically(&place.file, &new)?;
    }
    Ok(())
}

/// A new test in a Hermetic collection: added to the end of a test file,
/// or (in a folder) a new file holding it. Returns its path.
fn new_toml(dir: &str, name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("give the test a name".into());
    }
    let target = Path::new(dir);
    let file = if target.extension().is_some_and(|e| e == "toml") {
        target.to_path_buf()
    } else {
        let stem: String = name
            .chars()
            .map(|c| {
                if "<>:\"/\\|?*".contains(c) || c.is_control() {
                    '-'
                } else {
                    c
                }
            })
            .collect();
        let mut path = target.join(format!("{stem}.toml"));
        let mut n = 2;
        while path.exists() {
            path = target.join(format!("{stem} {n}.toml"));
            n += 1;
        }
        path
    };
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let mut doc = edit::read(&text).map_err(|e| one_line(&format!("{e:#}")))?;
    doc.tests.push(edit::EditTest {
        name: name.to_string(),
        url: "/".into(),
        ..Default::default()
    });
    let new = edit::apply(&text, &doc).map_err(|e| one_line(&format!("{e:#}")))?;
    write_atomically(&file, &new)?;
    Ok(toml_collection::test_path(&file, doc.tests.len() - 1))
}

/// A new request in a folder of `.http` files: added to the end of the
/// file, or (in a folder) a new file holding it. Returns its path.
fn new_http(dir: &str, name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("give the request a name".into());
    }
    let target = Path::new(dir);
    let file = if http_file::is_http(target) {
        target.to_path_buf()
    } else {
        let stem: String = name
            .chars()
            .map(|c| {
                if "<>:\"/\\|?*".contains(c) || c.is_control() {
                    '-'
                } else {
                    c
                }
            })
            .collect();
        let mut path = target.join(format!("{stem}.http"));
        let mut n = 2;
        while path.exists() {
            path = target.join(format!("{stem} {n}.http"));
            n += 1;
        }
        path
    };
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let new = http_edit::append_request(&text, name);
    write_atomically(&file, &new)?;
    let count = http_file::HttpFile::parse(&new).requests.len();
    Ok(http_file::request_path(&file, count - 1))
}

/// A file open in the editor screen.
#[derive(Debug, Serialize, PartialEq)]
struct TextFile {
    path: String,
    text: String,
    /// It had Windows line endings (CRLF): saved the same way.
    crlf: bool,
    /// It began with a UTF-8 byte-order mark: saved with one.
    bom: bool,
}

/// The biggest file the editor opens.
const TEXT_LIMIT: u64 = 20 * 1024 * 1024;

/// Reads a file for the editor screen: UTF-8 text, line endings made
/// `\n` (and remembered).
#[tauri::command]
fn read_text(path: String) -> Result<TextFile, String> {
    let size = std::fs::metadata(&path)
        .map_err(|e| format!("could not open {path}: {e}"))?
        .len();
    if size > TEXT_LIMIT {
        return Err(format!(
            "{path} is {} MB: the editor opens files up to 20 MB",
            size / 1024 / 1024
        ));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("could not read {path}: {e}"))?;
    let (bom, bytes) = match bytes.strip_prefix(b"\xEF\xBB\xBF") {
        Some(rest) => (true, rest.to_vec()),
        None => (false, bytes),
    };
    if bytes.contains(&0) {
        return Err(format!("{path} isn't a text file"));
    }
    let text = String::from_utf8(bytes).map_err(|_| format!("{path} isn't UTF-8 text"))?;
    let crlf = text.contains("\r\n");
    let text = if crlf {
        text.replace("\r\n", "\n")
    } else {
        text
    };
    Ok(TextFile {
        path,
        text,
        crlf,
        bom,
    })
}

/// Saves a file from the editor screen, with the line endings and
/// byte-order mark it had.
#[tauri::command]
fn write_text(
    path: String,
    text: String,
    crlf: bool,
    bom: bool,
    allow_secrets: Option<bool>,
) -> Result<(), String> {
    let mut out = String::with_capacity(text.len() + 3);
    if bom {
        out.push('\u{FEFF}');
    }
    if crlf {
        out.push_str(&text.replace("\r\n", "\n").replace('\n', "\r\n"));
    } else {
        out.push_str(&text);
    }
    let path = PathBuf::from(path);
    if path.is_dir() {
        return Err(format!("{} is a folder", path.display()));
    }
    guard_secrets(&path, &out, allow_secrets)?;
    write_atomically(&path, &out)
}

/// Runs a git action off the page's thread: git can take a while.
async fn git_task<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| e.to_string())?
}

/// An engine error as the page shows it.
fn said(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

/// The branch and changed files of the repository `path` is in.
#[tauri::command]
async fn git_status(path: String) -> Result<hermetic::git::Status, String> {
    git_task(move || hermetic::git::status(Path::new(&path)).map_err(said)).await
}

/// How one file differs from the last commit.
#[tauri::command]
async fn git_diff(root: String, path: String) -> Result<String, String> {
    git_task(move || hermetic::git::diff(Path::new(&root), &path).map_err(said)).await
}

/// What a commit of these files would put into the history that looks
/// like a secret: values written out, and `.env` files themselves.
fn secrets_in(root: &Path, paths: &[String]) -> Vec<serde_json::Value> {
    let mut found = Vec::new();
    for path in paths {
        let file = root.join(path);
        if !file.is_file() {
            continue;
        }
        if hermetic::secrets::holds_secrets(&file) {
            found.push(serde_json::json!({
                "file": path, "line": 0, "what": "a file of secrets, which git should ignore",
            }));
        }
        for (_, f) in hermetic::secrets::scan_tree(&file) {
            found.push(serde_json::json!({ "file": path, "line": f.line, "what": f.what }));
        }
    }
    found
}

/// Commits the files named. Asks first (an error starting "secrets:")
/// when one of them has a secret written out, unless told to go on.
#[tauri::command]
async fn git_commit(
    root: String,
    paths: Vec<String>,
    message: String,
    allow_secrets: Option<bool>,
) -> Result<String, String> {
    git_task(move || {
        let root = Path::new(&root);
        if allow_secrets != Some(true) {
            let found = secrets_in(root, &paths);
            if !found.is_empty() {
                return Err(format!("secrets:{}", serde_json::Value::from(found)));
            }
        }
        hermetic::git::commit(root, &paths, &message).map_err(said)
    })
    .await
}

#[tauri::command]
async fn git_pull(root: String) -> Result<String, String> {
    git_task(move || hermetic::git::pull(Path::new(&root)).map_err(said)).await
}

#[tauri::command]
async fn git_push(root: String) -> Result<String, String> {
    git_task(move || hermetic::git::push(Path::new(&root)).map_err(said)).await
}

/// Part of a JSON response, laid out: `query` is a JSONPath, a JSON
/// Pointer or a Bruno query (see `hermetic::query`).
#[tauri::command]
fn filter_json(body: String, query: String) -> Result<String, String> {
    let value = hermetic::query::filter(&body, &query).map_err(|e| one_line(&format!("{e:#}")))?;
    serde_json::to_string_pretty(&value).map_err(|e| e.to_string())
}

/// The page says whether the editor has unsaved files.
#[tauri::command]
fn set_unsaved(unsaved: bool, state: tauri::State<menu::Unsaved>) {
    state.set(unsaved);
}

/// Quits, once the page has asked about unsaved files.
#[tauri::command]
fn quit(app: tauri::AppHandle) {
    app.exit(0);
}

/// Opens one of the Help menu's pages in the browser (the About box's
/// links use it).
#[tauri::command]
fn open_help(app: tauri::AppHandle, id: String) -> Result<(), String> {
    menu::open_link(&app, &id)
}

/// The handbook's pages, in reading order (the Help screen's list).
#[tauri::command]
fn manual_contents() -> Vec<hermetic::manual::Entry> {
    hermetic::manual::contents()
}

/// One page of the handbook, as HTML.
#[tauri::command]
fn manual_page(id: String) -> Result<hermetic::manual::Page, String> {
    hermetic::manual::page(&id).ok_or_else(|| format!("no such page: {id}"))
}

/// Lines of the handbook with every word of `query`.
#[tauri::command]
fn manual_search(query: String) -> Vec<hermetic::manual::Hit> {
    hermetic::manual::search(&query, 60)
}

/// Opens a web address from a handbook page in the browser. Only an
/// address the handbook itself links to: the page can't ask for another.
#[tauri::command]
fn manual_open(app: tauri::AppHandle, url: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    if !hermetic::manual::external_links().contains(&url) {
        return Err(format!("not a link of the handbook: {url}"));
    }
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| e.to_string())
}

/// Opens a handbook page's online copy (the newest version) in the
/// browser, for a reader who chooses that over the built-in one.
#[tauri::command]
fn manual_online(app: tauri::AppHandle, id: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let url = hermetic::manual::online(&id).ok_or_else(|| format!("no such page: {id}"))?;
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| e.to_string())
}

/// The diagrams last drawn, kept so that saving them writes what is on
/// the screen and doesn't run the tests (and send their requests) again.
#[derive(Default)]
struct Drawn(Mutex<Option<hermetic::uml::Diagrams>>);

/// The diagrams of an API, for the window to show.
#[derive(Debug, Serialize)]
struct ApiDiagrams {
    /// The collection's name.
    title: String,
    /// How the run went, like "4 passed, 1 failed".
    summary: String,
    pictures: Vec<Picture>,
}

/// One diagram: its name, its picture, and the same as Mermaid text.
#[derive(Debug, Serialize)]
struct Picture {
    name: String,
    svg: String,
    mermaid: String,
}

/// Runs the tests of a file or a collection's folder and draws what they
/// saw (see `hermetic::uml`).
async fn draw_diagrams(
    path: &str,
    env: Option<&str>,
    developer: bool,
) -> Result<(hermetic::uml::Diagrams, Tally), String> {
    let file = TestFile::load_any(Path::new(path)).map_err(|e| one_line(&format!("{e:#}")))?;
    // An environment picked for another collection means nothing here.
    let env = env.filter(|_| !file.env.is_empty());
    let run = runner::run_files_seeing(
        &[PathBuf::from(path)],
        runner::RunOptions {
            env,
            developer,
            timeout: TEST_TIMEOUT,
            ..Default::default()
        },
    )
    .await
    .map_err(|e| one_line(&format!("{e:#}")))?;
    let title = hermetic::openapi::title_for(Path::new(path));
    let diagrams = hermetic::uml::build(&title, Some(&run), &[]);
    if diagrams.is_empty() {
        return Err(
            "No request got a response, so there is nothing to draw. Is the API running?"
                .to_string(),
        );
    }
    Ok((diagrams, run.tally))
}

/// Runs a test file or a collection's folder and hands back diagrams of
/// the API it calls: a sequence diagram, the data model and an overview.
#[tauri::command]
async fn api_diagrams(
    state: State<'_, Drawn>,
    path: String,
    env: Option<String>,
    developer: Option<bool>,
) -> Result<ApiDiagrams, String> {
    let (diagrams, tally) =
        draw_diagrams(&path, env.as_deref(), developer.unwrap_or(false)).await?;
    let shown = shown_diagrams(&diagrams, &tally);
    // Locked only now, after the `await`: a lock must not be held while
    // the task waits, or another command could wait on it for ever.
    *state.0.lock().map_err(|e| e.to_string())? = Some(diagrams);
    Ok(shown)
}

fn shown_diagrams(diagrams: &hermetic::uml::Diagrams, tally: &Tally) -> ApiDiagrams {
    use hermetic::uml::{mermaid, svg};
    let mut summary = format!("{} passed", tally.passed);
    if tally.failed > 0 {
        summary.push_str(&format!(", {} failed", tally.failed));
    }
    if tally.skipped > 0 {
        summary.push_str(&format!(", {} skipped", tally.skipped));
    }
    let pictures = diagrams
        .scenes()
        .iter()
        .map(|(file, scene)| Picture {
            name: scene.name.to_string(),
            svg: svg::render(scene),
            mermaid: match *file {
                "sequence" => mermaid::sequence(diagrams),
                "classes" => mermaid::classes(diagrams),
                _ => mermaid::components(diagrams),
            },
        })
        .collect();
    ApiDiagrams {
        title: diagrams.title.clone(),
        summary,
        pictures,
    }
}

/// Writes the diagrams last drawn into a folder, in every format, and
/// says which files.
#[tauri::command]
fn save_api_diagrams(state: State<'_, Drawn>, dir: String) -> Result<Vec<String>, String> {
    let drawn = state.0.lock().map_err(|e| e.to_string())?;
    let diagrams = drawn.as_ref().ok_or("There are no diagrams to save yet.")?;
    save_diagrams(diagrams, &dir)
}

fn save_diagrams(diagrams: &hermetic::uml::Diagrams, dir: &str) -> Result<Vec<String>, String> {
    let files = diagrams
        .write(Path::new(dir), &hermetic::uml::Format::ALL)
        .map_err(|e| one_line(&format!("{e:#}")))?;
    Ok(files
        .iter()
        .filter_map(|f| f.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect())
}

/// Writes the whole handbook as one HTML file.
#[tauri::command]
fn manual_save(path: String) -> Result<(), String> {
    std::fs::write(&path, hermetic::manual::single_file())
        .map_err(|e| format!("could not write {path}: {e}"))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(Inspector::default())
        .manage(menu::Zoom::default())
        .manage(menu::Unsaved::default())
        .manage(Drawn::default())
        .on_window_event(|window, event| {
            // Closing the window with unsaved files: the page asks first.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event
                && window.state::<menu::Unsaved>().get()
            {
                api.prevent_close();
                let _ = window.emit("menu", "file:quit");
            }
        })
        .menu(menu::build)
        .on_menu_event(menu::on_event)
        .invoke_handler(tauri::generate_handler![
            start_catcher,
            stop_catcher,
            clear,
            save_fixture,
            open_fixtures,
            close_fixtures,
            replay,
            load_test_file,
            run_test_file,
            open_editor,
            save_editor,
            new_test_file,
            send_request,
            copy_as_curl,
            import_curl,
            filter_json,
            git_status,
            git_diff,
            git_commit,
            git_pull,
            git_push,
            open_collection,
            import_collection,
            open_bru,
            save_bru,
            send_bru,
            curl_bru,
            new_bru,
            folder_settings,
            save_folder_settings,
            open_help,
            manual_contents,
            manual_page,
            manual_search,
            manual_open,
            manual_save,
            manual_online,
            api_diagrams,
            save_api_diagrams,
            read_text,
            write_text,
            set_unsaved,
            quit
        ])
        .run(tauri::generate_context!())
        .expect("error while running Hermetic");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn saving_asks_before_writing_a_secret() {
        let dir = std::env::temp_dir().join(format!("hermetic-guard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        let file = dir.join("login.bru");
        std::fs::write(
            &file,
            "auth:basic {\n  username: ada\n  password: {{pw}}\n}\n",
        )
        .unwrap();
        let path = file.to_string_lossy().into_owned();
        let secret = "auth:basic {\n  username: ada\n  password: hunter22\n}\n";
        // Refused, naming the field and line but never the value.
        let err = write_text(path.clone(), secret.into(), false, false, None).unwrap_err();
        assert_eq!(err, r#"secrets:[{"line":3,"what":"password"}]"#);
        assert!(std::fs::read_to_string(&file).unwrap().contains("{{pw}}"));
        // Allowed when the person says so; after that it isn't new.
        write_text(path.clone(), secret.into(), false, false, Some(true)).unwrap();
        write_text(
            path.clone(),
            format!("{secret}# more\n"),
            false,
            false,
            None,
        )
        .unwrap();
        // A .env file is where secrets go, and a folder outside git is
        // nobody else's business.
        let env = dir.join(".env").to_string_lossy().into_owned();
        write_text(env, "PASSWORD=hunter22\n".into(), false, false, None).unwrap();
        std::fs::remove_dir_all(dir.join(".git")).unwrap();
        let other = dir.join("other.bru").to_string_lossy().into_owned();
        write_text(other, secret.into(), false, false, None).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn text_files_keep_their_line_endings() {
        let dir = std::env::temp_dir().join(format!("hermetic-text-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("notes.md");
        let path = file.to_string_lossy().to_string();
        std::fs::write(&file, b"\xEF\xBB\xBF# Notes\r\nline two\r\n").unwrap();
        let read = read_text(path.clone()).unwrap();
        assert_eq!(read.text, "# Notes\nline two\n");
        assert!(read.crlf && read.bom);
        write_text(
            path.clone(),
            format!("{}more\n", read.text),
            true,
            true,
            None,
        )
        .unwrap();
        assert_eq!(
            std::fs::read(&file).unwrap(),
            b"\xEF\xBB\xBF# Notes\r\nline two\r\nmore\r\n"
        );
        std::fs::write(&file, [0u8, 1, 2]).unwrap();
        assert!(
            read_text(path.clone())
                .unwrap_err()
                .contains("isn't a text file")
        );
        std::fs::write(&file, [0xffu8, 0xfe, 0x41]).unwrap();
        assert!(read_text(path).unwrap_err().contains("isn't UTF-8"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn webhook_for_the_window() {
        let mut headers = http::HeaderMap::new();
        headers.insert("content-type", "application/json".parse().unwrap());
        let c = Captured {
            method: http::Method::POST,
            uri: "/hooks/stripe?attempt=2".parse().unwrap(),
            headers,
            body: axum_body(br#"{"ok":true}"#),
            from: "10.0.0.5:51234".parse().unwrap(),
            received: Instant::now(),
            received_at: UNIX_EPOCH + Duration::from_millis(1_767_225_600_123),
        };
        let w = Webhook::new(4, &c);
        assert_eq!(w.id, 4);
        assert_eq!(
            (w.method.as_str(), w.path.as_str()),
            ("POST", "/hooks/stripe")
        );
        assert_eq!(w.query.as_deref(), Some("attempt=2"));
        assert_eq!(
            w.headers,
            [("content-type".into(), "application/json".into())]
        );
        assert_eq!(w.body_text.as_deref(), Some(r#"{"ok":true}"#));
        assert_eq!((w.size, w.from.as_str()), (11, "10.0.0.5"));
        assert_eq!((w.received_ms, w.file), (Some(1_767_225_600_123), None));

        // Not text: no body_text, but the size is still there.
        let binary = Captured {
            body: axum_body(&[0xff, 0xfe]),
            ..c
        };
        let w = Webhook::new(5, &binary);
        assert_eq!((w.body_text, w.size), (None, 2));
    }

    #[test]
    fn reads_a_folder_of_fixtures_in_name_order() {
        let dir = std::env::temp_dir().join(format!("hermetic-app-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let caught = |method: &str, uri: &str, body: &'static [u8]| Captured {
            method: method.parse().unwrap(),
            uri: uri.parse().unwrap(),
            headers: http::HeaderMap::new(),
            body: bytes::Bytes::from_static(body),
            from: "127.0.0.1:1".parse().unwrap(),
            received: Instant::now(),
            received_at: UNIX_EPOCH,
        };
        let first = Fixture::from_captured(&caught("POST", "/hooks/a?n=1", b"{}"));
        let second = Fixture::from_captured(&caught("PUT", "/b", &[0xff, 0x00]));
        first.save_in(&dir).unwrap();
        second.save_in(&dir).unwrap();
        std::fs::write(dir.join("broken.toml"), "method = ").unwrap();
        std::fs::write(dir.join("notes.txt"), "not a fixture").unwrap();

        let (loaded, problems) = read_folder(&dir).unwrap();
        let shown: Vec<_> = loaded
            .iter()
            .map(|(_, w)| {
                (
                    w.method.as_str(),
                    w.path.as_str(),
                    w.query.as_deref(),
                    w.size,
                )
            })
            .collect();
        assert_eq!(
            shown,
            [("POST", "/hooks/a", Some("n=1"), 2), ("PUT", "/b", None, 2)]
        );
        assert_eq!(loaded[0].0, first);
        assert_eq!(loaded[1].1.body_text, None, "binary body");
        let w = &loaded[0].1;
        assert_eq!(w.from, "001-post-hooks-a.toml");
        assert_eq!(w.received_ms, None);
        assert!(
            w.file
                .as_deref()
                .unwrap()
                .ends_with("001-post-hooks-a.toml")
        );
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].starts_with("broken.toml: "), "{problems:?}");
        assert!(
            problems[0].contains("TOML parse error at line 1"),
            "{problems:?}"
        );
        assert!(!problems[0].contains('\n'), "one line: {problems:?}");

        let err = read_folder(&dir.join("missing")).unwrap_err();
        assert!(err.starts_with("Can't open"), "{err}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn draws_and_saves_api_diagrams() {
        // Hermetic's own webhook catcher stands in for an API: it answers
        // every request with 200, on this machine.
        let api = catcher::start("127.0.0.1:0".parse().unwrap(), StatusCode::OK)
            .await
            .unwrap();
        let dir = std::env::temp_dir().join(format!("hermetic-diagrams-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("shop.toml");
        std::fs::write(
            &file,
            format!(
                "[vars]\nbase = \"{}\"\n\n[[test]]\nname = \"Place an order\"\nmethod = \"POST\"\n\
                 url = \"{{{{base}}}}/orders\"\njson = {{ tea_id = 1, grams = 100 }}\n\
                 headers = {{ Authorization = \"Bearer tok-very-secret\" }}\n\n\
                 [[test]]\nname = \"List teas\"\nurl = \"{{{{base}}}}/teas\"\n",
                api.url().trim_end_matches('/')
            ),
        )
        .unwrap();
        // An environment the file doesn't have is not a reason to fail.
        let (diagrams, tally) = draw_diagrams(&file.display().to_string(), Some("staging"), false)
            .await
            .unwrap();
        assert_eq!((tally.passed, tally.failed), (2, 0));
        let shown = shown_diagrams(&diagrams, &tally);
        assert_eq!(shown.summary, "2 passed");
        let names: Vec<&str> = shown.pictures.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Sequence", "Data model", "Overview"]);
        let sequence = &shown.pictures[0];
        assert!(sequence.svg.starts_with("<svg "), "{}", sequence.svg);
        assert!(sequence.svg.contains(">POST /orders (Bearer)</text>"));
        assert!(sequence.mermaid.starts_with("sequenceDiagram\n"));
        assert!(shown.pictures[1].mermaid.contains("class OrderRequest {"));
        for picture in &shown.pictures {
            assert!(!picture.svg.contains("tok-very-secret"));
            assert!(!picture.mermaid.contains("tok-very-secret"));
        }
        // Saved in every format.
        let out = dir.join("uml");
        let files = save_diagrams(&diagrams, &out.display().to_string()).unwrap();
        assert_eq!(files.len(), 10, "{files:?}");
        assert!(files.contains(&"api.drawio".to_string()));
        for name in &files {
            let text = std::fs::read_to_string(out.join(name)).unwrap();
            assert!(
                !text.is_empty() && !text.contains("tok-very-secret"),
                "{name}"
            );
        }
        // Nothing answering: said in words.
        std::fs::write(
            &file,
            "[[test]]\nname = \"x\"\nurl = \"http://127.0.0.1:9/\"\n",
        )
        .unwrap();
        let err = draw_diagrams(&file.display().to_string(), None, false)
            .await
            .unwrap_err();
        assert!(err.contains("nothing to draw"), "{err}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn lists_a_test_files_tests_and_rejects_bad_ones() {
        let dir = std::env::temp_dir().join(format!("hermetic-tests-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let good = dir.join("api.toml");
        std::fs::write(
            &good,
            "[vars]\nbase = \"http://x\"\n[[test]]\nname = \"one\"\nurl = \"{{base}}/1\"\n[[test]]\nname = \"two\"\nurl = \"{{base}}/2\"\n",
        )
        .unwrap();
        let info = load_test_file(good.display().to_string(), None).unwrap();
        assert_eq!(
            (info.name.as_str(), info.tests),
            ("api.toml", vec!["one".to_string(), "two".to_string()])
        );

        let unset = dir.join("unset.toml");
        std::fs::write(&unset, "[[test]]\nname = \"x\"\nurl = \"{{nowhere}}/\"\n").unwrap();
        let err = load_test_file(unset.display().to_string(), None).unwrap_err();
        assert!(err.contains("nowhere"), "{err}");

        let broken = dir.join("broken.toml");
        std::fs::write(&broken, "[[test]]\nname = ").unwrap();
        let err = load_test_file(broken.display().to_string(), None).unwrap_err();
        assert!(!err.contains('\n'), "one line: {err}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn test_results_reach_the_window_with_their_file() {
        let result = TestResult {
            index: 2,
            name: "pays".into(),
            outcome: runner::Outcome::Failed {
                ms: 5,
                failures: vec!["status: expected 200, got 500".into()],
            },
            logs: Vec::new(),
            seen: None,
        };
        let json = serde_json::to_value(FileResult {
            path: "a.toml",
            iteration: 2,
            result: &result,
        })
        .unwrap();
        // Must match TestResultEvent in app/src/lib/types.ts.
        assert_eq!(
            json,
            serde_json::json!({
                "path": "a.toml",
                "iteration": 2,
                "index": 2,
                "name": "pays",
                "outcome": { "kind": "failed", "ms": 5, "failures": ["status: expected 200, got 500"] }
            })
        );
    }

    #[test]
    fn the_editor_creates_edits_and_saves_a_file_keeping_its_comments() {
        let dir = std::env::temp_dir().join(format!("hermetic-editor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("api.toml").display().to_string();

        let opened = new_test_file(path.clone()).unwrap();
        assert_eq!(opened.problem, None);
        assert_eq!(opened.doc.envs[0].name, "local");
        let info = load_test_file(path.clone(), Some("local".into())).unwrap();
        assert_eq!(info.envs, ["local"]);

        let mut doc = opened.doc;
        doc.tests.push(
            import_curl("curl -X POST 'https://e.com/users?x=1' -d '{\"a\":1}'".into()).unwrap(),
        );
        assert_eq!(doc.tests[1].name, "POST /users");
        doc.tests[0].url = "/users/{{user_id}}".into();
        // Saved, but `user_id` is set nowhere: that is reported, not refused.
        let warning = save_editor(path.clone(), doc.clone(), None)
            .unwrap()
            .unwrap();
        assert!(warning.contains("user_id"), "{warning}");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# Hermetic test file"), "{text}");

        let curl = copy_as_curl(
            path.clone(),
            doc.clone(),
            0,
            Some("local".into()),
            Vars::from([("user_id".to_string(), serde_json::json!(7))]),
        )
        .unwrap();
        assert_eq!(curl, "curl http://localhost:3000/users/7");

        // A change that would break the file is refused and nothing is written.
        doc.tests[0].status = "999".into();
        assert!(
            save_editor(path.clone(), doc, None)
                .unwrap_err()
                .contains("100 to 599")
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_commit_is_checked_for_secrets() {
        let dir = std::env::temp_dir().join(format!("hermetic-gitsec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ok.toml"), "[vars]\nbase_url = \"http://x\"\n").unwrap();
        std::fs::write(
            dir.join("bad.toml"),
            "[vars]\ntoken = \"ghp_abcdefghijklmnopqrstuvwxyz0123456789\"\n",
        )
        .unwrap();
        std::fs::write(dir.join(".env"), "TOKEN=x\n").unwrap();
        let all = [
            "ok.toml".to_string(),
            "bad.toml".into(),
            ".env".into(),
            "gone.toml".into(),
        ];
        let found = secrets_in(&dir, &all);
        let files: Vec<&str> = found.iter().map(|f| f["file"].as_str().unwrap()).collect();
        assert_eq!(files, ["bad.toml", ".env"]);
        assert_eq!(found[0]["line"], 2);
        assert!(secrets_in(&dir, &all[..1]).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_the_git_branch_without_git() {
        let dir = std::env::temp_dir().join(format!("hermetic-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::create_dir_all(dir.join("api/users")).unwrap();
        let file = dir.join("api/users/get.toml");
        // A .git folder without HEAD yet: no branch to show.
        assert_eq!(git_branch(&file), None);
        std::fs::write(dir.join(".git/HEAD"), "ref: refs/heads/feature/login\n").unwrap();
        assert_eq!(git_branch(&file).as_deref(), Some("feature/login"));
        std::fs::write(dir.join(".git/HEAD"), "0123456789abcdef\n").unwrap();
        assert_eq!(git_branch(&file).as_deref(), Some("0123456"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ids_survive_removing_entries() {
        let mut entries = Entries::default();
        let fixture = Fixture::parse("method = \"GET\"\npath = \"/\"").unwrap();
        let loaded = || Entry::Loaded(fixture.clone());
        let a = entries.add(loaded());
        let b = entries.add(loaded());
        entries.remove_all(false);
        let c = entries.add(loaded());
        assert_eq!((a, b, c), (0, 1, 2));
        assert!(entries.fixture(a).is_err());
        assert_eq!(entries.fixture(c).unwrap(), fixture);
    }

    #[tokio::test]
    async fn replays_the_exact_body_and_re_signs_it() {
        let mut c = catcher::start("127.0.0.1:0".parse().unwrap(), StatusCode::ACCEPTED)
            .await
            .unwrap();
        let client = reqwest::Client::new();
        let body = "{\"ref\":\"refs/heads/main\"}\r\n";
        client
            .post(format!("{}/hooks/github", c.url()))
            .header("x-hub-signature-256", "sha256=signed-with-their-secret")
            .body(body)
            .send()
            .await
            .unwrap();
        let fixture = Fixture::from_captured(&c.requests.recv().await.unwrap());

        let sign = Sign {
            scheme: Scheme::Github,
            secret: "my-test-secret".into(),
        };
        let url = format!("{}/again", c.url());
        let result = send_replay(&client, &fixture, &url, Some(&sign))
            .await
            .unwrap();
        assert_eq!((result.status, result.reason.as_str()), (202, "Accepted"));
        assert_eq!((result.body_text.as_deref(), result.size), (Some(""), 0));

        let replayed = c.requests.recv().await.unwrap();
        assert_eq!(replayed.uri, "/again");
        assert_eq!(&replayed.body[..], body.as_bytes());
        // One signature header, the new one, made with our secret.
        assert_eq!(
            replayed
                .headers
                .get_all("x-hub-signature-256")
                .iter()
                .count(),
            1
        );
        let header = replayed.headers["x-hub-signature-256"].to_str().unwrap();
        assert_eq!(
            Scheme::Github.verify("my-test-secret", body.as_bytes(), Some(header), 0),
            Ok(())
        );
    }

    #[tokio::test]
    async fn replay_errors_say_what_is_wrong() {
        let fixture = Fixture::parse("method = \"POST\"\npath = \"/\"\nbody = \"x\"").unwrap();
        let client = reqwest::Client::new();

        let err = send_replay(&client, &fixture, "  ", None)
            .await
            .unwrap_err();
        assert!(err.contains("Enter the URL"), "{err}");

        let no_secret = Sign {
            scheme: Scheme::Stripe,
            secret: String::new(),
        };
        let err = send_replay(&client, &fixture, "http://x", Some(&no_secret))
            .await
            .unwrap_err();
        assert!(err.contains("signing secret"), "{err}");

        // A port nobody listens on: the reason (refused) must be in the text.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let url = format!("http://127.0.0.1:{port}/");
        let err = send_replay(&client, &fixture, &url, None)
            .await
            .unwrap_err();
        assert!(err.to_lowercase().contains("refused"), "{err}");
    }

    fn axum_body(bytes: &[u8]) -> bytes::Bytes {
        bytes::Bytes::copy_from_slice(bytes)
    }

    #[test]
    fn json_field_names_match_the_window() {
        let w = Webhook {
            id: 0,
            method: "GET".into(),
            path: "/".into(),
            query: None,
            headers: vec![],
            body_text: None,
            size: 0,
            from: "::1".into(),
            received_ms: Some(1),
            file: None,
        };
        let json = serde_json::to_value(&w).unwrap();
        // Must match the Webhook interface in app/src/lib/types.ts.
        for key in [
            "id",
            "method",
            "path",
            "query",
            "headers",
            "bodyText",
            "size",
            "from",
            "receivedMs",
            "file",
        ] {
            assert!(json.get(key).is_some(), "missing {key}");
        }
    }
}
