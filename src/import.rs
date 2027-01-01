//! Importers: Postman collections (v2.0 and v2.1) and environments, and
//! OpenAPI 3 descriptions, into Bruno collections that Hermetic (and
//! Bruno) open as they are.
//!
//! Each importer builds a [`Collection`]; [`write`] writes it as a folder
//! of `.bru` files: `bruno.json`, `collection.bru` for what the whole
//! collection shares, a folder (with `folder.bru`) per folder, a `.bru`
//! per request, and `environments/`.
//!
//! Auth, bodies and variables are written with Bruno's own field names, so
//! Bruno opens the result too. Postman scripts are kept as they are:
//! Hermetic runs `pm.*` scripts itself.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::{Map, Value, json};

use crate::bru::BruFile;
use crate::bruno_edit::{BruRequest, Kv, set_pairs_by_key, set_rows, set_text};

/// A collection to write.
#[derive(Debug, Default)]
pub struct Collection {
    pub name: String,
    /// What every request shares.
    pub shared: Shared,
    pub items: Vec<Item>,
    pub envs: Vec<(String, Vec<Kv>)>,
    /// What couldn't be brought over, one line each.
    pub notes: Vec<String>,
}

/// Settings a collection or folder shares with the requests inside it.
#[derive(Debug, Default)]
pub struct Shared {
    pub headers: Vec<Kv>,
    pub vars: Vec<Kv>,
    /// "" for none given (a folder then inherits).
    pub auth_mode: String,
    pub auth: Vec<Kv>,
    pub script_pre: String,
    pub script_post: String,
    pub tests: String,
    pub docs: String,
}

#[derive(Debug)]
pub enum Item {
    Folder {
        name: String,
        shared: Box<Shared>,
        items: Vec<Item>,
    },
    Request(Box<Request>),
}

/// A request, with the multipart form rows BruRequest doesn't hold.
#[derive(Debug)]
pub struct Request {
    pub bru: BruRequest,
    pub multipart: Vec<Kv>,
}

pub(crate) fn kv(name: &str, value: &str) -> Kv {
    Kv {
        name: name.to_string(),
        value: value.to_string(),
        enabled: true,
        description: String::new(),
    }
}

pub(crate) fn blank(name: &str, method: &str, url: &str) -> BruRequest {
    BruRequest {
        name: name.to_string(),
        method: method.to_ascii_lowercase(),
        url: url.to_string(),
        params: Vec::new(),
        path_params: Vec::new(),
        headers: Vec::new(),
        body_mode: "none".into(),
        body: String::new(),
        graphql_vars: String::new(),
        form: Vec::new(),
        auth_mode: "inherit".into(),
        auth: Vec::new(),
        vars_pre: Vec::new(),
        vars_post: Vec::new(),
        asserts: Vec::new(),
        script_pre: String::new(),
        script_post: String::new(),
        tests: String::new(),
        docs: String::new(),
    }
}

/// What a file to import is.
#[derive(Debug, PartialEq)]
pub enum Kind {
    PostmanCollection,
    PostmanEnvironment,
    OpenApi,
    /// An Insomnia export (v4 JSON or v5 YAML).
    Insomnia,
    HoppscotchCollection,
    HoppscotchEnvironment,
    /// A HAR file: requests a browser or proxy recorded.
    Har,
}

/// Reads a file to import (JSON or YAML) and says what it is.
pub fn read(path: &Path) -> Result<(Kind, Value)> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("could not read {}", path.display()))?;
    let mut doc: Value = serde_yaml_ng::from_str(&text)
        .with_context(|| format!("{} is not JSON or YAML", path.display()))?;
    // Postman's API wraps an export in {"collection": ...}.
    if doc.get("info").is_none()
        && let Some(inner) = doc.get("collection").filter(|c| c.get("info").is_some())
    {
        doc = inner.clone();
    }
    let kind = if doc
        .get("openapi")
        .and_then(Value::as_str)
        .is_some_and(|v| v.starts_with('3'))
    {
        Kind::OpenApi
    } else if doc.get("swagger").is_some() {
        anyhow::bail!(
            "{} is Swagger 2.0: convert it to OpenAPI 3 first (for example with swagger2openapi)",
            path.display()
        );
    } else if doc
        .get("info")
        .and_then(|i| i.get("_postman_id").or(i.get("schema")))
        .is_some()
        || (doc.get("item").is_some() && doc.get("info").is_some())
    {
        Kind::PostmanCollection
    } else if doc.get("values").is_some_and(Value::is_array) {
        Kind::PostmanEnvironment
    } else if doc["_type"] == "export" && doc.get("resources").is_some() {
        Kind::Insomnia
    } else if doc["type"]
        .as_str()
        .is_some_and(|t| t.starts_with("collection.insomnia.rest/"))
    {
        if !doc["collection"].is_array() {
            anyhow::bail!(
                "{}: an Insomnia file with no collection in it",
                path.display()
            );
        }
        Kind::Insomnia
    } else if doc["type"]
        .as_str()
        .is_some_and(|t| t.contains("insomnia.rest/"))
    {
        anyhow::bail!(
            "{}: only Insomnia collections can be imported (this is a {})",
            path.display(),
            doc["type"].as_str().unwrap_or("")
        );
    } else if doc["log"]["entries"].is_array() {
        Kind::Har
    } else if first(&doc).is_some_and(|d| d["requests"].is_array() && d["folders"].is_array()) {
        Kind::HoppscotchCollection
    } else if first(&doc).is_some_and(|d| d["variables"].is_array() && d.get("name").is_some()) {
        Kind::HoppscotchEnvironment
    } else {
        anyhow::bail!(
            "{}: not a collection Hermetic can import (Postman, Insomnia, Hoppscotch, HAR or OpenAPI 3)",
            path.display()
        );
    };
    Ok((kind, doc))
}

