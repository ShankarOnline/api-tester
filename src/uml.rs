//! Diagrams of an API, drawn from what Hermetic saw when it ran the tests:
//! a sequence diagram of the run, a class diagram of the JSON it sent and
//! got back, and an overview of the services and their endpoints.
//!
//! Everything goes through one model, [`Diagrams`], which [`build`] makes
//! from a run (and from recorded webhooks). Each output is then written
//! from that model, so they always agree with each other:
//!
//! - [`mermaid`] and [`plantuml`] write it as text for those two tools;
//! - [`layout`] places every box and line itself (a [`layout::Scene`]),
//!   and [`svg`] and [`drawio`] write that scene as a picture and as a
//!   `.drawio` file.
//!
//! Nothing here reads the clock or depends on the order of a hash map, so
//! the same run gives the same files, byte for byte: they diff well in git.
//!
//! Secrets never reach a diagram. Labels are made of names (of tests,
//! variables and fields), methods, paths and status codes, never of
//! values; and whatever a label is made of is passed through [`Secrets`],
//! which takes out every secret value the run carried.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::Value;
use url::Url;

use crate::fixture::Fixture;
use crate::openapi::{self, Place, Seen};
use crate::runner::Run;

pub mod drawio;
pub mod layout;
pub mod mermaid;
pub mod plantuml;
pub mod svg;

/// What a diagram shows where a secret would be.
pub const HIDDEN: &str = "••••";

/// A label longer than this is cut, so one long path can't stretch a
/// whole diagram.
const LABEL_LIMIT: usize = 64;

/// A sequence diagram draws this many requests; the rest are counted in
/// a note ("… 12 more requests").
pub const MAX_REQUESTS: usize = 40;

/// The name of Hermetic's own webhook catcher in the diagrams.
const CATCHER: &str = "Webhook catcher";

// ------------------------------------------------------------ what a run notes

/// What the runner notes about one test for the diagrams, beside the
/// request and response themselves (it is a field of [`Seen`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Flow {
    /// The variables the request used, like `order_id`.
    pub uses: Vec<String>,
    /// The variables the test saved from its response for later tests.
    pub saves: Vec<String>,
    /// How it signed in, when the headers alone don't say: "Digest",
    /// "OAuth 2" or "AWS Signature".
    pub auth: Option<String>,
    /// OAuth 2: where the token came from.
    pub token: Option<TokenFetch>,
}

/// An OAuth 2 token request. (Its answer, the token, is never kept here.)
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TokenFetch {
    /// The token URL.
    pub url: String,
    /// Like `client_credentials`.
    pub grant: String,
}

// ------------------------------------------------------------------ the model

/// The three diagrams of one API.
#[derive(Debug, Clone, PartialEq)]
pub struct Diagrams {
    pub title: String,
    pub sequence: Sequence,
    pub classes: Classes,
    pub components: Components,
}

/// Who sends what to whom, in order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sequence {
    pub participants: Vec<Participant>,
    pub groups: Vec<Group>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Participant {
    pub name: String,
    pub role: Role,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The person (or CI job) running the tests.
    Tester,
    Hermetic,
    /// An API, or whatever sends webhooks.
    Service,
    /// Hermetic's webhook catcher.
    Catcher,
}

/// The steps of one file or folder, drawn inside a frame with its name.
/// A group with no title has no frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Group {
    pub title: String,
    pub steps: Vec<Step>,
}

/// `from` and `to` are places in [`Sequence::participants`].
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Message {
        from: usize,
        to: usize,
        text: String,
        /// An answer: drawn with a dashed line.
        reply: bool,
    },
    Note {
        over: usize,
        text: String,
    },
}

/// The JSON objects seen, as classes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Classes {
    pub classes: Vec<Class>,
    pub links: Vec<Link>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Class {
    pub name: String,
    /// "request", "response", "error" or "webhook"; empty for an object
    /// inside another.
    pub kind: &'static str,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub name: String,
    /// Like `integer`, `date-time`, `string | null` or `Item[]`.
    pub ty: String,
    /// Some of the objects seen didn't have it.
    pub optional: bool,
}

impl Field {
    /// The field as every diagram writes it: `name: type`, with a `?`
    /// after the name of one that may be missing (as TypeScript does).
    pub fn text(&self) -> String {
        let mark = if self.optional { "?" } else { "" };
        format!("{}{mark}: {}", self.name, self.ty)
    }
}

/// One class holds another: `from` has a field `label` whose value is a
/// `to` (or a list of them, if `many`).
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub from: usize,
    pub to: usize,
    pub label: String,
    pub many: bool,
}

/// The services and their endpoints.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Components {
    /// Whether Hermetic itself called anything (false for a diagram made
    /// only from recorded webhooks).
    pub hermetic: bool,
    pub services: Vec<Service>,
    /// Webhooks: a service calling back to the catcher.
    pub hooks: Vec<Hook>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Service {
    /// The host, like `api.example.com` or `127.0.0.1:4010`.
    pub name: String,
    pub groups: Vec<EndpointGroup>,
}

