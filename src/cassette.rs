//! Recorded API responses ("cassettes", as VCR calls them): a test run
//! records every request it sends and the response that came back into one
//! JSON file; later runs play the responses back instead of calling the
//! API, so they work offline and give the same answers every time, in CI
//! too. Webhooks the app sent while recording are recorded with the
//! request that caused them and sent to the catcher again when it plays.
//!
//! A request is matched by method, path, query and body (not the host,
//! so a recording plays whatever the base URL is). Secret-sounding headers,
//! query parameters and JSON fields are hidden in the file (and matched
//! hidden), so a password doesn't land in git; the responses are kept as
//! they came, since later tests may use what they say.
//!
//! The recording is reached through a task-local (set by `scope`), so the
//! runner's one `send` can use it without every function passing it on.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::check::Response;
use crate::openapi::SeenWebhook;
use crate::runner::Prepared;

/// How a cassette is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Send requests and keep what came back (the file is written anew).
    Record,
    /// Send nothing: answer from the file, and fail a request it lacks.
    Replay,
}

/// One request and what came back.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Interaction {
    pub request: Request,
    pub response: Recorded,
    /// A webhook the app sent because of this request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook: Option<Webhook>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Request {
    pub method: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Recorded {
    pub status: u16,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Webhook {
    pub method: String,
    pub path: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub body: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct File {
    /// What this file is (and its format's version).
    hermetic_cassette: u32,
    interactions: Vec<Interaction>,
}

#[derive(Debug)]
pub struct Cassette {
    pub path: PathBuf,
    pub mode: Mode,
    pub interactions: Vec<Interaction>,
    used: Vec<bool>,
    /// The interaction last played or recorded (a webhook belongs to it).
    last: Option<usize>,
}

/// The cassette format this version writes. It goes up only when an
/// older Hermetic couldn't play the file.
const FORMAT: u32 = 1;

const HIDDEN: &str = "(hidden)";

/// Headers worth keeping in the file: the rest (dates, lengths, user
/// agents) change from run to run and would only make noisy diffs.
const KEPT_REQUEST_HEADERS: &[&str] = &["content-type", "accept"];

impl Cassette {
    /// Opens a cassette: `record` starts a new one; otherwise the file is
    /// played if it exists, and recorded if it doesn't.
    pub fn open(path: &Path, record: bool) -> Result<Cassette> {
        let (mode, interactions) = if !record && path.exists() {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("could not read the cassette {}", path.display()))?;
            let file: File = serde_json::from_str(&text)
                .with_context(|| format!("{} isn't a Hermetic cassette", path.display()))?;
            if file.hermetic_cassette > FORMAT {
                bail!(
                    "{} was recorded by a newer Hermetic (format {}): update Hermetic to play it",
                    path.display(),
                    file.hermetic_cassette
                );
            }
            (Mode::Replay, file.interactions)
        } else {
            (Mode::Record, Vec::new())
        };
        Ok(Cassette {
            path: path.to_path_buf(),
            mode,
            used: vec![false; interactions.len()],
            interactions,
            last: None,
        })
    }

    /// The answer to a request, from the file.
    pub fn play(&mut self, prepared: &Prepared) -> Result<Response> {
        let want = request_of(prepared);
        // The same request, not played yet, in the order they were recorded;
        // then (for requests with a timestamp or random id in them) one
        // with the same method and path; then the same request again, for a
        // run that repeats it.
        let key = key(&want);
        let path = path_of(&key.1);
        let found = (0..self.interactions.len())
            .find(|&i| !self.used[i] && key_of(&self.interactions[i]) == key)
            .or_else(|| {
                (0..self.interactions.len()).find(|&i| {
                    let k = key_of(&self.interactions[i]);
                    !self.used[i] && k.0 == key.0 && path_of(&k.1) == path
                })
            })
            .or_else(|| {
                (0..self.interactions.len())
                    .rev()
                    .find(|&i| key_of(&self.interactions[i]) == key)
            });
        let Some(i) = found else {
            anyhow::bail!(
                "{} {} isn't in the cassette {}: record it again with --record",
                want.method,
                want.url,
                self.path.display()
            );
        };
        self.used[i] = true;
        self.last = Some(i);
        let r = &self.interactions[i].response;
        let mut headers = HeaderMap::new();
        for (k, v) in &r.headers {
            if let (Ok(k), Ok(v)) = (
                HeaderName::try_from(k.as_str()),
                HeaderValue::try_from(v.as_str()),
            ) {
                headers.append(k, v);
            }
        }
        Ok(Response {
            status: r.status,
            headers,
            body: r.body.clone(),
        })
    }

    /// Keeps a request and its response.
    pub fn record(&mut self, prepared: &Prepared, response: &Response) {
        let headers = response
            .headers
            .iter()
            .filter(|(k, _)| {
                !matches!(
                    k.as_str(),
                    "date" | "content-length" | "transfer-encoding" | "connection"
                )
            })
            .map(|(k, v)| {
                (
                    k.to_string(),
                    String::from_utf8_lossy(v.as_bytes()).into_owned(),
                )
            })
            .collect();
        self.interactions.push(Interaction {
            request: request_of(prepared),
            response: Recorded {
                status: response.status,
                headers,
                body: response.body.clone(),
            },
            webhook: None,
        });
        self.used.push(true);
        self.last = Some(self.interactions.len() - 1);
    }

    /// Writes a recorded cassette (with the interactions in the order they
    /// happened).
    pub fn save(&self) -> Result<()> {
        if self.mode != Mode::Record {
            return Ok(());
        }
        if let Some(dir) = self.path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let file = File {
            hermetic_cassette: FORMAT,
            interactions: self.interactions.clone(),
        };
        let mut text = serde_json::to_string_pretty(&file)?;
        text.push('\n');
        std::fs::write(&self.path, text)
            .with_context(|| format!("could not write the cassette {}", self.path.display()))
    }
}

/// What a request is matched by: method, path and query, body.
fn key(r: &Request) -> (String, String, Option<String>) {
    let target = match url::Url::parse(&r.url) {
        Ok(u) => match u.query() {
            Some(q) => format!("{}?{q}", u.path()),
            None => u.path().to_string(),
        },
        Err(_) => r.url.clone(),
    };
    (r.method.clone(), target, r.body.clone())
}

fn key_of(i: &Interaction) -> (String, String, Option<String>) {
    key(&i.request)
}

fn path_of(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url)
}