/// The file itself, or the first of a list (Hoppscotch exports a list).
fn first(doc: &Value) -> Option<&Value> {
    match doc {
        Value::Array(items) => items.first(),
        Value::Object(_) => Some(doc),
        _ => None,
    }
}

/// True for environments, which join a collection rather than being one.
pub fn is_environment(kind: &Kind) -> bool {
    matches!(kind, Kind::PostmanEnvironment | Kind::HoppscotchEnvironment)
}

/// The environments in an environment file.
pub fn environments(kind: &Kind, doc: &Value) -> Vec<(String, Vec<Kv>)> {
    match kind {
        Kind::PostmanEnvironment => vec![postman_environment(doc)],
        Kind::HoppscotchEnvironment => crate::import_more::hoppscotch_environments(doc),
        _ => Vec::new(),
    }
}

/// The collection in a file that holds one (`path` names a HAR file's).
pub fn collection(kind: &Kind, doc: &Value, path: &Path) -> Result<Collection> {
    Ok(match kind {
        Kind::PostmanCollection => postman(doc),
        Kind::OpenApi => openapi(doc),
        Kind::Insomnia => crate::import_more::insomnia(doc),
        Kind::HoppscotchCollection => crate::import_more::hoppscotch(doc),
        Kind::Har => {
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("HAR");
            crate::import_more::har(doc, stem)
        }
        Kind::PostmanEnvironment | Kind::HoppscotchEnvironment => anyhow::bail!(
            "{} is an environment: import its collection first, then add it with `hermetic import`",
            path.display()
        ),
    })
}

// ---------------------------------------------------------------- Postman

/// A Postman collection (v2.0 or v2.1).
pub fn postman(doc: &Value) -> Collection {
    let mut c = Collection {
        name: text(&doc["info"]["name"]).unwrap_or_else(|| "Imported".into()),
        ..Default::default()
    };
    c.shared = postman_shared(doc, &mut c.notes, "the collection");
    c.shared.docs = description(&doc["info"]["description"]);
    for v in list(&doc["variable"]) {
        if let Some(key) = text(&v["key"]) {
            c.shared.vars.push(Kv {
                enabled: v["disabled"] != json!(true),
                ..kv(&key, &value_text(&v["value"]))
            });
        }
    }
    let mut notes = Vec::new();
    if !doc["item"].is_array() {
        notes.push("its `item` isn't a list, so it has no requests to import".into());
    }
    c.items = postman_items(&doc["item"], &mut notes, "");
    c.notes.extend(notes);
    c
}

/// A Postman environment export.
pub fn postman_environment(doc: &Value) -> (String, Vec<Kv>) {
    let name = text(&doc["name"]).unwrap_or_else(|| "imported".into());
    let vars = list(&doc["values"])
        .filter_map(|v| {
            let key = text(&v["key"])?;
            Some(Kv {
                enabled: v["enabled"] != json!(false),
                ..kv(&key, &value_text(&v["value"]))
            })
        })
        .collect();
    (name, vars)
}

fn postman_items(items: &Value, notes: &mut Vec<String>, at: &str) -> Vec<Item> {
    let mut out = Vec::new();
    for item in list(items) {
        let name = text(&item["name"]).unwrap_or_else(|| "Untitled".into());
        let here = if at.is_empty() {
            name.clone()
        } else {
            format!("{at} / {name}")
        };
        if item.get("item").is_some() {
            let shared = postman_shared(item, notes, &here);
            let mut shared = shared;
            shared.docs = description(&item["description"]);
            out.push(Item::Folder {
                name,
                shared: Box::new(shared),
                items: postman_items(&item["item"], notes, &here),
            });
        } else if let Some(request) = item.get("request") {
            out.push(Item::Request(Box::new(postman_request(
                &name, request, item, notes, &here,
            ))));
        }
    }
    out
}

/// Auth and scripts a Postman collection or folder sets.
fn postman_shared(node: &Value, notes: &mut Vec<String>, at: &str) -> Shared {
    let mut shared = Shared::default();
    if let Some(auth) = node.get("auth").filter(|a| !a.is_null()) {
        let (mode, rows) = postman_auth(auth, notes, at);
        shared.auth_mode = mode;
        shared.auth = rows;
    }
    let (pre, test) = postman_events(node);
    shared.script_pre = pre;
    shared.tests = test;
    shared
}

fn postman_events(node: &Value) -> (String, String) {
    let mut pre = String::new();
    let mut test = String::new();
    for event in list(&node["event"]) {
        let exec = &event["script"]["exec"];
        let code = match exec {
            Value::Array(lines) => lines
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("\n"),
            Value::String(s) => s.clone(),
            _ => String::new(),
        };
        if code.trim().is_empty() {
            continue;
        }
        match event["listen"].as_str() {
            Some("prerequest") => pre = code,
            Some("test") => test = code,
            _ => {}
        }
    }
    (pre, test)
}

