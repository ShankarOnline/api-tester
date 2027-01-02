//! API docs for an API that has none: an OpenAPI 3.1 description inferred
//! from the requests Hermetic sent and the responses it got back, the way
//! FastAPI or Swagger would describe it from code.
//!
//! [`infer`] turns what a run saw ([`Seen`]) into an OpenAPI document:
//! paths with their parameters (`/users/{id}`), methods, query and header
//! parameters, request and response bodies with JSON schemas merged across
//! every response, examples, status codes, auth schemes and webhooks.
//!
//! [`merge`] keeps hand edits. `hermetic docs` keeps a copy of what it
//! generated last; a value someone changed since is kept, a value nobody
//! touched follows the API, as in a three-way git merge.
//!
//! [`html`] makes one HTML page that shows the document with Redoc.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::{Map, Value, json};
use url::Url;

/// One request Hermetic sent and the response it got.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    /// The test's name, like "Create user".
    pub name: String,
    /// Its URL as written, placeholders and all: `{{host}}/users/{{id}}`.
    pub template: String,
    pub method: String,
    /// The URL that was sent.
    pub url: String,
    pub request_headers: Vec<(String, String)>,
    pub request_body: Option<String>,
    pub status: u16,
    pub response_headers: Vec<(String, String)>,
    pub response_body: String,
    /// A webhook the request caused, if the test waited for one.
    pub webhook: Option<SeenWebhook>,
    /// What the diagrams (`hermetic uml`) want to know besides: the
    /// variables the test used and saved, and how it signed in.
    pub flow: crate::uml::Flow,
}

/// A webhook that arrived at the catcher.
#[derive(Debug, Clone, PartialEq)]
pub struct SeenWebhook {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

/// Headers that say nothing about the API itself.
const PLAIN_HEADERS: &[&str] = &[
    "accept",
    "accept-encoding",
    "accept-language",
    "authorization",
    "cache-control",
    "connection",
    "content-length",
    "content-type",
    "cookie",
    "host",
    "origin",
    "referer",
    "user-agent",
];

/// Header and query names that carry an API key.
pub(crate) const KEY_NAMES: &[&str] = &["x-api-key", "api-key", "apikey", "api_key", "x-api-token"];

/// Names whose values are secrets: examples show [`REDACTED`] instead.
const SECRET_WORDS: &[&str] = &[
    "password",
    "passwd",
    "secret",
    "token",
    "apikey",
    "api_key",
    "api-key",
    "authorization",
    "cookie",
    "session",
    "credential",
    "private",
];

/// What an example shows in place of a secret.
pub const REDACTED: &str = "<redacted>";

pub(crate) fn is_secret(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    SECRET_WORDS.iter().any(|w| name.contains(w))
}

/// An example with the values of secret-sounding fields taken out, so a
/// login request's password doesn't end up in the repository.
pub(crate) fn redact(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, v)| {
                    let v = if is_secret(&k) && !v.is_object() && !v.is_array() && !v.is_null() {
                        Value::String(REDACTED.into())
                    } else {
                        redact(v)
                    };
                    (k, v)
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(redact).collect()),
        other => other,
    }
}

/// Examples bigger than this are left out, to keep the file readable.
const EXAMPLE_LIMIT: usize = 4000;

/// An OpenAPI 3.1 document describing what the requests saw.
pub fn infer(seen: &[Seen], title: &str) -> Value {
    let mut servers: Vec<String> = Vec::new();
    let mut ops: Vec<Op> = Vec::new();
    let mut schemes = Map::new();
    let mut webhooks = Map::new();
    let known = known_servers(seen);

    for s in seen {
        let Ok(url) = Url::parse(&s.url) else {
            continue;
        };
        // A gRPC call is described by its .proto file, not by OpenAPI.
        if crate::grpc::is_grpc(&s.url) {
            continue;
        }
        let (server, path) = split_path(&s.template, &url, &known);
        if !servers.contains(&server) {
            servers.push(server);
        }
        let method = s.method.to_ascii_lowercase();
        let i = match ops
            .iter()
            .position(|o| o.path == path.text && o.method == method)
        {
            Some(i) => i,
            None => {
                ops.push(Op::new(s, &path, &method));
                ops.len() - 1
            }
        };
        let op = &mut ops[i];
        op.samples += 1;
        for (name, value) in &path.params {
            op.path_params.see(name, value);
        }
        for (name, value) in url.query_pairs() {
            if let Some(scheme) = key_scheme(&name, "query") {
                op.security.push(scheme.0.clone());
                schemes.insert(scheme.0, scheme.1);
                continue;
            }
            op.query.see(&name, &value);
        }
        op.query.samples += 1;
        for (name, value) in &s.request_headers {
            let lower = name.to_ascii_lowercase();
            if lower == "authorization" {
                if let Some((id, scheme)) = auth_scheme(value) {
                    op.security.push(id.clone());
                    schemes.insert(id, scheme);
                }
                continue;
            }
            if let Some((id, scheme)) = key_scheme(name, "header") {
                op.security.push(id.clone());
                schemes.insert(id, scheme);
                continue;
            }
            if PLAIN_HEADERS.contains(&lower.as_str()) {
                continue;
            }
            op.headers.see(name, value);
        }
        op.headers.samples += 1;
        if let Some(body) = s.request_body.as_deref().filter(|b| !b.is_empty()) {
            let kind = content_type(&s.request_headers, body);
            op.body.see(&kind, body);
        }
        let status = s.status.to_string();
        let kind = content_type(&s.response_headers, &s.response_body);
        let response = match op.responses.iter().position(|(code, _)| *code == status) {
            Some(i) => &mut op.responses[i].1,
            None => {
                op.responses.push((status, Bodies::default()));
                &mut op.responses.last_mut().expect("just pushed").1
            }
        };
        if !s.response_body.is_empty() {
            response.see(&kind, &s.response_body);
        }
        if let Some(hook) = &s.webhook {
            let name = webhook_name(&hook.path);
            let mut bodies = Bodies::default();
            let kind = content_type(&hook.headers, &hook.body);
            if !hook.body.is_empty() {
                bodies.see(&kind, &hook.body);
            }
            webhooks.entry(name).or_insert_with(|| {
                json!({ hook.method.to_ascii_lowercase(): {
                    "summary": format!("After {}", short_name(&s.name)),
                    "description": format!(
                        "Sent to {} after {} {}.", hook.path, s.method, path.text
                    ),
                    "requestBody": bodies.to_json(true),
                    "responses": { "200": { "description": "Received" } },
                }})
            });
        }
    }

    let mut paths = Map::new();
    let mut ids: Vec<String> = Vec::new();
    for op in &ops {
        let entry = paths
            .entry(op.path.clone())
            .or_insert_with(|| Value::Object(Map::new()));
        entry[&op.method] = op.to_json(&mut ids);
    }
    let mut doc = json!({
        "openapi": "3.1.0",
        "info": {
            "title": title,
            "version": "0.1.0",
            "description": "Inferred by Hermetic from the requests it sent and the responses it got. \
                Edit it freely: `hermetic docs` keeps hand edits when it runs again.",
        },
        "servers": servers.iter().map(|url| json!({ "url": url })).collect::<Vec<_>>(),
        "paths": paths,
    });
    if !webhooks.is_empty() {
        doc["webhooks"] = Value::Object(webhooks);
    }
    if !schemes.is_empty() {
        doc["components"] = json!({ "securitySchemes": schemes });
    }
    doc
}