/// A request as the file keeps it: secrets hidden, noise left out.
fn request_of(p: &Prepared) -> Request {
    let mut url = p.url.clone();
    if url.query().is_some() {
        let pairs: Vec<(String, String)> = url
            .query_pairs()
            .map(|(k, v)| {
                let v = if crate::openapi::is_secret(&k.to_ascii_lowercase()) {
                    HIDDEN.into()
                } else {
                    v.into_owned()
                };
                (k.into_owned(), v)
            })
            .collect();
        url.query_pairs_mut().clear().extend_pairs(&pairs);
    }
    let headers = p
        .headers
        .iter()
        .filter(|(k, _)| KEPT_REQUEST_HEADERS.contains(&k.as_str()))
        .map(|(k, v)| {
            (
                k.to_string(),
                String::from_utf8_lossy(v.as_bytes()).into_owned(),
            )
        })
        .collect();
    let body = p.body.as_deref().map(|b| {
        let text = String::from_utf8_lossy(b).into_owned();
        match serde_json::from_str::<Value>(&text) {
            Ok(json @ (Value::Object(_) | Value::Array(_))) => {
                crate::openapi::redact(json).to_string()
            }
            _ => text,
        }
    });
    Request {
        method: p.method.to_string(),
        url: url.to_string(),
        headers,
        body,
    }
}

tokio::task_local! {
    static ACTIVE: Arc<Mutex<Cassette>>;
}

/// Runs `f` with this cassette in use, then saves it if it was recording.
pub async fn scope<T>(
    cassette: Cassette,
    f: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    let shared = Arc::new(Mutex::new(cassette));
    let out = ACTIVE.scope(shared.clone(), f).await;
    shared.lock().unwrap().save()?;
    out
}

/// The cassette in use, if any.
fn active() -> Option<Arc<Mutex<Cassette>>> {
    ACTIVE.try_with(Arc::clone).ok()
}

/// True while a cassette is being played: nothing goes out.
pub fn playing() -> bool {
    active().is_some_and(|c| c.lock().unwrap().mode == Mode::Replay)
}

/// Sends a request through the cassette in use: played back, or sent with
/// `send` and recorded. With no cassette, just `send`.
pub async fn send<F>(prepared: Prepared, send: impl FnOnce(Prepared) -> F) -> Result<Response>
where
    F: std::future::Future<Output = Result<Response>>,
{
    let Some(cassette) = active() else {
        return send(prepared).await;
    };
    if cassette.lock().unwrap().mode == Mode::Replay {
        return cassette.lock().unwrap().play(&prepared);
    }
    let kept = prepared.clone();
    let response = send(prepared).await?;
    cassette.lock().unwrap().record(&kept, &response);
    Ok(response)
}

/// While recording: the webhook the last request caused.
pub fn saw_webhook(webhook: &SeenWebhook) {
    if let Some(c) = active() {
        let mut c = c.lock().unwrap();
        if c.mode == Mode::Record
            && let Some(i) = c.last
        {
            c.interactions[i].webhook = Some(Webhook {
                method: webhook.method.clone(),
                path: webhook.path.clone(),
                headers: webhook.headers.clone(),
                body: webhook.body.clone(),
            });
        }
    }
}

/// While playing: the webhook the last request caused when it was
/// recorded, to send to the catcher again.
pub fn webhook_to_play() -> Option<Webhook> {
    let c = active()?;
    let c = c.lock().unwrap();
    if c.mode != Mode::Replay {
        return None;
    }
    c.interactions[c.last?].webhook.clone()
}