fn postman_auth(auth: &Value, notes: &mut Vec<String>, at: &str) -> (String, Vec<Kv>) {
    let kind = auth["type"].as_str().unwrap_or("noauth");
    // v2.1 keeps each mode's fields as [{key, value}], v2.0 as an object.
    let field = |name: &str| -> String {
        match &auth[kind] {
            Value::Array(rows) => rows
                .iter()
                .find(|r| r["key"] == name)
                .map(|r| value_text(&r["value"]))
                .unwrap_or_default(),
            Value::Object(map) => map.get(name).map(value_text).unwrap_or_default(),
            _ => String::new(),
        }
    };
    match kind {
        "noauth" => ("none".into(), Vec::new()),
        "bearer" => ("bearer".into(), vec![kv("token", &field("token"))]),
        "basic" => (
            "basic".into(),
            vec![
                kv("username", &field("username")),
                kv("password", &field("password")),
            ],
        ),
        "apikey" => {
            let placement = if field("in") == "query" {
                "queryparams"
            } else {
                "header"
            };
            (
                "apikey".into(),
                vec![
                    kv("key", &field("key")),
                    kv("value", &field("value")),
                    kv("placement", placement),
                ],
            )
        }
        "digest" => (
            "digest".into(),
            vec![
                kv("username", &field("username")),
                kv("password", &field("password")),
            ],
        ),
        "awsv4" => (
            "awsv4".into(),
            vec![
                kv("accessKeyId", &field("accessKey")),
                kv("secretAccessKey", &field("secretKey")),
                kv("sessionToken", &field("sessionToken")),
                kv("service", &field("service")),
                kv("region", &field("region")),
                kv("profileName", ""),
            ],
        ),
        "oauth2" => {
            let raw_grant = field("grant_type");
            let grant = match raw_grant.as_str() {
                "password_credentials" => "password",
                "client_credentials" | "" => "client_credentials",
                "authorization_code" | "authorization_code_with_pkce" => "authorization_code",
                other => {
                    notes.push(format!("{at}: OAuth 2 {other} grant imported, but Hermetic runs only the authorization code, client credentials and password grants"));
                    other
                }
            }
            .to_string();
            let mut rows = vec![
                kv("grant_type", &grant),
                kv("access_token_url", &field("accessTokenUrl")),
                kv("username", &field("username")),
                kv("password", &field("password")),
                kv("client_id", &field("clientId")),
                kv("client_secret", &field("clientSecret")),
                kv("scope", &field("scope")),
            ];
            if grant == "authorization_code" {
                let callback = local_callback(&field("redirect_uri"), notes, at);
                rows.push(kv("authorization_url", &field("authUrl")));
                rows.push(kv("callback_url", &callback));
                rows.push(kv("state", &field("state")));
                let pkce = raw_grant == "authorization_code_with_pkce";
                rows.push(kv("pkce", if pkce { "true" } else { "false" }));
            }
            ("oauth2".into(), rows)
        }
        other => {
            notes.push(format!("{at}: {other} auth isn't imported"));
            ("none".into(), Vec::new())
        }
    }
}

/// A sign-in callback Hermetic can listen on: the one given if it's on
/// this machine, else a local one (noted, to register with the provider).
pub(crate) fn local_callback(given: &str, notes: &mut Vec<String>, at: &str) -> String {
    const LOCAL: &str = "http://127.0.0.1:7777/callback";
    let local = url::Url::parse(given).is_ok_and(|u| {
        u.scheme() == "http" && matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
    });
    if local {
        return given.to_string();
    }
    if !given.is_empty() {
        notes.push(format!(
            "{at}: the OAuth 2 callback {given} became {LOCAL}, where Hermetic catches the sign-in: register it with the provider"
        ));
    }
    LOCAL.to_string()
}

fn postman_request(
    name: &str,
    request: &Value,
    item: &Value,
    notes: &mut Vec<String>,
    at: &str,
) -> Request {
    // A request can be just its URL.
    if let Some(url) = request.as_str() {
        return Request {
            bru: blank(name, "get", url),
            multipart: Vec::new(),
        };
    }
    // Postman sends a request with no method as a GET.
    let method = request["method"]
        .as_str()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or("GET");
    let url = &request["url"];
    let raw = match url {
        Value::String(s) => s.clone(),
        _ => text(&url["raw"]).unwrap_or_else(|| postman_url(url)),
    };
    let mut r = blank(name, method, &raw);
    for q in list(&url["query"]) {
        if let Some(key) = text(&q["key"]) {
            r.params.push(Kv {
                enabled: q["disabled"] != json!(true),
                description: description(&q["description"]),
                ..kv(&key, &value_text(&q["value"]))
            });
        }
    }
    // Bruno's URL holds only the query parameters that are on.
    if r.params.iter().any(|p| !p.enabled) {
        let base = r.url.split('?').next().unwrap_or("").to_string();
        let on: Vec<String> = r
            .params
            .iter()
            .filter(|p| p.enabled)
            .map(|p| format!("{}={}", p.name, p.value))
            .collect();
        r.url = if on.is_empty() {
            base
        } else {
            format!("{base}?{}", on.join("&"))
        };
    }
    for v in list(&url["variable"]) {
        if let Some(key) = text(&v["key"]) {
            r.path_params.push(Kv {
                description: description(&v["description"]),
                ..kv(&key, &value_text(&v["value"]))
            });
        }
    }
    for h in list(&request["header"]) {
        if let Some(key) = text(&h["key"]) {
            r.headers.push(Kv {
                enabled: h["disabled"] != json!(true),
                description: description(&h["description"]),
                ..kv(&key, &value_text(&h["value"]))
            });
        }
    }
    let mut multipart = Vec::new();
    let body = &request["body"];
    match body["mode"].as_str() {
        Some("raw") => {
            let language = body["options"]["raw"]["language"].as_str().unwrap_or("");
            let text_body = value_text(&body["raw"]);
            let json_like = serde_json::from_str::<Value>(&text_body).is_ok();
            r.body_mode = match language {
                "json" => "json",
                "xml" | "html" => "xml",
                "" if json_like => "json",
                _ => "text",
            }
            .into();
            r.body = text_body;
        }
        Some("urlencoded") => {
            r.body_mode = "formUrlEncoded".into();
            r.form = form_rows(&body["urlencoded"]);
        }
        Some("formdata") => {
            r.body_mode = "multipartForm".into();
            for row in list(&body["formdata"]) {
                if row["type"] == "file" {
                    notes.push(format!(
                        "{at}: the file field {:?} isn't imported",
                        value_text(&row["key"])
                    ));
                    continue;
                }
                if let Some(key) = text(&row["key"]) {
                    multipart.push(Kv {
                        enabled: row["disabled"] != json!(true),
                        ..kv(&key, &value_text(&row["value"]))
                    });
                }
            }
        }
        Some("graphql") => {
            r.body_mode = "graphql".into();
            r.body = value_text(&body["graphql"]["query"]);
            r.graphql_vars = value_text(&body["graphql"]["variables"]);
        }
        Some("file") => notes.push(format!("{at}: a file body isn't imported")),
        _ => {}
    }
    if let Some(auth) = request.get("auth").filter(|a| !a.is_null()) {
        let (mode, rows) = postman_auth(auth, notes, at);
        r.auth_mode = mode;
        r.auth = rows;
    }
    let (pre, test) = postman_events(item);
    r.script_pre = pre;
    r.tests = test;
    r.docs = description(&request["description"]);
    Request { bru: r, multipart }
}