/// Servers that a `{{host}}`-style variable shows; a URL written out in
/// full is split at one of them.
fn known_servers(seen: &[Seen]) -> Vec<String> {
    let mut known: Vec<String> = Vec::new();
    for s in seen.iter().filter(|s| s.template.starts_with("{{")) {
        if let Ok(url) = Url::parse(&s.url) {
            let (server, _) = split_path(&s.template, &url, &[]);
            if !known.contains(&server) {
                known.push(server);
            }
        }
    }
    known.sort_by_key(|k| std::cmp::Reverse(k.len()));
    known
}

/// Where a request went, as the docs name it.
pub(crate) struct Place {
    /// The path with its parameters named, like `/users/{user_id}`.
    pub path: String,
    /// The folder the test is in, or the first part of the path: the
    /// operation's tag.
    pub tag: Option<String>,
}

/// The [`Place`] of each request, in order (None for a URL that can't
/// be read): the same paths and tags [`infer`] writes, for the diagrams.
pub(crate) fn places(seen: &[Seen]) -> Vec<Option<Place>> {
    let known = known_servers(seen);
    seen.iter()
        .map(|s| {
            let url = Url::parse(&s.url).ok()?;
            let (_, path) = split_path(&s.template, &url, &known);
            Some(Place {
                tag: folder(&s.name).or(path.first),
                path: path.text,
            })
        })
        .collect()
}

/// The JSON Schema of one body, the way [`infer`] works it out.
pub(crate) fn body_schema(body: &str) -> Value {
    let kind = content_type(&[], body);
    Shape::of(&parse_body(&kind, body)).to_json()
}

/// A path as OpenAPI writes it, with the values its parameters had.
struct ApiPath {
    /// Like `/users/{id}`.
    text: String,
    params: Vec<(String, String)>,
    /// The first part that isn't a parameter, used as the tag.
    first: Option<String>,
}

/// Splits a sent URL into the server (`http://localhost:3000/api`) and the
/// API's path, using the URL as written to tell which parts of the path
/// came from the server variable and which are parameters.
fn split_path(template: &str, url: &Url, known: &[String]) -> (String, ApiPath) {
    let sent: Vec<&str> = url.path().split('/').filter(|s| !s.is_empty()).collect();
    let written = written_path(template);
    // The written path's parts line up with the end of the sent path; what
    // comes before them belongs to the server.
    let (prefix, parts): (&[&str], Vec<(String, Option<String>)>) = match &written {
        Some(w) if w.len() <= sent.len() => {
            let start = sent.len() - w.len();
            let parts = sent[start..]
                .iter()
                .zip(w)
                .map(|(s, w)| (decode(s), param_name(w)))
                .collect();
            (&sent[..start], parts)
        }
        _ => (&[][..], sent.iter().map(|s| (decode(s), None)).collect()),
    };
    let mut server = url.origin().ascii_serialization();
    for p in prefix {
        server.push('/');
        server.push_str(p);
    }
    let mut parts = parts;
    if !template.starts_with("{{") {
        let at = |k: &String| {
            let rest = k.strip_prefix(&server)?;
            let segs: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
            (!segs.is_empty()
                && segs.len() <= parts.len()
                && segs
                    .iter()
                    .zip(&parts)
                    .all(|(s, (p, name))| name.is_none() && decode(s) == *p))
            .then_some(segs.len())
        };
        if let Some((k, n)) = known.iter().find_map(|k| at(k).map(|n| (k, n))) {
            server = k.clone();
            parts.drain(..n);
        }
    }

    let mut text = String::new();
    let mut params: Vec<(String, String)> = Vec::new();
    let mut first = None;
    let mut previous: Option<&str> = None;
    for (value, written_name) in &parts {
        let name = written_name
            .clone()
            .or_else(|| looks_like_id(value).then(|| id_name(previous)));
        text.push('/');
        match name {
            Some(mut name) => {
                while params.iter().any(|(n, _)| *n == name) {
                    name.push('_');
                }
                text.push_str(&format!("{{{name}}}"));
                params.push((name, value.clone()));
            }
            None => {
                text.push_str(value);
                if first.is_none() {
                    first = Some(value.clone());
                }
            }
        }
        previous = Some(value);
    }
    if text.is_empty() {
        text.push('/');
    }
    (
        server,
        ApiPath {
            text,
            params,
            first,
        },
    )
}