/// The endpoints of one folder of tests (or one resource).
#[derive(Debug, Clone, PartialEq)]
pub struct EndpointGroup {
    pub name: String,
    pub endpoints: Vec<Endpoint>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Endpoint {
    pub method: String,
    pub path: String,
    /// How its requests signed in, like "Bearer"; None if they didn't.
    pub auth: Option<String>,
}

impl Endpoint {
    /// Like `POST /orders (Bearer)`.
    pub fn text(&self) -> String {
        call_text(&self.method, &self.path, self.auth.as_deref())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hook {
    /// The place of the sender in [`Components::services`].
    pub service: usize,
    /// Like `POST /hooks/payments`.
    pub text: String,
}

fn call_text(method: &str, path: &str, auth: Option<&str>) -> String {
    match auth {
        Some(auth) => format!("{method} {path} ({auth})"),
        None => format!("{method} {path}"),
    }
}

// -------------------------------------------------------------------- secrets

/// Every secret value a run carried: tokens, passwords, API keys, cookies.
/// [`Secrets::scrub`] takes them out of a text.
#[derive(Debug, Default)]
pub struct Secrets(Vec<String>);

/// Shorter values than this are left alone: hiding every "1" or "on"
/// wherever it appears would only spoil the diagram.
const SHORTEST_SECRET: usize = 4;

impl Secrets {
    fn of(seen: &[Seen], fixtures: &[Fixture]) -> Secrets {
        let mut s = Secrets::default();
        for one in seen {
            s.headers(&one.request_headers);
            s.headers(&one.response_headers);
            if let Ok(url) = Url::parse(&one.url) {
                s.add(url.password().unwrap_or(""));
                for (name, value) in url.query_pairs() {
                    if secret_name(&name) {
                        s.add(&value);
                    }
                }
            }
            s.body(one.request_body.as_deref().unwrap_or(""));
            s.body(&one.response_body);
            if let Some(hook) = &one.webhook {
                s.headers(&hook.headers);
                s.body(&hook.body);
            }
            if let Some(token) = &one.flow.token
                && let Ok(url) = Url::parse(&token.url)
            {
                s.add(url.password().unwrap_or(""));
            }
        }
        for fixture in fixtures {
            let headers: Vec<(String, String)> = fixture
                .headers
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            s.headers(&headers);
            if let Ok(bytes) = fixture.body_bytes() {
                s.body(&String::from_utf8_lossy(&bytes));
            }
        }
        // Longest first, so a token inside a longer value goes with it.
        s.0.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        s.0.dedup();
        s
    }

    fn add(&mut self, value: &str) {
        let value = value.trim();
        if value.chars().count() >= SHORTEST_SECRET {
            self.0.push(value.to_string());
        }
    }

    /// The values of headers that carry secrets: the whole value, the
    /// token after a scheme (`Bearer TOKEN`), what Basic auth encodes,
    /// and each cookie's value.
    fn headers(&mut self, headers: &[(String, String)]) {
        use base64::Engine;
        for (name, value) in headers {
            if !secret_name(name) {
                continue;
            }
            self.add(value);
            if let Some((scheme, rest)) = value.split_once(' ') {
                self.add(rest);
                if scheme.eq_ignore_ascii_case("basic")
                    && let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(rest.trim())
                {
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    self.add(&text);
                    if let Some((_, password)) = text.split_once(':') {
                        self.add(password);
                    }
                }
            }
            for part in value.split(';') {
                if let Some((_, v)) = part.split_once('=') {
                    self.add(v);
                }
            }
        }
    }

    /// The values of secret-sounding fields in a JSON or form body.
    fn body(&mut self, body: &str) {
        fn walk(value: &Value, out: &mut Secrets) {
            match value {
                Value::Object(map) => {
                    for (k, v) in map {
                        match v {
                            Value::String(text) if openapi::is_secret(k) => out.add(text),
                            Value::Number(n) if openapi::is_secret(k) => out.add(&n.to_string()),
                            other => walk(other, out),
                        }
                    }
                }
                Value::Array(items) => items.iter().for_each(|v| walk(v, out)),
                _ => {}
            }
        }
        if body.is_empty() {
            return;
        }
        match serde_json::from_str::<Value>(body) {
            Ok(value) => walk(&value, self),
            // Not JSON: a form (`name=value&...`), maybe.
            Err(_) if body.contains('=') && !body.contains(['\n', ' ']) => {
                for (name, value) in url::form_urlencoded::parse(body.as_bytes()) {
                    if openapi::is_secret(&name) {
                        self.add(&value);
                    }
                }
            }
            Err(_) => {}
        }
    }

    /// `text` with every secret in it replaced by [`HIDDEN`].
    pub fn scrub(&self, text: &str) -> String {
        let mut text = text.to_string();
        for secret in &self.0 {
            if text.contains(secret.as_str()) {
                text = text.replace(secret.as_str(), HIDDEN);
            }
        }
        text
    }
}

/// Whether a header or parameter with this name carries a secret: the
/// names the HTML report hides, and the ones `hermetic docs` redacts.
fn secret_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    crate::report::SECRET_HEADERS.contains(&lower.as_str())
        || openapi::KEY_NAMES.contains(&lower.as_str())
        || openapi::is_secret(&lower)
}

/// A part of a path that looks like a key or a token rather than a word:
/// long, with letters and digits mixed (`/bot123456:AAH8kq.../send`).
fn looks_secret(part: &str) -> bool {
    let n = part.chars().count();
    let digit = part.chars().any(|c| c.is_ascii_digit());
    let lower = part.chars().any(|c| c.is_ascii_lowercase());
    let upper = part.chars().any(|c| c.is_ascii_uppercase());
    (n >= 32 && digit && (lower || upper)) || (n >= 20 && digit && lower && upper)
}

/// A text fit for a label: one line, no control characters, not too long.
fn label(text: &str) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(word.chars().filter(|c| !c.is_control()));
    }
    if out.chars().count() > LABEL_LIMIT {
        out = out.chars().take(LABEL_LIMIT - 1).collect();
        out.push('…');
    }
    out
}

// ------------------------------------------------------------------ one call