/// A URL from Postman's parts, when it has no `raw`.
fn postman_url(url: &Value) -> String {
    let join = |v: &Value, sep: &str| match v {
        Value::Array(parts) => parts.iter().map(value_text).collect::<Vec<_>>().join(sep),
        other => value_text(other),
    };
    let mut out = String::new();
    if let Some(protocol) = text(&url["protocol"]) {
        out.push_str(&protocol);
        out.push_str("://");
    }
    out.push_str(&join(&url["host"], "."));
    let path = join(&url["path"], "/");
    if !path.is_empty() {
        out.push('/');
        out.push_str(&path);
    }
    out
}

fn form_rows(rows: &Value) -> Vec<Kv> {
    list(rows)
        .filter_map(|row| {
            let key = text(&row["key"])?;
            Some(Kv {
                enabled: row["disabled"] != json!(true),
                description: description(&row["description"]),
                ..kv(&key, &value_text(&row["value"]))
            })
        })
        .collect()
}

// ---------------------------------------------------------------- OpenAPI

/// An OpenAPI 3 description: a request per operation, in a folder per
/// tag, with `{{baseUrl}}` for the server.
pub fn openapi(doc: &Value) -> Collection {
    let mut c = Collection {
        name: text(&doc["info"]["title"]).unwrap_or_else(|| "Imported API".into()),
        ..Default::default()
    };
    c.shared.docs = description(&doc["info"]["description"]);
    let servers: Vec<(String, String)> = list(&doc["servers"])
        .filter_map(|s| {
            let url = server_url(s)?;
            let name = text(&s["description"]).unwrap_or_else(|| url.clone());
            Some((name, url))
        })
        .collect();
    c.shared.vars.push(kv(
        "baseUrl",
        servers.first().map_or("http://localhost", |s| s.1.as_str()),
    ));
    if servers.len() > 1 {
        for (name, url) in &servers {
            c.envs.push((name.clone(), vec![kv("baseUrl", url)]));
        }
    }
    // Security the whole API uses goes on the collection.
    let schemes = &doc["components"]["securitySchemes"];
    if let Some((mode, rows)) = security(doc, &doc["security"], schemes, &mut c.notes) {
        c.shared.auth_mode = mode;
        c.shared.auth = rows;
    }

    let mut folders: Vec<(String, Vec<Item>)> = Vec::new();
    let mut root: Vec<Item> = Vec::new();
    let methods = [
        "get", "post", "put", "patch", "delete", "head", "options", "trace",
    ];
    for (path, item) in doc["paths"].as_object().into_iter().flatten() {
        if let Some(elsewhere) = item
            .get("$ref")
            .and_then(Value::as_str)
            .filter(|r| !r.starts_with('#'))
        {
            c.notes.push(format!(
                "{path} is in another file ({elsewhere}), which isn't imported"
            ));
            continue;
        }
        let item = resolve(doc, item);
        for method in methods {
            let Some(op) = item.get(method).map(|o| resolve(doc, o)) else {
                continue;
            };
            let request = openapi_request(doc, path, method, item, op, schemes, &mut c.notes);
            let tag = op["tags"]
                .get(0)
                .and_then(Value::as_str)
                .map(str::to_string);
            match tag {
                Some(tag) => match folders.iter_mut().find(|(t, _)| *t == tag) {
                    Some((_, items)) => items.push(request),
                    None => folders.push((tag, vec![request])),
                },
                None => root.push(request),
            }
        }
    }
    let tag_docs = |tag: &str| {
        list(&doc["tags"])
            .find(|t| t["name"] == tag)
            .map(|t| description(&t["description"]))
            .unwrap_or_default()
    };
    c.items = folders
        .into_iter()
        .map(|(name, items)| Item::Folder {
            shared: Box::new(Shared {
                docs: tag_docs(&name),
                ..Default::default()
            }),
            name,
            items,
        })
        .chain(root)
        .collect();
    c
}

/// A server's URL with its variables filled in from their defaults.
fn server_url(server: &Value) -> Option<String> {
    let mut url = text(&server["url"])?;
    for (name, var) in server["variables"].as_object().into_iter().flatten() {
        url = url.replace(&format!("{{{name}}}"), &value_text(&var["default"]));
    }
    Some(url.trim_end_matches('/').to_string())
}