/// The path part of a URL as written, split into parts: what follows
/// a leading `{{host}}`-style variable or a literal `http://host`.
/// None if it can't be told apart.
fn written_path(template: &str) -> Option<Vec<String>> {
    let t = template.split(['?', '#']).next().unwrap_or("");
    let rest = if let Some(after) = t.strip_prefix("{{") {
        &after[after.find("}}")? + 2..]
    } else if let Some(i) = t.find("://") {
        let after = &t[i + 3..];
        &after[after.find('/').unwrap_or(after.len())..]
    } else {
        t
    };
    Some(
        rest.split('/')
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

/// A path part that is all one parameter: `{{id}}`, Bruno's `:id`, or
/// OpenAPI's own `{id}`.
fn param_name(part: &str) -> Option<String> {
    let name = if let Some(inner) = part.strip_prefix("{{").and_then(|p| p.strip_suffix("}}")) {
        inner.trim().trim_start_matches('$')
    } else if let Some(inner) = part.strip_prefix(':') {
        inner
    } else {
        part.strip_prefix('{').and_then(|p| p.strip_suffix('}'))?
    };
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || "_.-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    (!name.is_empty()).then_some(name)
}

/// A value that is an id rather than a name: a number, a UUID, or a long
/// run of hex digits.
fn looks_like_id(value: &str) -> bool {
    let hex = value.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    !value.is_empty()
        && (value.chars().all(|c| c.is_ascii_digit())
            || is_uuid(value)
            || (hex && value.len() >= 16 && value.chars().any(|c| c.is_ascii_digit())))
}

/// `users` then `42` makes `user_id`, as FastAPI would name it.
fn id_name(previous: Option<&str>) -> String {
    match previous {
        Some(word) if !looks_like_id(word) => {
            let word = word
                .strip_suffix('s')
                .filter(|w| !w.is_empty())
                .unwrap_or(word);
            let word: String = word
                .chars()
                .map(|c| if c.is_alphanumeric() { c } else { '_' })
                .collect();
            format!("{word}_id")
        }
        _ => "id".to_string(),
    }
}

fn decode(part: &str) -> String {
    url::form_urlencoded::parse(format!("x={part}").as_bytes())
        .next()
        .map(|(_, v)| v.into_owned())
        .unwrap_or_else(|| part.to_string())
}

fn is_uuid(value: &str) -> bool {
    let parts: Vec<&str> = value.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12])
        && parts
            .iter()
            .all(|p| p.chars().all(|c| c.is_ascii_hexdigit()))
}

/// The security scheme an Authorization header shows.
fn auth_scheme(value: &str) -> Option<(String, Value)> {
    let kind = value.split_whitespace().next()?.to_ascii_lowercase();
    match kind.as_str() {
        "bearer" => Some((
            "bearerAuth".into(),
            json!({ "type": "http", "scheme": "bearer" }),
        )),
        "basic" => Some((
            "basicAuth".into(),
            json!({ "type": "http", "scheme": "basic" }),
        )),
        "digest" => Some((
            "digestAuth".into(),
            json!({ "type": "http", "scheme": "digest" }),
        )),
        _ => None,
    }
}

/// An API key scheme, if this header or query name carries one.
fn key_scheme(name: &str, place: &str) -> Option<(String, Value)> {
    KEY_NAMES
        .contains(&name.to_ascii_lowercase().as_str())
        .then(|| {
            (
                format!("apiKey{}", if place == "query" { "Query" } else { "" }),
                json!({ "type": "apiKey", "in": place, "name": name }),
            )
        })
}

/// A body's media type: its Content-Type header without parameters, or
/// a guess from the body.
fn content_type(headers: &[(String, String)], body: &str) -> String {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        .map(|(_, v)| {
            v.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
        })
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| {
            if serde_json::from_str::<Value>(body).is_ok() {
                "application/json".into()
            } else {
                "text/plain".into()
            }
        })
}

fn webhook_name(path: &str) -> String {
    let name = path.trim_matches('/').replace('/', ".");
    if name.is_empty() {
        "webhook".into()
    } else {
        name
    }
}

/// A test named `Users / Create user` (in the Users folder) is
/// `Create user`.
pub(crate) fn short_name(name: &str) -> &str {
    name.rsplit(" / ").next().unwrap_or(name)
}

/// The folder a test is in, from its name: `Users / Create user` is in
/// `Users`. A TOML test's file (`users.toml / List`) counts as its folder.
pub(crate) fn folder(name: &str) -> Option<String> {
    let (folder, _) = name.rsplit_once(" / ")?;
    let folder = folder.trim_end_matches(".toml");
    let folder = folder.rsplit('/').next().unwrap_or(folder);
    (!folder.is_empty()).then(|| folder.to_string())
}

/// `Create user` becomes `createUser`.
fn operation_id(name: &str) -> String {
    let mut id = String::new();
    for (i, word) in name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .enumerate()
    {
        let mut chars = word.chars();
        if let Some(c) = chars.next() {
            if i == 0 {
                id.extend(c.to_lowercase());
            } else {
                id.extend(c.to_uppercase());
            }
            id.push_str(chars.as_str());
        }
    }
    id
}

/// What was seen of one method on one path.
struct Op {
    path: String,
    method: String,
    name: String,
    tag: Option<String>,
    samples: usize,
    path_params: Params,
    query: Params,
    headers: Params,
    body: Bodies,
    responses: Vec<(String, Bodies)>,
    security: Vec<String>,
}