/// One request and its answer, as the diagrams show it: names and shapes
/// only, with every secret already taken out.
#[derive(Debug, Clone)]
struct Call {
    /// The test's name, without its folder.
    name: String,
    /// The folder or file it is in, if its name says so.
    folder: Option<String>,
    host: String,
    method: String,
    path: String,
    tag: String,
    auth: Option<String>,
    status: String,
    /// The webhook it caused, like `POST /hooks/payments`.
    hook: Option<String>,
    /// OAuth 2: the token URL's host and path, and the grant.
    token: Option<(String, String, String)>,
    uses: Vec<String>,
    saves: Vec<String>,
}

impl Call {
    fn of(s: &Seen, place: Option<Place>, secrets: &Secrets) -> Call {
        let url = Url::parse(&s.url).ok();
        let scheme = url.as_ref().map_or("", |u| u.scheme());
        let method = if crate::grpc::is_grpc(&s.url) {
            "gRPC".to_string()
        } else if scheme == "ws" || scheme == "wss" {
            "WebSocket".to_string()
        } else {
            s.method.to_ascii_uppercase()
        };
        let (mut path, tag) = match place {
            Some(place) => (place.path, place.tag),
            None => ("/".to_string(), None),
        };
        // A gRPC test's URL is only the server's address; the method
        // called (`/helloworld.Greeter/SayHello`) is the path that was sent.
        if let Some(url) = url.as_ref().filter(|_| method == "gRPC") {
            path = url.path().to_string();
        }
        // A test that calls the catcher itself (`{{catcher}}/hooks/x`): the
        // catcher's port is picked anew on every run, so it goes by name.
        let to_catcher = s
            .template
            .trim_start()
            .starts_with(&format!("{{{{{}}}}}", crate::testfile::CATCHER_VAR));
        let host = if to_catcher {
            CATCHER.to_string()
        } else {
            url.as_ref().map_or_else(|| "API".to_string(), host_of)
        };
        let status = match reqwest::StatusCode::from_u16(s.status)
            .ok()
            .and_then(|code| code.canonical_reason())
        {
            Some(reason) => format!("{} {reason}", s.status),
            None => s.status.to_string(),
        };
        let token = s.flow.token.as_ref().and_then(|t| {
            let url = Url::parse(&t.url).ok()?;
            Some((
                host_of(&url),
                label(&secrets.scrub(&safe_path(url.path()))),
                label(&secrets.scrub(&t.grant)),
            ))
        });
        Call {
            name: label(&secrets.scrub(openapi::short_name(&s.name))),
            folder: openapi::folder(&s.name).map(|f| label(&secrets.scrub(&f))),
            host: label(&secrets.scrub(&host)),
            method: label(&method),
            path: label(&secrets.scrub(&safe_path(&path))),
            // With no folder, the tag is the first part of the path, which
            // may be a key as much as any other part.
            tag: label(&secrets.scrub(&safe_path(tag.as_deref().unwrap_or("API")))),
            auth: auth_of(s),
            status,
            hook: s.webhook.as_ref().map(|hook| {
                let path = hook.path.split(['?', '#']).next().unwrap_or("");
                label(&secrets.scrub(&format!(
                    "{} {}",
                    hook.method.to_ascii_uppercase(),
                    safe_path(path)
                )))
            }),
            token,
            uses: s.flow.uses.clone(),
            saves: s.flow.saves.clone(),
        }
    }

    fn text(&self) -> String {
        call_text(&self.method, &self.path, self.auth.as_deref())
    }
}

/// A URL's host, with its port if it names one: never the user name or
/// password a URL may carry.
fn host_of(url: &Url) -> String {
    let host = url.host_str().unwrap_or("API");
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    }
}

/// A path with the parts that look like secrets hidden.
fn safe_path(path: &str) -> String {
    path.split('/')
        .map(|part| if looks_secret(part) { HIDDEN } else { part })
        .collect::<Vec<_>>()
        .join("/")
}

/// How a request signed in, from what the runner noted or from its
/// headers: the scheme's name only, never what it sent.
fn auth_of(s: &Seen) -> Option<String> {
    if let Some(auth) = &s.flow.auth {
        return Some(auth.clone());
    }
    for (name, value) in &s.request_headers {
        let lower = name.to_ascii_lowercase();
        if lower == "authorization" {
            let scheme = value.split_whitespace().next().unwrap_or("");
            return Some(
                match scheme.to_ascii_lowercase().as_str() {
                    "bearer" => "Bearer",
                    "basic" => "Basic",
                    "digest" => "Digest",
                    s if s.starts_with("aws4-") => "AWS Signature",
                    _ => "Authorization",
                }
                .to_string(),
            );
        }
        if openapi::KEY_NAMES.contains(&lower.as_str()) {
            return Some("API key".to_string());
        }
    }
    let url = Url::parse(&s.url).ok()?;
    url.query_pairs()
        .any(|(name, _)| {
            let lower = name.to_ascii_lowercase();
            openapi::KEY_NAMES.contains(&lower.as_str()) || lower == "access_token"
        })
        .then(|| "API key".to_string())
}