fn openapi_request(
    doc: &Value,
    path: &str,
    method: &str,
    item: &Value,
    op: &Value,
    schemes: &Value,
    notes: &mut Vec<String>,
) -> Item {
    let name = text(&op["summary"])
        .or_else(|| text(&op["operationId"]))
        .unwrap_or_else(|| format!("{} {path}", method.to_ascii_uppercase()));
    // /users/{id} is /users/:id in Bruno.
    let mut bruno_path = String::new();
    let mut rest = path;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            break;
        };
        bruno_path.push_str(&rest[..open]);
        bruno_path.push(':');
        bruno_path.push_str(&rest[open + 1..open + close]);
        rest = &rest[open + close + 1..];
    }
    bruno_path.push_str(rest);
    let mut r = blank(&name, method, &format!("{{{{baseUrl}}}}{bruno_path}"));
    let params = list(&item["parameters"]).chain(list(&op["parameters"]));
    for p in params {
        let p = resolve(doc, p);
        let Some(pname) = text(&p["name"]) else {
            continue;
        };
        let example = param_example(doc, p);
        let row = Kv {
            enabled: p["required"] == json!(true) || p["in"] == "path",
            description: description(&p["description"]),
            ..kv(&pname, &example)
        };
        match p["in"].as_str() {
            Some("path") => {
                // An operation's own parameter replaces the path item's.
                r.path_params.retain(|k| k.name != pname);
                r.path_params.push(row);
            }
            Some("query") => {
                r.params.retain(|k| k.name != pname);
                r.params.push(row);
            }
            Some("header") => {
                r.headers.retain(|k| !k.name.eq_ignore_ascii_case(&pname));
                r.headers.push(row);
            }
            _ => {}
        }
    }
    let on: Vec<String> = r
        .params
        .iter()
        .filter(|p| p.enabled)
        .map(|p| format!("{}={}", p.name, p.value))
        .collect();
    if !on.is_empty() {
        r.url = format!("{}?{}", r.url, on.join("&"));
    }
    let mut multipart = Vec::new();
    let body = resolve(doc, &op["requestBody"]);
    if let Some(content) = body["content"].as_object() {
        let pick = |k: &str| content.iter().find(|(key, _)| key.contains(k));
        if let Some((kind, media)) = pick("json") {
            r.body_mode = "json".into();
            let example = media_example(doc, media);
            r.body = serde_json::to_string_pretty(&example).unwrap_or_default();
            if kind != "application/json" {
                r.headers.push(kv("Content-Type", kind));
            }
        } else if let Some((_, media)) = pick("x-www-form-urlencoded") {
            r.body_mode = "formUrlEncoded".into();
            r.form = object_rows(&media_example(doc, media));
        } else if let Some((_, media)) = pick("multipart/form-data") {
            r.body_mode = "multipartForm".into();
            multipart = object_rows(&media_example(doc, media));
        } else if let Some((kind, media)) = pick("xml") {
            r.body_mode = "xml".into();
            r.body = media["example"].as_str().unwrap_or("").to_string();
            r.headers.push(kv("Content-Type", kind));
        } else if let Some((kind, media)) = content.iter().next() {
            r.body_mode = "text".into();
            r.body = media["example"].as_str().unwrap_or("").to_string();
            r.headers.push(kv("Content-Type", kind));
        }
    }
    if op.get("security").is_some() {
        match security(doc, &op["security"], schemes, notes) {
            Some((mode, rows)) => {
                r.auth_mode = mode;
                r.auth = rows;
            }
            None => r.auth_mode = "none".into(),
        }
    }
    let mut docs = description(&op["description"]);
    if op["deprecated"] == json!(true) {
        docs = format!("**Deprecated.** {docs}").trim().to_string();
    }
    r.docs = docs;
    Item::Request(Box::new(Request { bru: r, multipart }))
}

/// The auth a `security` list asks for (its first scheme Hermetic knows),
/// with placeholders for the secrets: `{{token}}`, `{{username}}`...
fn security(
    doc: &Value,
    list_of: &Value,
    schemes: &Value,
    notes: &mut Vec<String>,
) -> Option<(String, Vec<Kv>)> {
    for requirement in list(list_of) {
        for name in requirement.as_object().into_iter().flat_map(|m| m.keys()) {
            let scheme = resolve(doc, &schemes[name]);
            let kind = scheme["type"].as_str().unwrap_or("");
            let http = scheme["scheme"].as_str().unwrap_or("").to_ascii_lowercase();
            let found = match (kind, http.as_str()) {
                ("http", "bearer") => Some(("bearer", vec![kv("token", "{{token}}")])),
                ("http", "basic") => Some((
                    "basic",
                    vec![
                        kv("username", "{{username}}"),
                        kv("password", "{{password}}"),
                    ],
                )),
                ("http", "digest") => Some((
                    "digest",
                    vec![
                        kv("username", "{{username}}"),
                        kv("password", "{{password}}"),
                    ],
                )),
                ("apiKey", _) if scheme["in"] != "cookie" => {
                    let key = text(&scheme["name"]).unwrap_or_else(|| "X-API-Key".into());
                    let placement = if scheme["in"] == "query" {
                        "queryparams"
                    } else {
                        "header"
                    };
                    Some((
                        "apikey",
                        vec![
                            kv("key", &key),
                            kv("value", "{{apiKey}}"),
                            kv("placement", placement),
                        ],
                    ))
                }
                ("oauth2", _) => {
                    let flows = &scheme["flows"];
                    let (grant, flow) = if flows.get("clientCredentials").is_some() {
                        ("client_credentials", &flows["clientCredentials"])
                    } else if flows.get("password").is_some() {
                        ("password", &flows["password"])
                    } else {
                        notes.push(format!("the {name} OAuth 2 scheme uses a browser flow, which Hermetic doesn't run yet"));
                        continue;
                    };
                    let scopes: Vec<&String> = flow["scopes"]
                        .as_object()
                        .into_iter()
                        .flat_map(|s| s.keys())
                        .collect();
                    let scopes: Vec<&str> = scopes.iter().map(|s| s.as_str()).collect();
                    Some((
                        "oauth2",
                        vec![
                            kv("grant_type", grant),
                            kv("access_token_url", flow["tokenUrl"].as_str().unwrap_or("")),
                            kv(
                                "username",
                                if grant == "password" {
                                    "{{username}}"
                                } else {
                                    ""
                                },
                            ),
                            kv(
                                "password",
                                if grant == "password" {
                                    "{{password}}"
                                } else {
                                    ""
                                },
                            ),
                            kv("client_id", "{{clientId}}"),
                            kv("client_secret", "{{clientSecret}}"),
                            kv("scope", &scopes.join(" ")),
                        ],
                    ))
                }
                _ => None,
            };
            if let Some((mode, rows)) = found {
                return Some((mode.to_string(), rows));
            }
            notes.push(format!("the {name} security scheme isn't imported"));
        }
    }
    None
}