impl Op {
    fn new(s: &Seen, path: &ApiPath, method: &str) -> Op {
        Op {
            path: path.text.clone(),
            method: method.to_string(),
            name: short_name(&s.name).to_string(),
            tag: folder(&s.name).or_else(|| path.first.clone()),
            samples: 0,
            path_params: Params::default(),
            query: Params::default(),
            headers: Params::default(),
            body: Bodies::default(),
            responses: Vec::new(),
            security: Vec::new(),
        }
    }

    fn to_json(&self, ids: &mut Vec<String>) -> Value {
        let mut op = Map::new();
        if let Some(tag) = &self.tag {
            op.insert("tags".into(), json!([tag]));
        }
        op.insert("summary".into(), json!(self.name));
        let mut id = operation_id(&self.name);
        if id.is_empty() {
            id = format!("{}{}", self.method, operation_id(&self.path));
        }
        let base = id.clone();
        let mut n = 2;
        while ids.contains(&id) {
            id = format!("{base}{n}");
            n += 1;
        }
        ids.push(id.clone());
        op.insert("operationId".into(), json!(id));
        let mut params = Vec::new();
        params.extend(self.path_params.to_json("path", true));
        params.extend(self.query.to_json("query", false));
        params.extend(self.headers.to_json("header", false));
        if !params.is_empty() {
            op.insert("parameters".into(), Value::Array(params));
        }
        if !self.body.is_empty() {
            op.insert(
                "requestBody".into(),
                self.body.to_json(self.body.count == self.samples),
            );
        }
        let mut responses = Map::new();
        let mut sorted: Vec<&(String, Bodies)> = self.responses.iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        for (status, bodies) in sorted {
            let reason = status
                .parse::<u16>()
                .ok()
                .and_then(|s| reqwest::StatusCode::from_u16(s).ok())
                .and_then(|s| s.canonical_reason())
                .unwrap_or("Response");
            let mut response = json!({ "description": reason });
            if !bodies.is_empty() {
                response["content"] = bodies.to_json(true)["content"].take();
            }
            responses.insert(status.clone(), response);
        }
        op.insert("responses".into(), Value::Object(responses));
        let mut security: Vec<&String> = Vec::new();
        for s in &self.security {
            if !security.contains(&s) {
                security.push(s);
            }
        }
        if !security.is_empty() {
            let list: Vec<Value> = security.iter().map(|s| json!({ *s: [] })).collect();
            op.insert("security".into(), Value::Array(list));
        }
        Value::Object(op)
    }
}

/// Parameters of one kind (path, query or header), each with the values
/// it had and how many requests had it.
#[derive(Default)]
struct Params {
    samples: usize,
    list: Vec<(String, Shape, usize, String)>,
}

impl Params {
    fn see(&mut self, name: &str, value: &str) {
        let shape = Shape::of_text(value);
        match self
            .list
            .iter_mut()
            .find(|(n, ..)| n.eq_ignore_ascii_case(name))
        {
            Some((_, s, count, _)) => {
                s.merge(shape);
                *count += 1;
            }
            None => self
                .list
                .push((name.to_string(), shape, 1, value.to_string())),
        }
    }

    fn to_json(&self, place: &str, always_required: bool) -> Vec<Value> {
        self.list
            .iter()
            .map(|(name, shape, count, example)| {
                let mut p = json!({ "name": name, "in": place });
                if always_required || *count >= self.samples {
                    p["required"] = json!(true);
                }
                p["schema"] = shape.to_json();
                p["example"] = if is_secret(name) {
                    Value::String(REDACTED.into())
                } else {
                    shape.example_of_text(example)
                };
                p
            })
            .collect()
    }
}

/// Bodies of one request or response status, by media type.
#[derive(Default)]
struct Bodies {
    count: usize,
    kinds: Vec<(String, Shape, Option<Value>)>,
}

impl Bodies {
    fn is_empty(&self) -> bool {
        self.kinds.is_empty()
    }

    fn see(&mut self, kind: &str, body: &str) {
        self.count += 1;
        let value = parse_body(kind, body);
        let shape = Shape::of(&value);
        let example = (body.len() <= EXAMPLE_LIMIT).then(|| redact(value));
        match self.kinds.iter_mut().find(|(k, ..)| k == kind) {
            Some((_, s, ex)) => {
                s.merge(shape);
                if ex.is_none() {
                    *ex = example;
                }
            }
            None => self.kinds.push((kind.to_string(), shape, example)),
        }
    }

    fn to_json(&self, required: bool) -> Value {
        let mut content = Map::new();
        for (kind, shape, example) in &self.kinds {
            let mut media = json!({ "schema": shape.to_json() });
            if let Some(example) = example {
                media["example"] = example.clone();
            }
            content.insert(kind.clone(), media);
        }
        let mut body = json!({ "content": content });
        if required {
            body["required"] = json!(true);
        }
        body
    }
}

/// A body as a value: JSON parsed, a form as an object, anything else as
/// text.
fn parse_body(kind: &str, body: &str) -> Value {
    if (kind.contains("json") || kind == "text/plain")
        && let Ok(v) = serde_json::from_str(body)
    {
        return v;
    }
    if kind == "application/x-www-form-urlencoded" {
        let map: Map<String, Value> = url::form_urlencoded::parse(body.as_bytes())
            .map(|(k, v)| (k.into_owned(), Value::String(v.into_owned())))
            .collect();
        return Value::Object(map);
    }
    Value::String(body.to_string())
}

/// What a value, or all the values seen in one place, look like: the
/// JSON Schema that fits them all.
#[derive(Debug, Default, Clone, PartialEq)]
struct Shape {
    null: bool,
    boolean: bool,
    integer: bool,
    number: bool,
    /// Some when strings were seen: their format, if they all share one.
    string: Option<Option<&'static str>>,
    /// The shape of every array item seen.
    array: Option<Box<Shape>>,
    object: Option<Obj>,
}