/// What sent a recorded webhook, from its User-Agent header
/// (`ExamplePay-Webhooks/1.0` is `ExamplePay-Webhooks`).
fn sender_of(fixture: &Fixture, secrets: &Secrets) -> String {
    let agent = fixture
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
        .map(|(_, v)| v.split(['/', ' ']).next().unwrap_or("").to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Webhook sender".to_string());
    label(&secrets.scrub(&agent))
}

fn fixture_text(fixture: &Fixture, secrets: &Secrets) -> String {
    let path = fixture.path.split(['?', '#']).next().unwrap_or("");
    label(&secrets.scrub(&format!(
        "{} {}",
        fixture.method.to_ascii_uppercase(),
        safe_path(path)
    )))
}

// ---------------------------------------------------------------------- build

/// The diagrams of what `run` saw and of the recorded webhooks in
/// `fixtures`. Either may be missing.
pub fn build(title: &str, run: Option<&Run>, fixtures: &[Fixture]) -> Diagrams {
    let seen: Vec<Seen> = run.map(Run::seen).unwrap_or_default();
    let secrets = Secrets::of(&seen, fixtures);
    let calls: Vec<Call> = seen
        .iter()
        .zip(openapi::places(&seen))
        .map(|(s, place)| Call::of(s, place, &secrets))
        .collect();
    let title = label(&secrets.scrub(title));
    Diagrams {
        sequence: sequence(&title, run, &calls, fixtures, &secrets),
        classes: classes(&title, &seen, fixtures, &secrets),
        components: components(&calls, fixtures, &secrets),
        title,
    }
}

/// The requests of one test, and how many times in a row they came.
struct Block {
    steps: Vec<Step>,
    times: usize,
}

/// A file's part of a run, before it becomes a [`Group`].
struct Part {
    title: String,
    /// Which iteration of the run this is, from 1; 0 if it ran once.
    iteration: usize,
    blocks: Vec<Block>,
    /// How many later iterations were just the same.
    repeats: usize,
}

/// Adds one test's steps to the part they belong to (a new part, if the
/// folder or the iteration changed). The same steps again, straight
/// after, are counted instead.
fn add_block(parts: &mut Vec<Part>, title: &str, iteration: usize, steps: Vec<Step>) {
    match parts.last_mut() {
        Some(part) if part.title == title && part.iteration == iteration => {
            match part.blocks.last_mut() {
                Some(last) if last.steps == steps => last.times += 1,
                _ => part.blocks.push(Block { steps, times: 1 }),
            }
        }
        _ => parts.push(Part {
            title: title.to_string(),
            iteration,
            blocks: vec![Block { steps, times: 1 }],
            repeats: 0,
        }),
    }
}

fn sequence(
    title: &str,
    run: Option<&Run>,
    calls: &[Call],
    fixtures: &[Fixture],
    secrets: &Secrets,
) -> Sequence {
    let mut people: Vec<Participant> = Vec::new();
    // The place of a participant, added at its first use. (A closure
    // can't borrow `people` for as long as this function needs it, so it
    // is a small function with `people` passed in.)
    fn place(people: &mut Vec<Participant>, name: &str, role: Role) -> usize {
        match people.iter().position(|p| p.name == name) {
            Some(i) => i,
            None => {
                people.push(Participant {
                    name: name.to_string(),
                    role,
                });
                people.len() - 1
            }
        }
    }
    let mut groups: Vec<Group> = Vec::new();
    let mut parts: Vec<Part> = Vec::new();

    if let Some(run) = run.filter(|_| !calls.is_empty()) {
        let you = place(&mut people, "You", Role::Tester);
        let hermetic = place(&mut people, "Hermetic", Role::Hermetic);
        groups.push(Group {
            title: String::new(),
            steps: vec![Step::Message {
                from: you,
                to: hermetic,
                text: label(&format!("run {title}")),
                reply: false,
            }],
        });
        let mut calls = calls.iter();
        // Token URLs already asked: a run fetches each token once.
        let mut fetched: Vec<&(String, String, String)> = Vec::new();
        for file in &run.files {
            let (path, iteration) = split_iteration(&file.path);
            let file_name = label(&secrets.scrub(&file_name(path)));
            // Which test saved each variable, for "uses" notes. Variables
            // don't pass from one file to the next, so it starts empty.
            let mut saved_by: HashMap<&str, &str> = HashMap::new();
            for result in &file.results {
                if result.seen.is_none() {
                    continue;
                }
                let Some(call) = calls.next() else { break };
                let title = call.folder.clone().unwrap_or_else(|| file_name.clone());
                if let Some(token) = &call.token
                    && !fetched.contains(&token)
                {
                    fetched.push(token);
                    let auth = place(&mut people, &token.0, Role::Service);
                    // A block of its own, so the request after it can
                    // still be counted with others like it.
                    let steps = vec![
                        Step::Message {
                            from: hermetic,
                            to: auth,
                            text: label(&format!("POST {} ({})", token.1, token.2)),
                            reply: false,
                        },
                        Step::Message {
                            from: auth,
                            to: hermetic,
                            text: format!("access token {HIDDEN}"),
                            reply: true,
                        },
                    ];
                    add_block(&mut parts, &title, iteration, steps);
                }
                let mut steps = Vec::new();
                let service = if call.host == CATCHER {
                    place(&mut people, CATCHER, Role::Catcher)
                } else {
                    place(&mut people, &call.host, Role::Service)
                };
                for name in &call.uses {
                    if let Some(by) = saved_by.get(name.as_str()) {
                        steps.push(Step::Note {
                            over: hermetic,
                            text: label(&format!("uses {name} (saved by {by})")),
                        });
                    }
                }
                steps.push(Step::Message {
                    from: hermetic,
                    to: service,
                    text: call.text(),
                    reply: false,
                });
                steps.push(Step::Message {
                    from: service,
                    to: hermetic,
                    text: call.status.clone(),
                    reply: true,
                });
                if let Some(hook) = &call.hook {
                    let catcher = place(&mut people, CATCHER, Role::Catcher);
                    // A test that posts to the catcher itself has already
                    // drawn this arrow.
                    if catcher != service {
                        steps.push(Step::Message {
                            from: service,
                            to: catcher,
                            text: hook.clone(),
                            reply: false,
                        });
                        steps.push(Step::Message {
                            from: catcher,
                            to: service,
                            text: "200 OK".to_string(),
                            reply: true,
                        });
                    }
                    if catcher == service {
                        steps.push(Step::Note {
                            over: catcher,
                            text: "webhook caught".to_string(),
                        });
                    }
                }
                if !call.saves.is_empty() {
                    steps.push(Step::Note {
                        over: hermetic,
                        text: label(&format!("saves {}", call.saves.join(", "))),
                    });
                    for name in &call.saves {
                        saved_by.insert(name.as_str(), call.name.as_str());
                    }
                }
                add_block(&mut parts, &title, iteration, steps);
            }
        }

        // An iteration that did just what an earlier one did is counted,
        // not drawn again.
        let mut kept: Vec<Part> = Vec::new();
        for part in parts {
            let same = kept.iter_mut().find(|k| {
                part.iteration > 1
                    && k.iteration > 0
                    && k.iteration < part.iteration
                    && k.title == part.title
                    && k.blocks.len() == part.blocks.len()
                    && k.blocks
                        .iter()
                        .zip(&part.blocks)
                        .all(|(a, b)| a.steps == b.steps && a.times == b.times)
            });
            match same {
                Some(k) => k.repeats += 1,
                None => kept.push(part),
            }
        }

        // Draw up to MAX_REQUESTS of them, and count the rest.
        let total: usize = kept.iter().map(|p| p.blocks.len()).sum();
        let mut drawn = 0;
        for part in kept {
            if drawn >= MAX_REQUESTS {
                break;
            }
            let mut title = part.title;
            if part.iteration > 1 {
                title = format!("{title} (iteration {})", part.iteration);
            }
            if part.repeats > 0 {
                title = format!("{title} (×{})", part.repeats + 1);
            }
            let mut steps = Vec::new();
            for block in part.blocks.into_iter().take(MAX_REQUESTS - drawn) {
                drawn += 1;
                let mut block_steps = block.steps;
                if block.times > 1 {
                    // Mark the request itself, the last arrow Hermetic sends.
                    if let Some(Step::Message { text, .. }) = block_steps.iter_mut().rfind(
                        |s| matches!(s, Step::Message { from, reply: false, .. } if *from == hermetic),
                    ) {
                        *text = format!("{text} (×{})", block.times);
                    }
                }
                steps.extend(block_steps);
            }
            groups.push(Group { title, steps });
        }
        let mut last = Vec::new();
        if total > drawn {
            last.push(Step::Note {
                over: hermetic,
                text: format!("… {} more requests", total - drawn),
            });
        }
        let t = &run.tally;
        let mut verdict = format!("{} passed", t.passed);
        if t.failed > 0 {
            verdict.push_str(&format!(", {} failed", t.failed));
        }
        if t.skipped > 0 {
            verdict.push_str(&format!(", {} skipped", t.skipped));
        }
        last.push(Step::Message {
            from: hermetic,
            to: you,
            text: verdict,
            reply: true,
        });
        groups.push(Group {
            title: String::new(),
            steps: last,
        });
    }

    if !fixtures.is_empty() {
        let catcher = place(&mut people, CATCHER, Role::Catcher);
        let mut steps: Vec<Step> = Vec::new();
        let mut times = 1;
        let mut drawn = 0;
        for fixture in fixtures {
            let sender = place(&mut people, &sender_of(fixture, secrets), Role::Service);
            let text = fixture_text(fixture, secrets);
            // The same webhook again: count it on the arrow already drawn.
            if let Some(Step::Message {
                from, text: last, ..
            }) = steps.last_mut()
                && *from == sender
                && last.trim_end_matches(&format!(" (×{times})")) == text
            {
                times += 1;
                *last = format!("{text} (×{times})");
                continue;
            }
            times = 1;
            if drawn == MAX_REQUESTS {
                continue;
            }
            drawn += 1;
            steps.push(Step::Message {
                from: sender,
                to: catcher,
                text,
                reply: false,
            });
        }
        groups.push(Group {
            title: "Recorded webhooks".to_string(),
            steps,
        });
    }
    Sequence {
        participants: people,
        groups,
    }
}

/// `tests/users.toml (iteration 2)` is `tests/users.toml` and 2; a run
/// without iterations gives 0.
fn split_iteration(path: &str) -> (&str, usize) {
    path.strip_suffix(')')
        .and_then(|p| p.rsplit_once(" (iteration "))
        .and_then(|(path, n)| Some((path, n.parse().ok()?)))
        .unwrap_or((path, 0))
}

/// The last part of a path: where a file is on this computer is nobody
/// else's business, and differs from one computer to the next.
fn file_name(path: &str) -> String {
    let path = path.trim_end_matches(['/', '\\']);
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    if name.is_empty() || name == "." {
        "Tests".to_string()
    } else {
        name.to_string()
    }
}

fn components(calls: &[Call], fixtures: &[Fixture], secrets: &Secrets) -> Components {
    let mut c = Components {
        hermetic: !calls.is_empty(),
        ..Components::default()
    };
    fn service(c: &mut Components, name: &str) -> usize {
        match c.services.iter().position(|s| s.name == name) {
            Some(i) => i,
            None => {
                c.services.push(Service {
                    name: name.to_string(),
                    groups: Vec::new(),
                });
                c.services.len() - 1
            }
        }
    }
    fn endpoint(c: &mut Components, at: usize, group: &str, new: Endpoint) {
        let groups = &mut c.services[at].groups;
        // An endpoint is drawn once, in the group it was first seen in.
        if let Some(had) = groups
            .iter_mut()
            .flat_map(|g| &mut g.endpoints)
            .find(|e| e.method == new.method && e.path == new.path)
        {
            if had.auth.is_none() {
                had.auth = new.auth;
            }
            return;
        }
        match groups.iter_mut().find(|g| g.name == group) {
            Some(g) => g.endpoints.push(new),
            None => groups.push(EndpointGroup {
                name: group.to_string(),
                endpoints: vec![new],
            }),
        }
    }
    fn hook(c: &mut Components, service: usize, text: &str) {
        if !c
            .hooks
            .iter()
            .any(|h| h.service == service && h.text == text)
        {
            c.hooks.push(Hook {
                service,
                text: text.to_string(),
            });
        }
    }
    for call in calls {
        if let Some((host, path, _)) = &call.token {
            let at = service(&mut c, host);
            endpoint(
                &mut c,
                at,
                "OAuth 2",
                Endpoint {
                    method: "POST".to_string(),
                    path: path.clone(),
                    auth: None,
                },
            );
        }
        // A test that posts to the catcher itself is no service of the API.
        if call.host == CATCHER {
            continue;
        }
        let at = service(&mut c, &call.host);
        endpoint(
            &mut c,
            at,
            &call.tag,
            Endpoint {
                method: call.method.clone(),
                path: call.path.clone(),
                auth: call.auth.clone(),
            },
        );
        if let Some(text) = &call.hook {
            hook(&mut c, at, text);
        }
    }
    for fixture in fixtures {
        let at = service(&mut c, &sender_of(fixture, secrets));
        hook(&mut c, at, &fixture_text(fixture, secrets));
    }
    c
}

// -------------------------------------------------------------------- classes

fn classes(title: &str, seen: &[Seen], fixtures: &[Fixture], secrets: &Secrets) -> Classes {
    let mut out = Classes::default();
    // The same JSON Schemas `hermetic docs` writes: every body of an
    // endpoint merged into one schema, per status.
    let doc = openapi::infer(seen, title);
    let schema = |content: &Value| -> Option<Value> {
        content
            .get("content")?
            .as_object()?
            .values()
            .next()?
            .get("schema")
            .cloned()
    };
    if let Some(paths) = doc["paths"].as_object() {
        for (path, methods) in paths {
            let resource = resource_name(path, secrets);
            let Some(methods) = methods.as_object() else {
                continue;
            };
            for (method, op) in methods {
                if let Some(body) = schema(&op["requestBody"]) {
                    let verb = match method.as_str() {
                        "post" => "Create",
                        "put" => "Replace",
                        "patch" => "Update",
                        "delete" => "Delete",
                        _ => "Get",
                    };
                    out.root(
                        &[
                            format!("{resource}Request"),
                            format!("{resource}{verb}Request"),
                        ],
                        "request",
                        &body,
                    );
                }
                let Some(responses) = op["responses"].as_object() else {
                    continue;
                };
                for (status, response) in responses {
                    let Some(body) = schema(response) else {
                        continue;
                    };
                    if status.starts_with('2') {
                        // `GET /orders` answering `{ "items": [...], "total": 3 }`
                        // is a list of orders, not an order.
                        let ends_in_name = !path.trim_end_matches('/').ends_with('}');
                        let name = if method == "get" && ends_in_name && wraps_a_list(&body) {
                            format!("{resource}List")
                        } else {
                            resource.clone()
                        };
                        out.root(&[name], "response", &body);
                    } else {
                        out.root(
                            &["Error".to_string(), format!("{resource}Error")],
                            "error",
                            &body,
                        );
                    }
                }
            }
        }
    }
    if let Some(hooks) = doc["webhooks"].as_object() {
        for (name, methods) in hooks {
            for op in methods.as_object().into_iter().flat_map(|m| m.values()) {
                if let Some(body) = schema(&op["requestBody"]) {
                    out.root(&[webhook_class(name, secrets)], "webhook", &body);
                }
            }
        }
    }
    for fixture in fixtures {
        let Ok(bytes) = fixture.body_bytes() else {
            continue;
        };
        let body = String::from_utf8_lossy(&bytes);
        if body.trim().is_empty() {
            continue;
        }
        let path = fixture.path.split(['?', '#']).next().unwrap_or("");
        out.root(
            &[webhook_class(path, secrets)],
            "webhook",
            &openapi::body_schema(&body),
        );
    }
    out
}

/// Whether an object's schema has a field that is a list of objects.
fn wraps_a_list(schema: &Value) -> bool {
    schema["properties"].as_object().is_some_and(|props| {
        props
            .values()
            .any(|p| has_type(p, "array") && has_type(&p["items"], "object"))
    })
}

/// A schema's `type` is one name or a list of them.
fn types_of(schema: &Value) -> Vec<&str> {
    match &schema["type"] {
        Value::String(one) => vec![one.as_str()],
        Value::Array(many) => many.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

fn has_type(schema: &Value, name: &str) -> bool {
    types_of(schema).contains(&name)
}

impl Classes {
    /// Adds the class of a body (or of the items of a body that is a
    /// list). A body that is no object adds nothing.
    fn root(&mut self, names: &[String], kind: &'static str, schema: &Value) {
        if has_type(schema, "object") && schema["properties"].is_object() {
            self.object(names, kind, schema);
        } else if has_type(schema, "array") {
            self.root(names, kind, &schema["items"]);
        }
    }

    /// The class for an object's schema: a new one, or one already there.
    ///
    /// `names` are the names to try, best first. A name already taken is
    /// shared if that class has the very same fields. If every name is
    /// taken by something different, the object joins the class with the
    /// last name: its fields are added, and a field only some have
    /// becomes optional. So the same run always gives the same names.
    fn object(&mut self, names: &[String], kind: &'static str, schema: &Value) -> usize {
        let empty = serde_json::Map::new();
        let props = schema["properties"].as_object().unwrap_or(&empty);
        let keys: BTreeSet<&str> = props.keys().map(String::as_str).collect();
        let mut found = None;
        for name in names {
            match self.classes.iter().position(|c| &c.name == name) {
                None => {
                    self.classes.push(Class {
                        name: name.clone(),
                        kind,
                        fields: Vec::new(),
                    });
                    found = Some((self.classes.len() - 1, true));
                    break;
                }
                Some(i) => {
                    let had: BTreeSet<&str> = self.classes[i]
                        .fields
                        .iter()
                        .map(|f| f.name.as_str())
                        .collect();
                    if had == keys {
                        found = Some((i, false));
                        break;
                    }
                }
            }
        }
        let (at, new) = found.unwrap_or_else(|| {
            let last = names.last().expect("a class has a name to try");
            let i = self
                .classes
                .iter()
                .position(|c| &c.name == last)
                .expect("every name was taken");
            (i, false)
        });
        let required: Vec<&str> = schema["required"]
            .as_array()
            .map(|list| list.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let mut fields = Vec::new();
        for (name, prop) in props {
            let ty = self.type_name(at, name, prop, false);
            fields.push(Field {
                name: label(name),
                ty,
                optional: !required.contains(&name.as_str()),
            });
        }
        let class = &mut self.classes[at];
        if new {
            class.fields = fields;
            return at;
        }
        // Joining a class that is already there.
        for had in &mut class.fields {
            if !fields.iter().any(|f| f.name == had.name) {
                had.optional = true;
            }
        }
        for field in fields {
            match class.fields.iter_mut().find(|f| f.name == field.name) {
                Some(had) => {
                    had.optional |= field.optional;
                    for part in field.ty.split(" | ") {
                        if !had.ty.split(" | ").any(|p| p == part) {
                            had.ty = format!("{} | {part}", had.ty);
                        }
                    }
                }
                None => class.fields.push(Field {
                    optional: true,
                    ..field
                }),
            }
        }
        at
    }

    /// The type of a field as text. An object in it becomes a class of
    /// its own, linked from `owner`.
    fn type_name(&mut self, owner: usize, field: &str, schema: &Value, many: bool) -> String {
        let mut names: Vec<String> = Vec::new();
        for ty in types_of(schema) {
            let name = match ty {
                "object" if schema["properties"].is_object() => {
                    let part = pascal(&singular(field));
                    let candidates = [part.clone(), format!("{}{part}", self.classes[owner].name)];
                    let child = self.object(&candidates, "", schema);
                    let link = Link {
                        from: owner,
                        to: child,
                        label: label(field),
                        many,
                    };
                    if !self.links.contains(&link) {
                        self.links.push(link);
                    }
                    self.classes[child].name.clone()
                }
                "array" => {
                    let item = self.type_name(owner, field, &schema["items"], true);
                    if item.contains(' ') {
                        format!("({item})[]")
                    } else {
                        format!("{item}[]")
                    }
                }
                // A string that is always a date, a UUID, a URL... is
                // more use under that name.
                "string" => schema["format"].as_str().unwrap_or("string").to_string(),
                other => other.to_string(),
            };
            if !names.contains(&name) {
                names.push(name);
            }
        }
        if names.is_empty() {
            // Nothing seen, as in the items of a list that was empty.
            return "any".to_string();
        }
        names.join(" | ")
    }
}

/// The last part of a path that can name something: not a parameter
/// (`{order_id}`), and not a secret, which must not become a name.
fn last_word<'a>(mut parts: impl Iterator<Item = &'a str>, secrets: &Secrets) -> &'a str {
    parts
        .find(|p| {
            !p.is_empty() && !p.starts_with('{') && !looks_secret(p) && secrets.scrub(p) == *p
        })
        .unwrap_or("")
}

/// The name of what a path is about: `/shop/orders/{order_id}` is
/// `Order`.
fn resource_name(path: &str, secrets: &Secrets) -> String {
    let part = last_word(path.split('/').rev(), secrets);
    // `/users.json` is about users.
    let part = part.split('.').next().unwrap_or(part);
    pascal(&singular(part))
}

/// The class of a webhook's body: `hooks.payments` (or `/hooks/payments`)
/// is `PaymentWebhook`.
fn webhook_class(name: &str, secrets: &Secrets) -> String {
    // A webhook's name is its path, and may still have its query on it.
    let name = name.split(['?', '#']).next().unwrap_or(name);
    let last = last_word(name.rsplit(['.', '/']), secrets);
    let base = pascal(&singular(last));
    if base == "Object" || base.ends_with("Webhook") {
        "Webhook".to_string()
    } else {
        format!("{base}Webhook")
    }
}

/// `orders` is `order`, `categories` is `category`, `addresses` is
/// `address`. Good enough for names; `status` and `data` stay as they are.
fn singular(word: &str) -> String {
    let lower = word.to_ascii_lowercase();
    let n = word.len();
    if !word.is_ascii() || n < 4 {
        return word.to_string();
    }
    if lower.ends_with("ies") {
        format!("{}y", &word[..n - 3])
    } else if ["sses", "xes", "zes", "ches", "shes"]
        .iter()
        .any(|end| lower.ends_with(end))
    {
        word[..n - 2].to_string()
    } else if lower.ends_with('s') && !["ss", "us", "is"].iter().any(|end| lower.ends_with(end)) {
        word[..n - 1].to_string()
    } else {
        word.to_string()
    }
}

/// `tea_id` is `TeaId`: letters and digits only, each word's first
/// letter a capital. Every diagram tool takes such a name as it is.
fn pascal(text: &str) -> String {
    let mut out = String::new();
    for word in text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            out.push_str(chars.as_str());
        }
    }
    if out.is_empty() {
        return "Object".to_string();
    }
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, 'N');
    }
    out.chars().take(40).collect()
}