fn param_example(doc: &Value, p: &Value) -> String {
    if let Some(e) = p.get("example") {
        return value_text(e);
    }
    if let Some(e) = p["examples"].as_object().and_then(|m| m.values().next()) {
        return value_text(&resolve(doc, e)["value"]);
    }
    let schema = resolve(doc, &p["schema"]);
    match schema.get("example").or(schema.get("default")) {
        Some(v) => value_text(v),
        None => match schema.get("enum").and_then(|e| e.get(0)) {
            Some(v) => value_text(v),
            None => String::new(),
        },
    }
}

pub(crate) fn media_example(doc: &Value, media: &Value) -> Value {
    if let Some(e) = media.get("example") {
        return e.clone();
    }
    if let Some(e) = media["examples"]
        .as_object()
        .and_then(|m| m.values().next())
    {
        return resolve(doc, e)["value"].clone();
    }
    sample(doc, &media["schema"], 0)
}

/// An example value for a schema: its own example or default, or one
/// made from its type.
fn sample(doc: &Value, schema: &Value, depth: usize) -> Value {
    let s = resolve(doc, schema);
    if depth > 8 {
        return Value::Null;
    }
    if let Some(v) = s.get("example").or(s.get("default")).or(s.get("const")) {
        return v.clone();
    }
    if let Some(v) = s.get("examples").and_then(|e| e.get(0)) {
        return v.clone();
    }
    if let Some(v) = s.get("enum").and_then(|e| e.get(0)) {
        return v.clone();
    }
    for key in ["allOf"] {
        if let Some(list) = s[key].as_array() {
            let mut merged = Map::new();
            for sub in list {
                if let Value::Object(m) = sample(doc, sub, depth + 1) {
                    merged.extend(m);
                }
            }
            return Value::Object(merged);
        }
    }
    for key in ["oneOf", "anyOf"] {
        if let Some(first) = s[key].get(0) {
            return sample(doc, first, depth + 1);
        }
    }
    let kind = match &s["type"] {
        Value::Array(types) => types
            .iter()
            .filter_map(Value::as_str)
            .find(|t| *t != "null")
            .unwrap_or("null"),
        Value::String(t) => t.as_str(),
        _ if s.get("properties").is_some() => "object",
        _ => "",
    };
    match kind {
        "object" => Value::Object(
            s["properties"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| (k.clone(), sample(doc, v, depth + 1)))
                .collect(),
        ),
        "array" => json!([sample(doc, &s["items"], depth + 1)]),
        "integer" => json!(0),
        "number" => json!(0.0),
        "boolean" => json!(false),
        "string" => json!(match s["format"].as_str() {
            Some("date-time") => "2026-01-01T00:00:00Z",
            Some("date") => "2026-01-01",
            Some("email") => "user@example.com",
            Some("uuid") => "00000000-0000-0000-0000-000000000000",
            Some("uri") | Some("url") => "https://example.com",
            _ => "",
        }),
        _ => Value::Null,
    }
}

fn object_rows(value: &Value) -> Vec<Kv> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| kv(k, &value_text(v)))
        .collect()
}

fn resolve<'a>(doc: &'a Value, mut value: &'a Value) -> &'a Value {
    for _ in 0..32 {
        match value
            .get("$ref")
            .and_then(Value::as_str)
            .and_then(|r| r.strip_prefix('#'))
        {
            Some(pointer) => match doc.pointer(pointer) {
                Some(target) => value = target,
                None => return value,
            },
            None => return value,
        }
    }
    value
}

// ---------------------------------------------------------------- helpers

pub(crate) fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

pub(crate) fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_string).filter(|s| !s.is_empty())
}

/// A value as a Bruno value: text as it is, anything else as JSON.
pub(crate) fn value_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// A description, which Postman may write as `{content, type}`.
pub(crate) fn description(value: &Value) -> String {
    match value {
        Value::String(s) => s.trim().to_string(),
        Value::Object(m) => m
            .get("content")
            .map(value_text)
            .unwrap_or_default()
            .trim()
            .to_string(),
        _ => String::new(),
    }
}

// ---------------------------------------------------------------- writing

/// What [`write`] made.
#[derive(Debug, Default, PartialEq)]
pub struct Written {
    pub requests: usize,
    pub folders: usize,
    pub environments: usize,
}

/// A file or folder name made from a request's or folder's name.
fn file_stem(name: &str) -> String {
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
    let stem = stem.trim().trim_end_matches('.').to_string();
    if stem.is_empty() {
        "untitled".into()
    } else {
        stem
    }
}

fn unique(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let name = |n: usize| {
        let base = if n == 1 {
            stem.to_string()
        } else {
            format!("{stem} {n}")
        };
        if ext.is_empty() {
            base
        } else {
            format!("{base}.{ext}")
        }
    };
    let mut n = 1;
    while dir.join(name(n)).exists() {
        n += 1;
    }
    dir.join(name(n))
}

fn shared_file(file: &mut BruFile, shared: &Shared, top: bool) {
    set_rows(file, "headers", &shared.headers);
    if !shared.auth_mode.is_empty() {
        set_pairs_by_key(file, "auth", &[("mode", &shared.auth_mode)]);
        if !matches!(shared.auth_mode.as_str(), "none" | "inherit") {
            set_rows(file, &format!("auth:{}", shared.auth_mode), &shared.auth);
        }
    } else if !top {
        set_pairs_by_key(file, "auth", &[("mode", "inherit")]);
    }
    set_rows(file, "vars:pre-request", &shared.vars);
    set_text(file, "script:pre-request", &shared.script_pre);
    set_text(file, "script:post-response", &shared.script_post);
    set_text(file, "tests", &shared.tests);
    set_text(file, "docs", &shared.docs);
}