/// An object's properties, with how many of the objects seen had each.
#[derive(Debug, Default, Clone, PartialEq)]
struct Obj {
    count: usize,
    props: Vec<(String, Shape, usize)>,
}

impl Shape {
    fn of(value: &Value) -> Shape {
        let mut s = Shape::default();
        match value {
            Value::Null => s.null = true,
            Value::Bool(_) => s.boolean = true,
            Value::Number(n) if n.is_i64() || n.is_u64() => s.integer = true,
            Value::Number(_) => s.number = true,
            Value::String(text) => s.string = Some(format_of(text)),
            Value::Array(items) => {
                let mut item = Shape::default();
                for v in items {
                    item.merge(Shape::of(v));
                }
                s.array = Some(Box::new(item));
            }
            Value::Object(map) => {
                s.object = Some(Obj {
                    count: 1,
                    props: map
                        .iter()
                        .map(|(k, v)| (k.clone(), Shape::of(v), 1))
                        .collect(),
                })
            }
        }
        s
    }

    /// A parameter's value, which is always text: a number or a boolean
    /// if it reads as one.
    fn of_text(value: &str) -> Shape {
        let mut s = Shape::default();
        if !value.is_empty() && value.chars().all(|c| c.is_ascii_digit()) && value.len() < 16 {
            s.integer = true;
        } else if value == "true" || value == "false" {
            s.boolean = true;
        } else if value.parse::<f64>().is_ok_and(f64::is_finite) && value.contains('.') {
            s.number = true;
        } else {
            s.string = Some(format_of(value));
        }
        s
    }

    fn example_of_text(&self, value: &str) -> Value {
        if self.string.is_none()
            && !self.null
            && let Ok(v) = serde_json::from_str::<Value>(value)
            && !v.is_string()
        {
            return v;
        }
        Value::String(value.to_string())
    }

    fn merge(&mut self, other: Shape) {
        self.null |= other.null;
        self.boolean |= other.boolean;
        self.integer |= other.integer;
        self.number |= other.number;
        self.string = match (self.string, other.string) {
            (Some(a), Some(b)) => Some(if a == b { a } else { None }),
            (a, b) => a.or(b),
        };
        self.array = match (self.array.take(), other.array) {
            (Some(mut a), Some(b)) => {
                a.merge(*b);
                Some(a)
            }
            (a, b) => a.or(b),
        };
        self.object = match (self.object.take(), other.object) {
            (Some(mut a), Some(b)) => {
                a.count += b.count;
                for (name, shape, n) in b.props {
                    match a.props.iter_mut().find(|(k, ..)| *k == name) {
                        Some((_, s, count)) => {
                            s.merge(shape);
                            *count += n;
                        }
                        None => a.props.push((name, shape, n)),
                    }
                }
                Some(a)
            }
            (a, b) => a.or(b),
        };
    }

    fn to_json(&self) -> Value {
        let mut types: Vec<&str> = Vec::new();
        let mut schema = Map::new();
        if let Some(obj) = &self.object {
            types.push("object");
            if !obj.props.is_empty() {
                let props: Map<String, Value> = obj
                    .props
                    .iter()
                    .map(|(k, s, _)| (k.clone(), s.to_json()))
                    .collect();
                schema.insert("properties".into(), Value::Object(props));
                let required: Vec<&String> = obj
                    .props
                    .iter()
                    .filter(|(_, _, n)| *n == obj.count)
                    .map(|(k, ..)| k)
                    .collect();
                if !required.is_empty() {
                    schema.insert("required".into(), json!(required));
                }
            }
        }
        if let Some(items) = &self.array {
            types.push("array");
            schema.insert("items".into(), items.to_json());
        }
        if let Some(format) = self.string {
            types.push("string");
            if let Some(format) = format {
                schema.insert("format".into(), json!(format));
            }
        }
        if self.number {
            types.push("number");
        } else if self.integer {
            types.push("integer");
        }
        if self.boolean {
            types.push("boolean");
        }
        if self.null {
            types.push("null");
        }
        let mut out = Map::new();
        match types.as_slice() {
            [] => {}
            [one] => {
                out.insert("type".into(), json!(one));
            }
            many => {
                out.insert("type".into(), json!(many));
            }
        }
        out.extend(schema);
        Value::Object(out)
    }
}

/// The JSON Schema format a string has, if it is a common one.
fn format_of(text: &str) -> Option<&'static str> {
    let b = text.as_bytes();
    let digits =
        |mut r: std::ops::Range<usize>| r.all(|i| b.get(i).is_some_and(u8::is_ascii_digit));
    let date = b.len() >= 10
        && digits(0..4)
        && b[4] == b'-'
        && digits(5..7)
        && b[7] == b'-'
        && digits(8..10);
    if date && b.len() == 10 {
        Some("date")
    } else if date
        && b.len() >= 19
        && (b[10] == b'T' || b[10] == b't' || b[10] == b' ')
        && digits(11..13)
        && b[13] == b':'
    {
        Some("date-time")
    } else if is_uuid(text) {
        Some("uuid")
    } else if (text.starts_with("http://") || text.starts_with("https://")) && !text.contains(' ') {
        Some("uri")
    } else if let Some((user, domain)) = text.split_once('@')
        && !user.is_empty()
        && domain.contains('.')
        && !text.contains(' ')
        && !domain.contains('@')
    {
        Some("email")
    } else {
        None
    }
}

/// A three-way merge of an OpenAPI document (or any JSON): `base` is what
/// Hermetic generated last time, `ours` the file as it is now (maybe hand
/// edited), `theirs` what Hermetic generated now. A value nobody edited
/// since `base` follows `theirs`; an edited one is kept. Without a `base`
/// (`Null`), everything in `ours` is kept and only what's new is added.
pub fn merge(base: &Value, ours: &Value, theirs: &Value) -> Value {
    merge_opt(
        Some(base).filter(|b| !b.is_null()),
        Some(ours),
        Some(theirs),
    )
    .unwrap_or(Value::Null)
}