// --------------------------------------------------------------------- output

/// A kind of file to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// `.mmd` text: GitHub, GitLab and many editors draw it as it is.
    Mermaid,
    /// `.puml` text.
    Plantuml,
    /// One `.drawio` file, a page per diagram, to open and edit.
    Drawio,
    /// `.svg` pictures, drawn by Hermetic itself.
    Svg,
}

impl Format {
    pub const ALL: [Format; 4] = [
        Format::Mermaid,
        Format::Plantuml,
        Format::Drawio,
        Format::Svg,
    ];

    /// The name a format goes by on the command line.
    pub fn parse(name: &str) -> Option<Format> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "mermaid" | "mmd" => Format::Mermaid,
            "plantuml" | "puml" => Format::Plantuml,
            "drawio" => Format::Drawio,
            "svg" => Format::Svg,
            _ => return None,
        })
    }
}

impl Diagrams {
    /// Whether there is nothing to draw at all.
    pub fn is_empty(&self) -> bool {
        self.sequence.groups.is_empty()
            && self.classes.classes.is_empty()
            && self.components.services.is_empty()
    }

    /// The picture of each diagram that has something in it, with its
    /// file name: "sequence", "classes" and "components".
    pub fn scenes(&self) -> Vec<(&'static str, layout::Scene)> {
        let mut out = Vec::new();
        if !self.sequence.groups.is_empty() {
            out.push(("sequence", layout::sequence(&self.sequence)));
        }
        if !self.classes.classes.is_empty() {
            out.push(("classes", layout::classes(&self.classes)));
        }
        if !self.components.services.is_empty() {
            out.push(("components", layout::components(&self.components)));
        }
        out
    }