/// What [`import_file`] made.
#[derive(Debug)]
pub struct Imported {
    /// The new collection's folder.
    pub root: PathBuf,
    pub written: Written,
    pub notes: Vec<String>,
}

/// Imports one Postman collection or OpenAPI file into a new folder in
/// `parent`, named after the collection.
pub fn import_file(path: &Path, parent: &Path) -> Result<Imported> {
    let (kind, doc) = read(path)?;
    let c = collection(&kind, &doc, path)?;
    let root = unique(parent, &file_stem(&c.name), "");
    let written = write(&c, &root)?;
    Ok(Imported {
        root,
        written,
        notes: c.notes,
    })
}

/// Adds environments to the Bruno collection in `dir`.
pub fn write_envs(envs: &[(String, Vec<Kv>)], dir: &Path) -> Result<usize> {
    if !dir.join(crate::bruno::MARKER).exists() {
        anyhow::bail!(
            "{} isn't a Bruno collection (no bruno.json): give a collection to import with the environments",
            dir.display()
        );
    }
    let envs_dir = dir.join("environments");
    std::fs::create_dir_all(&envs_dir)?;
    for (name, vars) in envs {
        let mut file = BruFile::default();
        set_rows(&mut file, "vars", vars);
        std::fs::write(unique(&envs_dir, &file_stem(name), "bru"), file.to_bru())?;
    }
    Ok(envs.len())
}

/// Writes the collection as a new Bruno collection in `dir`, which must
/// not exist yet or be empty.
pub fn write(c: &Collection, dir: &Path) -> Result<Written> {
    if dir.exists() && std::fs::read_dir(dir)?.next().is_some() {
        anyhow::bail!("{} isn't empty: import into a new folder", dir.display());
    }
    std::fs::create_dir_all(dir).with_context(|| format!("could not make {}", dir.display()))?;
    let marker = json!({
        "version": "1",
        "name": c.name,
        "type": "collection",
        "ignore": ["node_modules", ".git"],
    });
    std::fs::write(
        dir.join("bruno.json"),
        serde_json::to_string_pretty(&marker)? + "\n",
    )?;
    let mut top = BruFile::default();
    shared_file(&mut top, &c.shared, true);
    if !top.blocks.is_empty() {
        std::fs::write(dir.join("collection.bru"), top.to_bru())?;
    }
    let mut written = Written::default();
    if !c.envs.is_empty() {
        written.environments = write_envs(&c.envs, dir)?;
    }
    write_items(&c.items, dir, &mut written)?;
    Ok(written)
}