fn merge_opt(base: Option<&Value>, ours: Option<&Value>, theirs: Option<&Value>) -> Option<Value> {
    if ours == base {
        return theirs.cloned();
    }
    if theirs == base || theirs == ours {
        return ours.cloned();
    }
    match (ours, theirs) {
        (Some(Value::Object(o)), Some(Value::Object(t))) => {
            let b = base.and_then(Value::as_object);
            let mut out = Map::new();
            let keys = o.keys().chain(t.keys().filter(|k| !o.contains_key(*k)));
            for key in keys {
                if let Some(v) = merge_opt(b.and_then(|b| b.get(key)), o.get(key), t.get(key)) {
                    out.insert(key.clone(), v);
                }
            }
            Some(Value::Object(out))
        }
        // Lists of named things, like parameters, merge item by item.
        (Some(Value::Array(o)), Some(Value::Array(t))) if named(o) && named(t) => {
            let b: &[Value] = base.and_then(Value::as_array).map_or(&[], Vec::as_slice);
            let find = |list: &[Value], key: &(Value, Value)| -> Option<Value> {
                list.iter().find(|v| name_key(v) == *key).cloned()
            };
            let mut keys: Vec<(Value, Value)> = o.iter().map(name_key).collect();
            for k in t.iter().map(name_key) {
                if !keys.contains(&k) {
                    keys.push(k);
                }
            }
            let items = keys
                .iter()
                .filter_map(|k| {
                    merge_opt(
                        find(b, k).as_ref(),
                        find(o, k).as_ref(),
                        find(t, k).as_ref(),
                    )
                })
                .collect();
            Some(Value::Array(items))
        }
        // Both changed the same value differently: the hand edit wins.
        (Some(o), _) => Some(o.clone()),
        (None, _) => None,
    }
}

fn named(list: &[Value]) -> bool {
    list.iter()
        .all(|v| v.get("name").is_some_and(Value::is_string))
}

fn name_key(v: &Value) -> (Value, Value) {
    (
        v["name"].clone(),
        v.get("in").cloned().unwrap_or(Value::Null),
    )
}

/// What [`write`] did.
#[derive(Debug)]
pub struct Written {
    pub paths: usize,
    pub operations: usize,
    /// The file was there already, and its hand edits were kept.
    pub merged: bool,
    /// Where the copy of what was generated is kept for the next merge.
    pub record: PathBuf,
    /// The document as written.
    pub doc: Value,
}

/// Where `hermetic docs` keeps what it generated last for `out`: beside it,
/// in `.hermetic/`. Commit it with the file, so the next run (yours or a
/// teammate's) can tell hand edits from generated text.
pub fn record_path(out: &Path) -> PathBuf {
    let dir = out.parent().unwrap_or(Path::new(""));
    let name = out
        .file_name()
        .map(PathBuf::from)
        .unwrap_or_else(|| "openapi.yaml".into());
    dir.join(".hermetic").join(name)
}

/// A name for the API the tests at `path` call: their collection's name,
/// or the folder's.
pub fn title_for(path: &Path) -> String {
    if let Some(root) = crate::bruno::find_root(path) {
        return crate::bruno::name(&root);
    }
    if let Some(root) = crate::toml_collection::find_root(path)
        && let Ok(Some(settings)) = crate::toml_collection::settings_for(&root)
        && let Some(name) = settings.name.filter(|n| !n.is_empty())
    {
        return name;
    }
    let dir = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent().map(PathBuf::from).unwrap_or_default()
    };
    std::fs::canonicalize(&dir)
        .ok()
        .and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "API".to_string())
}

/// Infers the document from `seen` and writes it to `out` (YAML, or JSON
/// if `out` ends in `.json`), merged with the file already there.
pub fn write(out: &Path, seen: &[Seen], title: &str) -> Result<Written> {
    let theirs = infer(seen, title);
    let record = record_path(out);
    let read = |path: &Path| -> Result<Option<Value>> {
        match std::fs::read_to_string(path) {
            Ok(text) => parse(path, &text)
                .with_context(|| format!("could not read {}", path.display()))
                .map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("could not read {}", path.display())),
        }
    };
    let ours = read(out)?;
    let merged = ours.is_some();
    let doc = match &ours {
        Some(ours) => merge(&read(&record)?.unwrap_or(Value::Null), ours, &theirs),
        None => theirs.clone(),
    };
    std::fs::write(out, render(out, &doc)?)
        .with_context(|| format!("could not write {}", out.display()))?;
    if let Some(dir) = record.parent() {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("could not make {}", dir.display()))?;
    }
    std::fs::write(&record, render(&record, &theirs)?)
        .with_context(|| format!("could not write {}", record.display()))?;
    let paths = doc["paths"].as_object().map_or(0, Map::len);
    let operations = doc["paths"].as_object().map_or(0, |p| {
        p.values().filter_map(Value::as_object).map(Map::len).sum()
    });
    Ok(Written {
        paths,
        operations,
        merged,
        record,
        doc,
    })
}

fn is_json(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
}

fn parse(path: &Path, text: &str) -> Result<Value> {
    Ok(if is_json(path) {
        serde_json::from_str(text)?
    } else {
        serde_yaml_ng::from_str(text)?
    })
}

fn render(path: &Path, doc: &Value) -> Result<String> {
    Ok(if is_json(path) {
        serde_json::to_string_pretty(doc)? + "\n"
    } else {
        serde_yaml_ng::to_string(doc)?
    })
}