    /// The sequence diagram as an SVG picture; None if the run sent
    /// nothing.
    pub fn sequence_svg(&self) -> Option<String> {
        (!self.sequence.groups.is_empty()).then(|| svg::render(&layout::sequence(&self.sequence)))
    }

    /// Every file of these formats, as (name, text), always in the same
    /// order. A diagram with nothing in it (a class diagram of an API
    /// that sent no JSON, say) has no file.
    pub fn files(&self, formats: &[Format]) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let scenes = self.scenes();
        let has = |name: &str| scenes.iter().any(|(n, _)| *n == name);
        for format in Format::ALL.iter().filter(|f| formats.contains(f)) {
            match format {
                Format::Mermaid => {
                    if has("sequence") {
                        out.push(("sequence.mmd".into(), mermaid::sequence(self)));
                    }
                    if has("classes") {
                        out.push(("classes.mmd".into(), mermaid::classes(self)));
                    }
                    if has("components") {
                        out.push(("components.mmd".into(), mermaid::components(self)));
                    }
                }
                Format::Plantuml => {
                    if has("sequence") {
                        out.push(("sequence.puml".into(), plantuml::sequence(self)));
                    }
                    if has("classes") {
                        out.push(("classes.puml".into(), plantuml::classes(self)));
                    }
                    if has("components") {
                        out.push(("components.puml".into(), plantuml::components(self)));
                    }
                }
                Format::Drawio => {
                    if !scenes.is_empty() {
                        let pages: Vec<&layout::Scene> = scenes.iter().map(|(_, s)| s).collect();
                        out.push(("api.drawio".into(), drawio::render(&pages)));
                    }
                }
                Format::Svg => {
                    for (name, scene) in &scenes {
                        out.push((format!("{name}.svg"), svg::render(scene)));
                    }
                }
            }
        }
        out
    }

    /// Writes the files into `dir` (made if it isn't there) and says
    /// which ones.
    pub fn write(&self, dir: &Path, formats: &[Format]) -> Result<Vec<PathBuf>> {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("could not make the folder {}", dir.display()))?;
        let mut written = Vec::new();
        for (name, text) in self.files(formats) {
            let path = dir.join(name);
            std::fs::write(&path, text)
                .with_context(|| format!("could not write {}", path.display()))?;
            written.push(path);
        }
        Ok(written)
    }
}