fn write_items(items: &[Item], dir: &Path, written: &mut Written) -> Result<()> {
    for (i, item) in items.iter().enumerate() {
        let seq = (i + 1).to_string();
        match item {
            Item::Folder {
                name,
                shared,
                items,
            } => {
                let path = unique(dir, &file_stem(name), "");
                std::fs::create_dir_all(&path)?;
                let mut file = BruFile::default();
                set_pairs_by_key(&mut file, "meta", &[("name", name), ("seq", &seq)]);
                shared_file(&mut file, shared, false);
                std::fs::write(path.join("folder.bru"), file.to_bru())?;
                written.folders += 1;
                write_items(items, &path, written)?;
            }
            Item::Request(request) => {
                let mut file = BruRequest::new_file(&request.bru.name, (i + 1) as u32);
                request.bru.apply(&mut file);
                if request.bru.body_mode == "multipartForm" {
                    set_rows(&mut file, "body:multipart-form", &request.multipart);
                }
                let path = unique(dir, &file_stem(&request.bru.name), "bru");
                std::fs::write(&path, file.to_bru())
                    .with_context(|| format!("could not write {}", path.display()))?;
                written.requests += 1;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hermetic-import-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn postman_collection() {
        let doc = json!({
            "info": { "name": "Shop", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json" },
            "auth": { "type": "bearer", "bearer": [{ "key": "token", "value": "{{token}}" }] },
            "variable": [{ "key": "host", "value": "http://localhost:3000" }],
            "item": [
                { "name": "Users", "item": [
                    { "name": "Create user",
                      "event": [{ "listen": "test", "script": { "exec": ["pm.test(\"ok\", () => pm.response.to.have.status(201));"] } }],
                      "request": {
                        "method": "POST",
                        "header": [{ "key": "X-App", "value": "hermetic" }, { "key": "X-Off", "value": "1", "disabled": true }],
                        "body": { "mode": "raw", "raw": "{\"name\":\"Ada\"}", "options": { "raw": { "language": "json" } } },
                        "url": { "raw": "{{host}}/users?verbose=1", "query": [{ "key": "verbose", "value": "1" }, { "key": "debug", "value": "true", "disabled": true }] }
                      } },
                    { "name": "Get user", "request": {
                        "method": "GET",
                        "auth": { "type": "noauth" },
                        "url": { "raw": "{{host}}/users/:id", "variable": [{ "key": "id", "value": "42" }] } } }
                ] },
                { "name": "Login", "request": {
                    "method": "POST",
                    "body": { "mode": "urlencoded", "urlencoded": [{ "key": "user", "value": "ada" }] },
                    "url": "{{host}}/login" } }
            ]
        });
        let c = postman(&doc);
        let dir = temp("postman");
        let written = write(&c, &dir).unwrap();
        assert_eq!(
            written,
            Written {
                requests: 3,
                folders: 1,
                environments: 0
            }
        );
        let read = |p: &str| std::fs::read_to_string(dir.join(p)).unwrap();
        assert!(read("bruno.json").contains("\"name\": \"Shop\""));
        let top = read("collection.bru");
        assert!(top.contains("auth {\n  mode: bearer\n}"), "{top}");
        assert!(
            top.contains("auth:bearer {\n  token: {{token}}\n}"),
            "{top}"
        );
        assert!(
            top.contains("vars:pre-request {\n  host: http://localhost:3000\n}"),
            "{top}"
        );
        assert!(read("Users/folder.bru").contains("name: Users"));
        let create = read("Users/Create user.bru");
        assert!(
            create.contains(
                "post {\n  url: {{host}}/users?verbose=1\n  body: json\n  auth: inherit\n}"
            ),
            "{create}"
        );
        assert!(
            create.contains("params:query {\n  verbose: 1\n  ~debug: true\n}"),
            "{create}"
        );
        assert!(
            create.contains("headers {\n  X-App: hermetic\n  ~X-Off: 1\n}"),
            "{create}"
        );
        assert!(
            create.contains("body:json {\n  {\"name\":\"Ada\"}\n}"),
            "{create}"
        );
        assert!(create.contains("tests {\n  pm.test("), "{create}");
        let get = read("Users/Get user.bru");
        assert!(get.contains("auth: none"), "{get}");
        assert!(get.contains("params:path {\n  id: 42\n}"), "{get}");
        assert!(read("Login.bru").contains("body:form-urlencoded {\n  user: ada\n}"));

        // Hermetic loads what it wrote.
        let file = crate::testfile::TestFile::load_any(&dir).unwrap();
        assert_eq!(file.tests.len(), 3);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn postman_environment_file() {
        let doc = json!({ "name": "Local", "values": [
            { "key": "host", "value": "http://localhost:3000", "enabled": true },
            { "key": "old", "value": "x", "enabled": false } ] });
        let (name, vars) = postman_environment(&doc);
        assert_eq!(name, "Local");
        assert_eq!(vars[0].value, "http://localhost:3000");
        assert!(!vars[1].enabled);
    }

    #[test]
    fn openapi_description() {
        let doc: Value = serde_yaml_ng::from_str(
            r##"
openapi: 3.0.3
info: { title: Pets }
servers:
  - url: https://api.example.com/v1
    description: Production
  - url: http://localhost:{port}/v1
    description: Local
    variables: { port: { default: "8080" } }
security: [ { bearer: [] } ]
tags: [ { name: pets, description: Everything about pets } ]
paths:
  /pets/{petId}:
    parameters:
      - { name: petId, in: path, required: true, schema: { type: integer, example: 7 } }
    get:
      tags: [pets]
      summary: Get a pet
      parameters:
        - { name: fields, in: query, schema: { type: string, default: name } }
        - { name: X-Trace, in: header, required: true, schema: { type: string } }
  /pets:
    post:
      tags: [pets]
      operationId: createPet
      requestBody:
        content:
          application/json:
            schema: { $ref: "#/components/schemas/Pet" }
  /health:
    get:
      security: []
      responses: { "200": { description: ok } }
components:
  securitySchemes:
    bearer: { type: http, scheme: bearer }
  schemas:
    Pet:
      type: object
      properties:
        name: { type: string, example: Rex }
        age: { type: integer }
        born: { type: string, format: date }
"##,
        )
        .unwrap();
        let c = openapi(&doc);
        assert_eq!(c.name, "Pets");
        assert_eq!(c.envs.len(), 2);
        assert_eq!(c.envs[1].1[0].value, "http://localhost:8080/v1");
        let dir = temp("openapi");
        let written = write(&c, &dir).unwrap();
        assert_eq!(
            written,
            Written {
                requests: 3,
                folders: 1,
                environments: 2
            }
        );
        let read = |p: &str| std::fs::read_to_string(dir.join(p)).unwrap();
        let top = read("collection.bru");
        assert!(top.contains("baseUrl: https://api.example.com/v1"), "{top}");
        assert!(
            top.contains("auth:bearer {\n  token: {{token}}\n}"),
            "{top}"
        );
        assert!(read("pets/folder.bru").contains("Everything about pets"));
        let get = read("pets/Get a pet.bru");
        assert!(get.contains("url: {{baseUrl}}/pets/:petId"), "{get}");
        assert!(get.contains("params:path {\n  petId: 7\n}"), "{get}");
        assert!(get.contains("params:query {\n  ~fields: name\n}"), "{get}");
        assert!(
            get.contains("headers {\n  X-Trace: \n}") || get.contains("X-Trace:"),
            "{get}"
        );
        let post = read("pets/createPet.bru");
        assert!(post.contains("\"name\": \"Rex\""), "{post}");
        assert!(post.contains("\"born\": \"2026-01-01\""), "{post}");
        let health = read("GET -health.bru");
        assert!(health.contains("auth: none"), "{health}");
        assert!(read("environments/Local.bru").contains("baseUrl: http://localhost:8080/v1"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn environments_join_a_collection() {
        let dir = temp("envs");
        write(
            &Collection {
                name: "C".into(),
                ..Default::default()
            },
            &dir,
        )
        .unwrap();
        let n = write_envs(
            &[("Local".into(), vec![kv("host", "http://localhost")])],
            &dir,
        )
        .unwrap();
        assert_eq!(n, 1);
        let text = std::fs::read_to_string(dir.join("environments/Local.bru")).unwrap();
        assert_eq!(text, "vars {\n  host: http://localhost\n}\n");
        assert!(write_envs(&[], &std::env::temp_dir()).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn refuses_a_folder_in_use() {
        let dir = temp("busy");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("x"), "").unwrap();
        let err = write(&Collection::default(), &dir).unwrap_err();
        assert!(err.to_string().contains("isn't empty"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