/// One HTML page that shows the document with Redoc. It loads Redoc from
/// its CDN, so it needs the internet to open.
pub fn html(doc: &Value) -> String {
    let title = doc["info"]["title"].as_str().unwrap_or("API");
    let title = title
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    // `</script>` in a description must not end the script early.
    let spec = doc.to_string().replace("</", "<\\/");
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<style>body {{ margin: 0; }}</style>
</head>
<body>
<div id="redoc"></div>
<script src="https://cdn.redoc.ly/redoc/latest/bundles/redoc.standalone.js"></script>
<script>
Redoc.init({spec}, {{ hideDownloadButton: false }}, document.getElementById("redoc"));
</script>
</body>
</html>
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(name: &str, template: &str, method: &str, url: &str, status: u16, body: &str) -> Seen {
        Seen {
            name: name.into(),
            template: template.into(),
            method: method.into(),
            url: url.into(),
            request_headers: vec![("Accept".into(), "*/*".into())],
            request_body: None,
            status,
            response_headers: vec![("content-type".into(), "application/json".into())],
            response_body: body.into(),
            webhook: None,
            flow: Default::default(),
        }
    }

    #[test]
    fn paths_parameters_and_servers() {
        let mut create = seen(
            "Create user",
            "{{host}}/users",
            "POST",
            "http://localhost:3000/api/users",
            201,
            r#"{"id":42,"name":"Ada","email":"ada@example.com"}"#,
        );
        create.request_body = Some(r#"{"name":"Ada"}"#.into());
        create
            .request_headers
            .push(("Content-Type".into(), "application/json".into()));
        create
            .request_headers
            .push(("Authorization".into(), "Bearer abc".into()));
        create
            .request_headers
            .push(("X-Request-Id".into(), "r1".into()));
        let get = seen(
            "Get user",
            "{{host}}/users/{{user}}",
            "GET",
            "http://localhost:3000/api/users/42?expand=true",
            200,
            r#"{"id":42,"name":"Ada","email":null}"#,
        );
        // Written without a variable: 7 still reads as an id.
        let get2 = seen(
            "Get user again",
            "http://localhost:3000/api/users/7",
            "GET",
            "http://localhost:3000/api/users/7",
            404,
            r#"{"error":"not found"}"#,
        );
        let bruno = seen(
            "Order",
            "{{host}}/orders/:order",
            "GET",
            "http://localhost:3000/api/orders/9b2f1e4c-6a7d-4c1e-9f3a-2b8e5d7c1a90",
            200,
            r#"{"total":9.5,"items":[{"sku":"a"},{"sku":"b","qty":2}],"at":"2026-12-31T10:00:00Z"}"#,
        );
        let doc = infer(&[create, get, get2, bruno], "Shop");

        assert_eq!(doc["openapi"], "3.1.0");
        assert_eq!(
            doc["servers"],
            json!([{ "url": "http://localhost:3000/api" }])
        );
        let paths = doc["paths"].as_object().unwrap();
        let keys: Vec<&String> = paths.keys().collect();
        assert_eq!(
            keys,
            [
                "/users",
                "/users/{user}",
                "/users/{user_id}",
                "/orders/{order}"
            ]
        );

        let post = &doc["paths"]["/users"]["post"];
        assert_eq!(post["operationId"], "createUser");
        assert_eq!(post["tags"], json!(["users"]));
        assert_eq!(post["security"], json!([{ "bearerAuth": [] }]));
        assert_eq!(
            post["parameters"],
            json!([{ "name": "X-Request-Id", "in": "header", "required": true,
                     "schema": { "type": "string" }, "example": "r1" }])
        );
        assert_eq!(
            post["requestBody"]["content"]["application/json"]["schema"],
            json!({ "type": "object", "properties": { "name": { "type": "string" } }, "required": ["name"] })
        );
        let created = &post["responses"]["201"];
        assert_eq!(created["description"], "Created");
        assert_eq!(
            created["content"]["application/json"]["schema"]["properties"]["email"],
            json!({ "type": "string", "format": "email" })
        );

        let get = &doc["paths"]["/users/{user}"]["get"];
        assert_eq!(get["parameters"][0]["name"], "user");
        assert_eq!(get["parameters"][0]["schema"], json!({ "type": "integer" }));
        assert_eq!(get["parameters"][0]["example"], 42);
        assert_eq!(get["parameters"][1]["name"], "expand");
        assert_eq!(get["parameters"][1]["schema"], json!({ "type": "boolean" }));
        assert_eq!(
            get["responses"]["200"]["content"]["application/json"]["schema"]["properties"]["email"],
            json!({ "type": "null" })
        );
        assert_eq!(
            doc["paths"]["/users/{user_id}"]["get"]["responses"]["404"]["description"],
            "Not Found"
        );

        let order = &doc["paths"]["/orders/{order}"]["get"];
        assert_eq!(
            order["parameters"][0]["schema"],
            json!({ "type": "string", "format": "uuid" })
        );
        let schema = &order["responses"]["200"]["content"]["application/json"]["schema"];
        assert_eq!(schema["properties"]["total"], json!({ "type": "number" }));
        assert_eq!(schema["properties"]["at"]["format"], "date-time");
        assert_eq!(
            schema["properties"]["items"]["items"],
            json!({ "type": "object",
                    "properties": { "sku": { "type": "string" }, "qty": { "type": "integer" } },
                    "required": ["sku"] })
        );
        assert_eq!(
            doc["components"]["securitySchemes"]["bearerAuth"],
            json!({ "type": "http", "scheme": "bearer" })
        );
    }

    #[test]
    fn responses_merge_and_webhooks() {
        let a = seen(
            "List",
            "/items",
            "GET",
            "http://h/items",
            200,
            r#"[{"id":1,"tag":"x"}]"#,
        );
        let b = seen(
            "List",
            "/items",
            "GET",
            "http://h/items",
            200,
            r#"[{"id":2,"tag":null}]"#,
        );
        let mut c = seen("Pay", "/pay", "POST", "http://h/pay?api_key=k", 202, "");
        c.response_headers.clear();
        c.webhook = Some(SeenWebhook {
            method: "POST".into(),
            path: "/hooks/paid".into(),
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: r#"{"event":"paid"}"#.into(),
        });
        let mut d = seen(
            "Login",
            "/login",
            "POST",
            "http://h/login?session=s1",
            200,
            r#"{"token":"t0p","user":{"name":"a"}}"#,
        );
        d.request_body = Some(r#"{"user":"ada","password":"hunter2"}"#.into());
        d.request_headers
            .push(("X-Auth-Token".into(), "abc".into()));
        let doc = infer(&[a, b, c, d], "T");
        let text = doc.to_string();
        for secret in ["hunter2", "t0p", "abc", "s1"] {
            assert!(
                !text.contains(&format!("\"{secret}\"")),
                "{secret} in {text}"
            );
        }
        let login = &doc["paths"]["/login"]["post"];
        assert_eq!(
            login["requestBody"]["content"]["application/json"]["example"]["user"],
            "ada"
        );
        assert_eq!(
            login["responses"]["200"]["content"]["application/json"]["example"]["user"]["name"],
            "a"
        );
        let items = &doc["paths"]["/items"]["get"]["responses"]["200"]["content"]["application/json"]
            ["schema"]["items"];
        assert_eq!(
            items["properties"]["tag"],
            json!({ "type": ["string", "null"] })
        );
        assert_eq!(items["required"], json!(["id", "tag"]));
        let pay = &doc["paths"]["/pay"]["post"];
        assert_eq!(
            pay["responses"]["202"],
            json!({ "description": "Accepted" })
        );
        assert_eq!(pay["security"], json!([{ "apiKeyQuery": [] }]));
        assert!(pay.get("parameters").is_none());
        let hook = &doc["webhooks"]["hooks.paid"]["post"];
        assert_eq!(hook["summary"], "After Pay");
        assert_eq!(
            hook["requestBody"]["content"]["application/json"]["example"],
            json!({ "event": "paid" })
        );
    }

    #[test]
    fn hand_edits_are_kept() {
        let base = json!({ "info": { "title": "T", "description": "made" },
            "paths": { "/a": { "get": { "summary": "A", "parameters": [
                { "name": "q", "in": "query", "schema": { "type": "string" } } ] } } } });
        // Someone wrote a summary and a parameter description by hand.
        let ours = json!({ "info": { "title": "T", "description": "made" },
            "paths": { "/a": { "get": { "summary": "Lists the As", "parameters": [
                { "name": "q", "in": "query", "description": "Search", "schema": { "type": "string" } } ] } } } });
        // The API changed: q is an integer now, there's a new parameter and path.
        let theirs = json!({ "info": { "title": "T", "description": "made again" },
            "paths": { "/a": { "get": { "summary": "A", "parameters": [
                { "name": "q", "in": "query", "schema": { "type": "integer" } },
                { "name": "page", "in": "query", "schema": { "type": "integer" } } ] } },
                "/b": { "get": { "summary": "B" } } } });
        let merged = merge(&base, &ours, &theirs);
        assert_eq!(merged["info"]["description"], "made again");
        let get = &merged["paths"]["/a"]["get"];
        assert_eq!(get["summary"], "Lists the As");
        assert_eq!(get["parameters"][0]["description"], "Search");
        assert_eq!(get["parameters"][0]["schema"]["type"], "integer");
        assert_eq!(get["parameters"][1]["name"], "page");
        assert_eq!(merged["paths"]["/b"]["get"]["summary"], "B");

        // A path Hermetic no longer sees goes, unless someone edited it.
        let gone = merge(
            &base,
            &base,
            &json!({ "info": base["info"].clone(), "paths": {} }),
        );
        assert_eq!(gone["paths"], json!({}));

        // With no record of the last run, everything in the file stays.
        let first = merge(&Value::Null, &ours, &theirs);
        assert_eq!(
            first["paths"]["/a"]["get"]["parameters"][0]["schema"]["type"],
            "string"
        );
        assert_eq!(first["paths"]["/b"]["get"]["summary"], "B");
    }

    #[test]
    fn writes_and_merges_the_file() {
        let dir = std::env::temp_dir().join(format!("hermetic-docs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("openapi.yaml");
        let one = seen(
            "Get item",
            "/items/{{id}}",
            "GET",
            "http://h/items/1",
            200,
            r#"{"id":1}"#,
        );
        let written = write(&out, std::slice::from_ref(&one), "Items").unwrap();
        assert!(!written.merged);
        assert_eq!((written.paths, written.operations), (1, 1));
        assert!(dir.join(".hermetic/openapi.yaml").exists());

        // A hand-written description survives the next run; a new field
        // in the response arrives.
        let text = std::fs::read_to_string(&out).unwrap();
        let text = text.replace(
            "summary: Get item",
            "summary: Get item\n      description: One item, by id.",
        );
        std::fs::write(&out, text).unwrap();
        let two = seen(
            "Get item",
            "/items/{{id}}",
            "GET",
            "http://h/items/1",
            200,
            r#"{"id":1,"name":"a"}"#,
        );
        let written = write(&out, &[two], "Items").unwrap();
        assert!(written.merged);
        let doc: Value = serde_yaml_ng::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
        let get = &doc["paths"]["/items/{id}"]["get"];
        assert_eq!(get["description"], "One item, by id.");
        assert_eq!(
            get["responses"]["200"]["content"]["application/json"]["schema"]["properties"]["name"],
            json!({ "type": "string" })
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn page_shows_the_document() {
        let page = html(&json!({ "info": { "title": "A <b>", "description": "</script>" } }));
        assert!(page.contains("<title>A &lt;b&gt;</title>"));
        assert!(!page.contains("\"</script>\""));
        assert!(page.contains("redoc.standalone.js"));
    }
}