/// Sorts the paths given to `hermetic uml` into tests to run and recorded
/// webhooks (the files `hermetic catch --record` writes, or a folder of
/// nothing but them) to draw as they are.
pub fn split_fixtures(paths: &[PathBuf]) -> Result<(Vec<PathBuf>, Vec<Fixture>)> {
    let mut tests = Vec::new();
    let mut fixtures = Vec::new();
    for path in paths {
        if path.is_dir() {
            let mut files: Vec<PathBuf> = std::fs::read_dir(path)
                .with_context(|| format!("could not read {}", path.display()))?
                .filter_map(|entry| Some(entry.ok()?.path()))
                .filter(|p| p.is_file())
                .collect();
            // read_dir gives files in no particular order.
            files.sort();
            let loaded: Vec<Fixture> = files.iter().filter_map(|f| fixture_in(f)).collect();
            if !files.is_empty() && loaded.len() == files.len() {
                fixtures.extend(loaded);
            } else {
                tests.push(path.clone());
            }
        } else {
            match fixture_in(path) {
                Some(fixture) => fixtures.push(fixture),
                None => tests.push(path.clone()),
            }
        }
    }
    Ok((tests, fixtures))
}

/// The recorded webhook in a file, if that is what the file is.
fn fixture_in(path: &Path) -> Option<Fixture> {
    if path.extension().is_none_or(|e| e != "toml") {
        return None;
    }
    // A fixture's keys are its own (`method`, `path`, `body`, `headers`)
    // and no others are allowed, so a test file never reads as one.
    Fixture::load(path).ok()
}

#[cfg(test)]
mod tests;
