//! OpenCollection YAML, Bruno's newer collection format: a folder with an
//! `opencollection.yml`, a `.yml` file per request, `folder.yml` in folders
//! and `environments/*.yml`.
//!
//! Each file is read into the same [`BruFile`] a `.bru` file gives, so the
//! rest of Hermetic (running, the app's tree and editor) works the same for
//! both formats. Saving ([`apply`]) rewrites only the parts of a request
//! that changed and writes YAML the way Bruno does (see
//! [`crate::yaml_out`]), keeping what the editor doesn't show.
//!
//! What maps to what follows Bruno's own reader
//! (<https://github.com/usebruno/bruno>, packages/bruno-filestore/src/formats/yml),
//! Copyright (c) 2022 Anoop M D, Anusree P S and Contributors, MIT License.
//! See THIRD_PARTY.md.

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::bru::{Block, Body, BruFile, Pair};

/// The file that marks a folder as an OpenCollection collection.
pub const MARKER: &str = "opencollection.yml";

/// True for a file Hermetic reads as OpenCollection YAML.
pub fn is_yaml(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|e| e == "yml" || e == "yaml")
}

fn parse_yaml(text: &str) -> Result<Value> {
    let value: Value = serde_yaml_ng::from_str(text).context("not valid YAML")?;
    Ok(match value {
        Value::Null => Value::Object(Default::default()),
        Value::Object(_) => value,
        _ => bail!("expected a YAML mapping at the top"),
    })
}

/// Text of a scalar: strings as they are, numbers and booleans written out.
fn text(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(o)) => match o.get("content") {
            // A description or docs given as { content: ... }.
            Some(Value::String(s)) => s.clone(),
            _ => Value::Object(o.clone()).to_string(),
        },
        Some(other) => other.to_string(),
    }
}

fn get<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(value, |v, key| v.get(key))
}

fn list(value: Option<&Value>) -> &[Value] {
    value
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// `disabled: true` means switched off.
fn enabled(item: &Value) -> bool {
    item.get("disabled").and_then(Value::as_bool) != Some(true)
}

fn pair(item: &Value, key: String, value: String) -> Pair {
    let mut pair = Pair::new(key.as_str(), value.as_str());
    pair.enabled = enabled(item);
    let description = text(item.get("description"));
    if !description.is_empty() {
        pair.annotations
            .push(format!("@description('''{description}''')"));
    }
    pair
}

fn dict(name: &str, pairs: Vec<Pair>) -> Option<Block> {
    (!pairs.is_empty()).then(|| Block::new(name, Body::Dict(pairs)))
}

fn text_block(name: &str, text: String) -> Option<Block> {
    (!text.trim().is_empty()).then(|| Block::new(name, Body::Text(text)))
}

/// `name`/`value` rows (headers, form fields).
fn rows(items: &[Value]) -> Vec<Pair> {
    items
        .iter()
        .map(|h| pair(h, text(h.get("name")), text(h.get("value"))))
        .collect()
}

/// Variables, with a typed value `{ type: number, data: "1" }` kept as
/// Bruno's `@number` annotation.
fn variables(items: &[Value]) -> Vec<Pair> {
    items
        .iter()
        .filter(|v| v.get("secret").and_then(Value::as_bool) != Some(true))
        .map(|v| {
            let raw = v.get("value");
            let typed = raw
                .and_then(Value::as_object)
                .filter(|o| o.contains_key("type") && o.contains_key("data"));
            match typed {
                Some(o) => {
                    let mut p = pair(v, text(v.get("name")), text(o.get("data")));
                    let kind = text(o.get("type"));
                    if matches!(kind.as_str(), "number" | "boolean" | "object") {
                        p.annotations.push(format!("@{kind}"));
                    }
                    p
                }
                None => pair(v, text(v.get("name")), text(raw)),
            }
        })
        .collect()
}

/// Bruno's auth: `inherit`, or `{ type: basic, username, password }`...
/// Gives the mode and the mode's own block.
fn auth(value: Option<&Value>) -> (String, Option<Block>) {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return ("none".into(), None);
    };
    if let Some(mode) = value.as_str() {
        return (mode.into(), None);
    }
    let mode = text(value.get("type"));
    let mode = if mode.is_empty() {
        "none".to_string()
    } else {
        mode
    };
    let fields: Vec<Pair> = match mode.as_str() {
        "apikey" => vec![
            Pair::new("key", text(value.get("key"))),
            Pair::new("value", text(value.get("value"))),
            Pair::new(
                "placement",
                match value.get("placement").and_then(Value::as_str) {
                    Some("query") => "queryparams",
                    _ => "header",
                },
            ),
        ],
        // OpenCollection nests OAuth 2's fields; .bru keeps them flat.
        "oauth2" => {
            let at = |path: &[&str]| -> String {
                let mut v = Some(value);
                for k in path {
                    v = v.and_then(|x| x.get(*k));
                }
                text(v)
            };
            let grant = match at(&["flow"]).as_str() {
                "resource_owner_password_credentials" => "password".to_string(),
                other => other.to_string(),
            };
            let placement = value.get("tokenConfig").and_then(|t| t.get("placement"));
            let (token_placement, prefix) = match placement {
                Some(p) if p.get("query").is_some() => ("url", String::new()),
                Some(p) => ("header", text(p.get("header"))),
                None => ("header", String::new()),
            };
            let pkce = match value.get("pkce") {
                Some(p) if p.get("disabled") == Some(&Value::Bool(true)) => "false",
                Some(_) => "true",
                None => "",
            };
            let mut pairs = vec![
                Pair::new("grant_type", grant.clone()),
                Pair::new("access_token_url", at(&["accessTokenUrl"])),
                Pair::new("username", at(&["resourceOwner", "username"])),
                Pair::new("password", at(&["resourceOwner", "password"])),
                Pair::new("client_id", at(&["credentials", "clientId"])),
                Pair::new("client_secret", at(&["credentials", "clientSecret"])),
                Pair::new("scope", at(&["scope"])),
                Pair::new("credentials_placement", at(&["credentials", "placement"])),
                Pair::new("token_placement", token_placement),
                Pair::new("token_header_prefix", prefix),
            ];
            if grant == "authorization_code" {
                pairs.push(Pair::new("authorization_url", at(&["authorizationUrl"])));
                pairs.push(Pair::new("callback_url", at(&["callbackUrl"])));
                pairs.push(Pair::new("state", at(&["state"])));
                pairs.push(Pair::new("pkce", pkce));
            }
            pairs
        }
        // Every other mode: its plain fields as they are.
        _ => value
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, v)| *k != "type" && !v.is_object() && !v.is_array())
            .map(|(k, v)| Pair::new(k.as_str(), text(Some(v))))
            .collect(),
    };
    let block = dict(&format!("auth:{mode}"), fields);
    (mode, block)
}

/// The shared settings of a collection or folder (`request:`) as the
/// blocks of a `collection.bru` or `folder.bru`.
fn shared(request: Option<&Value>, blocks: &mut Vec<Block>) {
    let Some(request) = request else { return };
    blocks.extend(dict("headers", rows(list(request.get("headers")))));
    let (mode, block) = auth(request.get("auth"));
    if request.get("auth").is_some() {
        blocks.push(Block::new(
            "auth",
            Body::Dict(vec![Pair::new("mode", mode)]),
        ));
        blocks.extend(block);
    }
    blocks.extend(dict(
        "vars:pre-request",
        variables(list(request.get("variables"))),
    ));
    blocks.extend(dict(
        "vars:post-response",
        actions(list(request.get("actions"))),
    ));
    scripts(request.get("scripts"), blocks);
}

/// `set-variable` actions after the response: Bruno's post-response vars.
fn actions(items: &[Value]) -> Vec<Pair> {
    items
        .iter()
        .filter(|a| {
            a.get("type").and_then(Value::as_str) == Some("set-variable")
                && a.get("phase").and_then(Value::as_str) == Some("after-response")
        })
        .map(|a| {
            pair(
                a,
                text(get(a, &["variable", "name"])),
                text(get(a, &["selector", "expression"])),
            )
        })
        .collect()
}

fn scripts(value: Option<&Value>, blocks: &mut Vec<Block>) {
    for script in list(value) {
        let code = text(script.get("code"));
        let name = match script.get("type").and_then(Value::as_str) {
            Some("before-request") => "script:pre-request",
            Some("after-response") => "script:post-response",
            Some("tests") => "tests",
            // gRPC's own, which Hermetic doesn't run (it says so).
            Some("grpc:before-call-start") => "script:grpc:before-call-start",
            Some("grpc:before-message-send") => "script:grpc:before-message-send",
            Some("grpc:after-message-receive") => "script:grpc:after-message-receive",
            Some("grpc:after-call-end") => "script:grpc:after-call-end",
            _ => continue,
        };
        blocks.extend(text_block(name, code));
    }
}

/// A collection's `opencollection.yml`, a folder's `folder.yml` or a
/// request's `.yml`, as the `.bru` file Bruno would have written.
pub fn to_bru(text_in: &str) -> Result<BruFile> {
    let doc = parse_yaml(text_in)?;
    let mut blocks = Vec::new();
    let info = doc.get("info");
    let kind = info.map(|i| text(i.get("type"))).unwrap_or_default();

    let mut meta = Vec::new();
    if let Some(name) = info.and_then(|i| i.get("name")) {
        meta.push(Pair::new("name", text(Some(name))));
    }
    if !kind.is_empty() {
        meta.push(Pair::new("type", kind.as_str()));
    }
    if let Some(seq) = info.and_then(|i| i.get("seq")).filter(|s| s.is_number()) {
        meta.push(Pair::new("seq", seq.to_string()));
    }
    blocks.extend(dict("meta", meta));

    match kind.as_str() {
        "http" | "graphql" => request(&doc, &kind, &mut blocks),
        "grpc" => grpc(&doc, &mut blocks),
        "websocket" => websocket(&doc, &mut blocks),
        // The collection itself, or a folder.
        _ => shared(doc.get("request"), &mut blocks),
    }
    blocks.extend(text_block("docs", text(doc.get("docs"))));
    let mut file = BruFile::default();
    file.blocks = blocks;
    Ok(file)
}

/// A gRPC request as Bruno's `.bru` has it: a `grpc` block, the
/// metadata, and a `body:grpc` block for each message.
fn grpc(doc: &Value, blocks: &mut Vec<Block>) {
    let grpc = doc.get("grpc").cloned().unwrap_or(Value::Null);
    let (auth_mode, auth_block) = auth(grpc.get("auth"));
    let mut pairs = vec![Pair::new("url", text(grpc.get("url")))];
    for (key, from) in [
        ("method", "method"),
        ("methodType", "methodType"),
        ("protoPath", "protoFilePath"),
    ] {
        let value = text(grpc.get(from));
        if !value.is_empty() {
            pairs.push(Pair::new(key, value));
        }
    }
    pairs.push(Pair::new("body", "grpc"));
    pairs.push(Pair::new("auth", auth_mode.as_str()));
    // Hermetic's own: how many messages to wait for.
    if let Some(receive) = grpc.get("receive").filter(|r| r.is_number()) {
        pairs.push(Pair::new("receive", receive.to_string()));
    }
    blocks.push(Block::new("grpc", Body::Dict(pairs)));
    blocks.extend(dict("headers", rows(list(grpc.get("headers")))));
    blocks.extend(dict("metadata", rows(list(grpc.get("metadata")))));
    blocks.extend(auth_block);
    // One message as text, or a list of titled ones.
    let one;
    let messages: &[Value] = match grpc.get("message") {
        Some(Value::Array(items)) => items,
        Some(message) if !message.is_null() => {
            one = [message.clone()];
            &one
        }
        _ => &[],
    };
    for (i, item) in messages.iter().enumerate() {
        let title = match text(item.get("title")) {
            t if t.is_empty() => format!("message {}", i + 1),
            t => t,
        };
        let content = match item.get("message") {
            Some(message) => text(Some(message)),
            None if item.is_string() => text(Some(item)),
            None => String::new(),
        };
        blocks.push(Block::new(
            "body:grpc",
            Body::Dict(vec![
                Pair::new("name", title),
                Pair::new("content", content),
            ]),
        ));
    }
    if let Some(timeout) = get(doc, &["settings", "timeout"]).filter(|t| t.is_number()) {
        blocks.push(Block::new(
            "settings",
            Body::Dict(vec![Pair::new("timeout", timeout.to_string())]),
        ));
    }
    runtime(doc, blocks);
}

/// A WebSocket request as Bruno's `.bru` has it: a `ws` block, and a
/// `body:ws` block for each message.
fn websocket(doc: &Value, blocks: &mut Vec<Block>) {
    let ws = doc.get("websocket").cloned().unwrap_or(Value::Null);
    let (auth_mode, auth_block) = auth(ws.get("auth"));
    let mut pairs = vec![
        Pair::new("url", text(ws.get("url"))),
        Pair::new("body", "ws"),
        Pair::new("auth", auth_mode.as_str()),
    ];
    // Hermetic's own: how many messages to wait for.
    if let Some(receive) = ws.get("receive").filter(|r| r.is_number()) {
        pairs.push(Pair::new("receive", receive.to_string()));
    }
    blocks.push(Block::new("ws", Body::Dict(pairs)));
    blocks.extend(dict("headers", rows(list(ws.get("headers")))));
    blocks.extend(auth_block);
    // One message (`type`, `data`), or a list of titled ones.
    let one;
    let messages: &[Value] = match ws.get("message") {
        Some(Value::Array(items)) => items,
        Some(message) if message.is_object() => {
            one = [message.clone()];
            &one
        }
        _ => &[],
    };
    for (i, item) in messages.iter().enumerate() {
        let message = item.get("message").unwrap_or(item);
        let title = match text(item.get("title")) {
            t if t.is_empty() => format!("message {}", i + 1),
            t => t,
        };
        blocks.push(Block::new(
            "body:ws",
            Body::Dict(vec![
                Pair::new("name", title),
                Pair::new("type", text(message.get("type"))),
                Pair::new("content", text(message.get("data"))),
            ]),
        ));
    }
    if let Some(timeout) = get(doc, &["settings", "timeout"]).filter(|t| t.is_number()) {
        blocks.push(Block::new(
            "settings",
            Body::Dict(vec![Pair::new("timeout", timeout.to_string())]),
        ));
    }
    runtime(doc, blocks);
}

fn request(doc: &Value, kind: &str, blocks: &mut Vec<Block>) {
    let http = doc.get(kind).cloned().unwrap_or(Value::Null);
    let default_method = if kind == "graphql" { "POST" } else { "GET" };
    let method = match text(http.get("method")) {
        m if m.is_empty() => default_method.to_lowercase(),
        m => m.to_lowercase(),
    };
    let (auth_mode, auth_block) = auth(http.get("auth"));
    let body = http.get("body");
    let body_type = if kind == "graphql" {
        "graphql".to_string()
    } else {
        body.map(|b| text(b.get("type"))).unwrap_or_default()
    };
    let body_mode = match body_type.as_str() {
        "" => "none",
        "form-urlencoded" => "formUrlEncoded",
        "multipart-form" => "multipartForm",
        other => other,
    }
    .to_string();

    let mut http_pairs = vec![
        Pair::new("url", text(http.get("url"))),
        Pair::new("body", body_mode.as_str()),
    ];
    http_pairs.push(Pair::new("auth", auth_mode.as_str()));
    // Hermetic's own, for a GraphQL subscription: how many results to
    // wait for.
    if let Some(receive) = http.get("receive").filter(|r| r.is_number()) {
        http_pairs.push(Pair::new("receive", receive.to_string()));
    }
    let standard = [
        "get", "post", "put", "delete", "patch", "options", "head", "connect", "trace",
    ]
    .contains(&method.as_str());
    if standard {
        blocks.push(Block::new(&method, Body::Dict(http_pairs)));
    } else {
        http_pairs.insert(0, Pair::new("method", method.as_str()));
        blocks.push(Block::new("http", Body::Dict(http_pairs)));
    }

    let params = list(http.get("params"));
    let of_type = |t: &str| -> Vec<Pair> {
        params
            .iter()
            .filter(|p| p.get("type").and_then(Value::as_str).unwrap_or("query") == t)
            .map(|p| pair(p, text(p.get("name")), text(p.get("value"))))
            .collect()
    };
    blocks.extend(dict("params:query", of_type("query")));
    blocks.extend(dict("params:path", of_type("path")));
    blocks.extend(dict("headers", rows(list(http.get("headers")))));
    blocks.extend(auth_block);

    match body_mode.as_str() {
        "json" | "text" | "xml" | "sparql" => {
            let data = body.map(|b| text(b.get("data"))).unwrap_or_default();
            blocks.extend(text_block(&format!("body:{body_mode}"), data));
        }
        "formUrlEncoded" => {
            let form = rows(list(body.and_then(|b| b.get("data"))));
            blocks.extend(dict("body:form-urlencoded", form));
        }
        "graphql" => {
            blocks.extend(text_block(
                "body:graphql",
                text(body.and_then(|b| b.get("query"))),
            ));
            blocks.extend(text_block(
                "body:graphql:vars",
                text(body.and_then(|b| b.get("variables"))),
            ));
        }
        _ => {}
    }
    if let Some(timeout) = get(doc, &["settings", "timeout"]).filter(|t| t.is_number()) {
        blocks.push(Block::new(
            "settings",
            Body::Dict(vec![Pair::new("timeout", timeout.to_string())]),
        ));
    }
    runtime(doc, blocks);
}

/// What runs around a request (`runtime:`): variables, assertions and
/// scripts.
fn runtime(doc: &Value, blocks: &mut Vec<Block>) {
    let runtime = doc.get("runtime");
    blocks.extend(dict(
        "vars:pre-request",
        variables(list(runtime.and_then(|r| r.get("variables")))),
    ));
    blocks.extend(dict(
        "vars:post-response",
        actions(list(runtime.and_then(|r| r.get("actions")))),
    ));
    let asserts: Vec<Pair> = list(runtime.and_then(|r| r.get("assertions")))
        .iter()
        .map(|a| {
            let operator = text(a.get("operator"));
            let value = match a.get("value") {
                None | Some(Value::Null) => operator,
                Some(v) => format!("{operator} {}", text(Some(v))),
            };
            pair(a, text(a.get("expression")), value)
        })
        .collect();
    blocks.extend(dict("assert", asserts));
    scripts(runtime.and_then(|r| r.get("scripts")), blocks);
}

/// An environment's `.yml`: `vars` and `vars:secret`, as in a `.bru`
/// environment.
pub fn env_to_bru(text_in: &str) -> Result<BruFile> {
    let doc = parse_yaml(text_in)?;
    let vars = list(doc.get("variables"));
    let mut blocks = Vec::new();
    blocks.extend(dict("vars", variables(vars)));
    let secrets: Vec<String> = vars
        .iter()
        .filter(|v| v.get("secret").and_then(Value::as_bool) == Some(true))
        .map(|v| text(v.get("name")))
        .collect();
    if !secrets.is_empty() {
        blocks.push(Block::new("vars:secret", Body::List(secrets)));
    }
    let mut file = BruFile::default();
    file.blocks = blocks;
    Ok(file)
}

/// The collection's name, from `opencollection.yml`.
pub fn collection_name(text_in: &str) -> Option<String> {
    let doc = parse_yaml(text_in).ok()?;
    let name = text(get(&doc, &["info", "name"]));
    (!name.is_empty()).then_some(name)
}

// ---- Saving ----------------------------------------------------------

use crate::bruno_edit::{BruRequest, Kv};
use serde_json::Map;

/// Puts `value` at `key`: in place if the key is there, otherwise after the
/// last key that comes before it in `order` (Bruno's order).
fn set_key(map: &mut Map<String, Value>, key: &str, value: Value, order: &[&str]) {
    if let Some(slot) = map.get_mut(key) {
        *slot = value;
        return;
    }
    let rank = |k: &str| order.iter().position(|o| *o == k).unwrap_or(order.len());
    let mine = rank(key);
    let mut entries: Vec<(String, Value)> = std::mem::take(map).into_iter().collect();
    let at = entries
        .iter()
        .rposition(|(k, _)| rank(k) <= mine)
        .map_or(0, |i| i + 1);
    entries.insert(at, (key.to_string(), value));
    map.extend(entries);
}

fn remove_key(map: &mut Map<String, Value>, key: &str) {
    if map.contains_key(key) {
        let entries: Vec<(String, Value)> = std::mem::take(map)
            .into_iter()
            .filter(|(k, _)| k != key)
            .collect();
        map.extend(entries);
    }
}

/// Sets a key, or removes it when `value` is None.
fn put(map: &mut Map<String, Value>, key: &str, value: Option<Value>, order: &[&str]) {
    match value {
        Some(v) => set_key(map, key, v, order),
        None => remove_key(map, key),
    }
}

fn object(value: &mut Value) -> &mut Map<String, Value> {
    if !value.is_object() {
        *value = Value::Object(Map::new());
    }
    value.as_object_mut().expect("just made an object")
}

/// A sub-object of `map`, made (in Bruno's order) if missing.
fn child<'a>(
    map: &'a mut Map<String, Value>,
    key: &str,
    order: &[&str],
) -> &'a mut Map<String, Value> {
    if !map.get(key).is_some_and(Value::is_object) {
        set_key(map, key, Value::Object(Map::new()), order);
    }
    object(map.get_mut(key).expect("just set"))
}

const TOP: &[&str] = &[
    "info",
    "http",
    "graphql",
    "grpc",
    "websocket",
    "runtime",
    "settings",
    "examples",
    "docs",
];
const HTTP: &[&str] = &["method", "url", "headers", "params", "body", "auth"];
const RUNTIME: &[&str] = &["variables", "scripts", "assertions", "actions"];

/// Rows as a list of `{name, value, ...}`, keeping what else each row had
/// (a description, a type) from the row of the same name it was.
fn rows_value(
    rows: &[Kv],
    old: Option<&Value>,
    extra: &[(&str, &str)],
    same: impl Fn(&Value) -> bool,
) -> Option<Value> {
    let old: Vec<&Value> = list(old).iter().filter(|v| same(v)).collect();
    let mut used = vec![false; old.len()];
    let items: Vec<Value> = rows
        .iter()
        .filter(|r| !(r.name.is_empty() && r.value.is_empty()))
        .map(|row| {
            let found = (0..old.len()).find(|&i| !used[i] && text(old[i].get("name")) == row.name);
            let mut item = match found {
                Some(i) => {
                    used[i] = true;
                    old[i].as_object().cloned().unwrap_or_default()
                }
                None => Map::new(),
            };
            let mut fresh = Map::new();
            fresh.insert("name".into(), Value::from(row.name.as_str()));
            fresh.insert("value".into(), Value::from(row.value.as_str()));
            for (k, v) in extra {
                fresh.insert((*k).into(), Value::from(*v));
            }
            for (k, v) in item.iter() {
                if !fresh.contains_key(k) && k != "disabled" {
                    fresh.insert(k.clone(), v.clone());
                }
            }
            // A changed description is written as text; an unchanged one
            // stays as it was (it may be `{ content: ... }`).
            if text(fresh.get("description")) != row.description {
                if row.description.is_empty() {
                    fresh.remove("description");
                } else {
                    fresh.insert("description".into(), Value::from(row.description.as_str()));
                }
            }
            if !row.enabled {
                fresh.insert("disabled".into(), Value::Bool(true));
            }
            item.clear();
            Value::Object(fresh)
        })
        .collect();
    (!items.is_empty()).then_some(Value::Array(items))
}

/// Variables as YAML: a typed value (`{ type, data }`) stays typed.
fn variables_value(rows: &[Kv], old: Option<&Value>) -> Option<Value> {
    let old_vars: Vec<Value> = list(old).to_vec();
    rows_value(rows, old, &[], |_| true).map(|v| {
        let items = v
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|mut item| {
                let name = text(item.get("name"));
                let typed = old_vars
                    .iter()
                    .find(|o| text(o.get("name")) == name)
                    .and_then(|o| o.get("value"))
                    .filter(|ov| ov.get("type").is_some() && ov.get("data").is_some())
                    .cloned();
                if let (Some(mut typed), Some(map)) = (typed, item.as_object_mut()) {
                    typed["data"] = map.get("value").cloned().unwrap_or_default();
                    map.insert("value".into(), typed);
                }
                item
            });
        Value::Array(items.collect())
    })
}

/// The shared settings of a collection (`opencollection.yml`) or folder
/// (`folder.yml`): its `request:` headers, variables and auth.
pub fn read_settings(text_in: &str, top: bool) -> Result<crate::settings_edit::FolderSettings> {
    let doc = parse_yaml(text_in)?;
    let mut blocks = Vec::new();
    shared(doc.get("request"), &mut blocks);
    let mut file = BruFile::default();
    file.blocks = blocks;
    Ok(crate::settings_edit::from_bru(&file, top))
}

/// Puts edited settings into a collection's or folder's YAML. None when
/// nothing changed.
pub fn apply_settings(
    text_in: &str,
    top: bool,
    new: &crate::settings_edit::FolderSettings,
) -> Result<Option<String>> {
    let old = read_settings(text_in, top)?;
    if old == *new {
        return Ok(None);
    }
    let mut doc = if text_in.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        parse_yaml(text_in)?
    };
    let root = object(&mut doc);
    const REQUEST: &[&str] = &["headers", "auth", "variables", "actions", "scripts"];
    let request = child(root, "request", TOP);
    if old.headers != new.headers {
        let headers = rows_value(&new.headers, request.get("headers"), &[], |_| true);
        put(request, "headers", headers, REQUEST);
    }
    if old.vars != new.vars {
        let vars = variables_value(&new.vars, request.get("variables"));
        put(request, "variables", vars, REQUEST);
    }
    if old.auth_mode != new.auth_mode || old.auth != new.auth {
        let default = if top { "none" } else { "inherit" };
        let value = if new.auth_mode == default && !top {
            None
        } else {
            auth_value(&new.auth_mode, &new.auth, request.get("auth"))
        };
        put(request, "auth", value, REQUEST);
    }
    if request.is_empty() {
        root.remove("request");
    }
    Ok(Some(crate::yaml_out::to_string(&doc)))
}

/// Bruno's split of an assertion's "operator value".
fn split_assertion(text_in: &str) -> (String, Option<String>) {
    const UNARY: [&str; 12] = [
        "isEmpty",
        "isNotEmpty",
        "isNull",
        "isUndefined",
        "isDefined",
        "isTruthy",
        "isFalsy",
        "isJson",
        "isNumber",
        "isString",
        "isBoolean",
        "isArray",
    ];
    const BINARY: [&str; 16] = [
        "eq",
        "neq",
        "gt",
        "gte",
        "lt",
        "lte",
        "in",
        "notIn",
        "contains",
        "notContains",
        "length",
        "matches",
        "notMatches",
        "startsWith",
        "endsWith",
        "between",
    ];
    if text_in.is_empty() {
        return ("eq".into(), Some(String::new()));
    }
    let trimmed = text_in.trim();
    let (first, rest) = trimmed.split_once(' ').unwrap_or((trimmed, ""));
    if UNARY.contains(&first) {
        (first.into(), None)
    } else if BINARY.contains(&first) {
        (first.into(), Some(rest.into()))
    } else {
        ("eq".into(), Some(text_in.into()))
    }
}

fn auth_value(mode: &str, rows: &[Kv], old: Option<&Value>) -> Option<Value> {
    let field = |name: &str| {
        rows.iter()
            .find(|r| r.name == name)
            .map(|r| r.value.clone())
            .unwrap_or_default()
    };
    let mut map = match old {
        Some(Value::Object(o)) if text(o.get("type")) == mode => o.clone(),
        _ => Map::new(),
    };
    match mode {
        "none" => return None,
        "inherit" => return Some(Value::from("inherit")),
        "apikey" => {
            map.insert("type".into(), "apikey".into());
            map.insert("key".into(), field("key").into());
            map.insert("value".into(), field("value").into());
            let placement = if field("placement") == "queryparams" {
                "query"
            } else {
                "header"
            };
            map.insert("placement".into(), placement.into());
        }
        "oauth2" => {
            let grant = field("grant_type");
            let flow = if grant == "password" {
                "resource_owner_password_credentials".to_string()
            } else if grant.is_empty() {
                "client_credentials".to_string()
            } else {
                grant.clone()
            };
            map.insert("flow".into(), flow.into());
            let put = |map: &mut Map<String, Value>, k: &str, v: String| {
                if v.is_empty() {
                    map.remove(k);
                } else {
                    map.insert(k.into(), v.into());
                }
            };
            put(&mut map, "accessTokenUrl", field("access_token_url"));
            put(&mut map, "scope", field("scope"));
            if grant == "authorization_code" {
                put(&mut map, "authorizationUrl", field("authorization_url"));
                put(&mut map, "callbackUrl", field("callback_url"));
                put(&mut map, "state", field("state"));
                let pkce = if field("pkce") == "true" {
                    serde_json::json!({})
                } else {
                    serde_json::json!({ "disabled": true })
                };
                map.insert("pkce".into(), pkce);
            } else {
                for k in ["authorizationUrl", "callbackUrl", "state", "pkce"] {
                    map.remove(k);
                }
            }
            let mut credentials = Map::new();
            put(&mut credentials, "clientId", field("client_id"));
            put(&mut credentials, "clientSecret", field("client_secret"));
            put(
                &mut credentials,
                "placement",
                field("credentials_placement"),
            );
            map.insert("credentials".into(), Value::Object(credentials));
            if grant == "password" {
                let mut owner = Map::new();
                put(&mut owner, "username", field("username"));
                put(&mut owner, "password", field("password"));
                map.insert("resourceOwner".into(), Value::Object(owner));
            } else {
                map.remove("resourceOwner");
            }
            let placement = if field("token_placement") == "url" {
                serde_json::json!({ "query": "access_token" })
            } else {
                serde_json::json!({ "header": field("token_header_prefix") })
            };
            let mut token = match map.get("tokenConfig") {
                Some(Value::Object(t)) => t.clone(),
                _ => Map::new(),
            };
            token.insert("placement".into(), placement);
            map.insert("tokenConfig".into(), Value::Object(token));
        }
        _ => {
            map.insert("type".into(), mode.into());
            for row in rows {
                map.insert(row.name.clone(), row.value.clone().into());
            }
        }
    }
    // `type` first, as Bruno writes it.
    let mut out = Map::new();
    out.insert("type".into(), mode.into());
    out.extend(map.into_iter().filter(|(k, _)| k != "type"));
    Some(Value::Object(out))
}

/// Puts the editor's request into an OpenCollection request file. Only the
/// parts that changed are rewritten; the rest (descriptions, settings,
/// examples, typed variables) stays as it was. None when nothing changed.
pub fn apply(text_in: &str, new: &BruRequest) -> Result<Option<String>> {
    let mut doc = parse_yaml(text_in)?;
    let old = BruRequest::read(&to_bru(text_in)?, &new.name);
    if old == *new {
        return Ok(None);
    }
    let kind = text(get(&doc, &["info", "type"]));
    let kind = if kind.is_empty() {
        "http".to_string()
    } else {
        kind
    };
    if kind != "http" && kind != "graphql" {
        bail!("Hermetic can't save {kind} requests yet");
    }
    let root = object(&mut doc);

    if old.name != new.name {
        child(root, "info", TOP).insert("name".into(), new.name.clone().into());
    }

    let http = child(root, &kind, TOP);
    if old.method != new.method {
        set_key(http, "method", new.method.to_uppercase().into(), HTTP);
    }
    if old.url != new.url {
        set_key(http, "url", new.url.clone().into(), HTTP);
    }
    if old.params != new.params || old.path_params != new.path_params {
        let param_type =
            |v: &Value, t: &str| v.get("type").and_then(Value::as_str).unwrap_or("query") == t;
        let query = rows_value(&new.params, http.get("params"), &[("type", "query")], |v| {
            param_type(v, "query")
        });
        let path = rows_value(
            &new.path_params,
            http.get("params"),
            &[("type", "path")],
            |v| param_type(v, "path"),
        );
        let all: Vec<Value> = [query, path]
            .into_iter()
            .flatten()
            .flat_map(|v| v.as_array().cloned().unwrap_or_default())
            .collect();
        put(
            http,
            "params",
            (!all.is_empty()).then_some(Value::Array(all)),
            HTTP,
        );
    }
    if old.headers != new.headers {
        let headers = rows_value(&new.headers, http.get("headers"), &[], |_| true);
        put(http, "headers", headers, HTTP);
    }
    let body_changed = old.body_mode != new.body_mode
        || old.body != new.body
        || old.graphql_vars != new.graphql_vars
        || old.form != new.form;
    if body_changed {
        let old_body = http.get("body").cloned();
        let body = match new.body_mode.as_str() {
            "none" => None,
            "json" | "text" | "xml" | "sparql" => {
                let mut b = Map::new();
                b.insert("type".into(), new.body_mode.clone().into());
                b.insert("data".into(), new.body.clone().into());
                Some(Value::Object(b))
            }
            "formUrlEncoded" => {
                let mut b = Map::new();
                b.insert("type".into(), "form-urlencoded".into());
                let old_data = old_body.as_ref().and_then(|b| b.get("data"));
                if let Some(data) = rows_value(&new.form, old_data, &[], |_| true) {
                    b.insert("data".into(), data);
                }
                Some(Value::Object(b))
            }
            "graphql" => {
                let mut b = old_body
                    .as_ref()
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                b.insert("query".into(), new.body.clone().into());
                b.insert("variables".into(), new.graphql_vars.clone().into());
                Some(Value::Object(b))
            }
            // Modes the editor doesn't change (multipart, file): as they were.
            _ => old_body,
        };
        put(http, "body", body, HTTP);
    }
    if old.auth_mode != new.auth_mode || old.auth != new.auth {
        let auth = auth_value(&new.auth_mode, &new.auth, http.get("auth"));
        put(http, "auth", auth, HTTP);
    }

    let runtime_changed = old.vars_pre != new.vars_pre
        || old.vars_post != new.vars_post
        || old.asserts != new.asserts
        || old.script_pre != new.script_pre
        || old.script_post != new.script_post
        || old.tests != new.tests;
    if runtime_changed {
        let runtime = child(root, "runtime", TOP);
        if old.vars_pre != new.vars_pre {
            let vars = variables_value(&new.vars_pre, runtime.get("variables"));
            put(runtime, "variables", vars, RUNTIME);
        }
        if old.script_pre != new.script_pre
            || old.script_post != new.script_post
            || old.tests != new.tests
        {
            let others: Vec<Value> = list(runtime.get("scripts"))
                .iter()
                .filter(|s| {
                    !matches!(
                        s.get("type").and_then(Value::as_str),
                        Some("before-request" | "after-response" | "tests")
                    )
                })
                .cloned()
                .collect();
            let script = |t: &str, code: &str| {
                (!code.is_empty()).then(|| serde_json::json!({ "type": t, "code": code }))
            };
            let scripts: Vec<Value> = script("before-request", &new.script_pre)
                .into_iter()
                .chain(script("after-response", &new.script_post))
                .chain(others)
                .chain(script("tests", &new.tests))
                .collect();
            put(
                runtime,
                "scripts",
                (!scripts.is_empty()).then_some(Value::Array(scripts)),
                RUNTIME,
            );
        }
        if old.asserts != new.asserts {
            let olds: Vec<Value> = list(runtime.get("assertions")).to_vec();
            let items: Vec<Value> = new
                .asserts
                .iter()
                .filter(|a| !(a.name.is_empty() && a.value.is_empty()))
                .map(|a| {
                    let (operator, value) = split_assertion(&a.value);
                    let mut m = Map::new();
                    m.insert("expression".into(), a.name.clone().into());
                    m.insert("operator".into(), operator.into());
                    if let Some(v) = value {
                        m.insert("value".into(), v.into());
                    }
                    if let Some(d) = olds
                        .iter()
                        .find(|o| text(o.get("expression")) == a.name)
                        .and_then(|o| o.get("description"))
                    {
                        m.insert("description".into(), d.clone());
                    }
                    if !a.enabled {
                        m.insert("disabled".into(), Value::Bool(true));
                    }
                    Value::Object(m)
                })
                .collect();
            put(
                runtime,
                "assertions",
                (!items.is_empty()).then_some(Value::Array(items)),
                RUNTIME,
            );
        }
        if old.vars_post != new.vars_post {
            let is_set = |a: &Value| {
                a.get("type").and_then(Value::as_str) == Some("set-variable")
                    && a.get("phase").and_then(Value::as_str) == Some("after-response")
            };
            let olds: Vec<Value> = list(runtime.get("actions"))
                .iter()
                .filter(|a| is_set(a))
                .cloned()
                .collect();
            let others: Vec<Value> = list(runtime.get("actions"))
                .iter()
                .filter(|a| !is_set(a))
                .cloned()
                .collect();
            let mut items: Vec<Value> = new
                .vars_post
                .iter()
                .filter(|v| !(v.name.is_empty() && v.value.is_empty()))
                .map(|v| {
                    let mut action = olds
                        .iter()
                        .find(|o| text(get(o, &["variable", "name"])) == v.name)
                        .cloned()
                        .unwrap_or_else(|| {
                            serde_json::json!({
                                "type": "set-variable",
                                "phase": "after-response",
                                "selector": { "expression": "", "method": "jsonq" },
                                "variable": { "name": v.name, "scope": "runtime" }
                            })
                        });
                    action["selector"]["expression"] = v.value.clone().into();
                    let map = object(&mut action);
                    remove_key(map, "disabled");
                    if !v.enabled {
                        map.insert("disabled".into(), Value::Bool(true));
                    }
                    action
                })
                .collect();
            items.extend(others);
            put(
                runtime,
                "actions",
                (!items.is_empty()).then_some(Value::Array(items)),
                RUNTIME,
            );
        }
        if runtime.is_empty() {
            remove_key(root, "runtime");
        }
    }

    if old.docs != new.docs {
        put(
            root,
            "docs",
            (!new.docs.trim().is_empty()).then(|| new.docs.clone().into()),
            TOP,
        );
    }
    Ok(Some(crate::yaml_out::to_string(&doc)))
}

/// A new request file, as Bruno creates one.
pub fn new_request(name: &str, seq: u32) -> String {
    crate::yaml_out::to_string(&serde_json::json!({
        "info": { "name": name, "type": "http", "seq": seq },
        "http": { "method": "GET", "url": "", "auth": "inherit" }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUEST: &str = r#"
info:
  name: Create user
  type: http
  seq: 2

http:
  method: POST
  url: "{{host}}/users/:team?page=1"
  params:
    - name: page
      value: "1"
      type: query
    - name: debug
      value: "true"
      type: query
      disabled: true
    - name: team
      value: core
      type: path
  headers:
    - name: x-app
      value: hermetic
  body:
    type: json
    data: |-
      {
        "name": "Ada"
      }
  auth:
    type: bearer
    token: "{{token}}"

runtime:
  variables:
    - name: retries
      value:
        type: number
        data: "3"
  actions:
    - type: set-variable
      phase: after-response
      selector:
        expression: res.body.id
        method: jsonq
      variable:
        name: user_id
        scope: runtime
  assertions:
    - expression: res.status
      operator: eq
      value: "201"
    - expression: res.body.id
      operator: isNumber
  scripts:
    - type: tests
      code: |-
        test("ok", () => {});

docs: Makes a user.
"#;

    #[test]
    fn a_request_reads_like_its_bru() {
        let file = to_bru(REQUEST).unwrap();
        let r = BruRequest::read(&file, "x");
        assert_eq!(r.name, "Create user");
        assert_eq!(r.method, "post");
        assert_eq!(r.url, "{{host}}/users/:team?page=1");
        assert_eq!((r.params.len(), r.params[1].enabled), (2, false));
        assert_eq!(r.path_params[0].value, "core");
        assert_eq!(r.headers[0].name, "x-app");
        assert_eq!(r.body_mode, "json");
        assert_eq!(r.body, "{\n  \"name\": \"Ada\"\n}");
        assert_eq!(
            (r.auth_mode.as_str(), r.auth[0].value.as_str()),
            ("bearer", "{{token}}")
        );
        assert_eq!(r.vars_pre[0].value, "3");
        assert_eq!(r.vars_post[0].name, "user_id");
        assert_eq!(r.vars_post[0].value, "res.body.id");
        assert_eq!(r.asserts[0].value, "eq 201");
        assert_eq!(r.asserts[1].value, "isNumber");
        assert!(r.tests.contains("test(\"ok\""));
        assert_eq!(r.docs, "Makes a user.");
        let retries = &file.block("vars:pre-request").unwrap().pairs()[0];
        assert_eq!(retries.annotation("number"), Some(String::new()));
    }

    #[test]
    fn folders_and_environments() {
        let folder = to_bru("info:\n  name: Users\n  type: folder\n  seq: 3\nrequest:\n  auth:\n    type: basic\n    username: ada\n    password: pw\n  headers:\n    - name: x-team\n      value: core\n").unwrap();
        assert_eq!(
            folder.block("meta").unwrap().get("seq").as_deref(),
            Some("3")
        );
        assert_eq!(
            folder.block("auth").unwrap().get("mode").as_deref(),
            Some("basic")
        );
        assert_eq!(
            folder
                .block("auth:basic")
                .unwrap()
                .get("username")
                .as_deref(),
            Some("ada")
        );
        assert_eq!(
            folder.block("headers").unwrap().get("x-team").as_deref(),
            Some("core")
        );

        let env = env_to_bru("name: local\nvariables:\n  - name: host\n    value: http://localhost\n  - secret: true\n    name: apiKey\n").unwrap();
        assert_eq!(
            env.block("vars").unwrap().get("host").as_deref(),
            Some("http://localhost")
        );
        assert_eq!(
            env.block("vars:secret").unwrap().body,
            Body::List(vec!["apiKey".into()])
        );
        assert_eq!(
            collection_name("opencollection: 1.0.0\ninfo:\n  name: Shop\n").as_deref(),
            Some("Shop")
        );
    }

    #[test]
    fn graphql_and_other_kinds() {
        let gql = to_bru("info:\n  name: Q\n  type: graphql\ngraphql:\n  url: /gql\n  body:\n    query: \"{ me { id } }\"\n    variables: '{\"a\":1}'\n").unwrap();
        let r = BruRequest::read(&gql, "x");
        assert_eq!(
            (r.method.as_str(), r.body_mode.as_str()),
            ("post", "graphql")
        );
        assert_eq!(r.body, "{ me { id } }");
        assert_eq!(r.graphql_vars, "{\"a\":1}");
        let grpc = to_bru(
            "info:\n  name: G\n  type: grpc\n\ngrpc:\n  url: localhost:50051\n  method: /hello.Greeter/SayHello\n  methodType: unary\n  protoFilePath: protos/hello.proto\n  metadata:\n    - name: x-token\n      value: t0k\n  message:\n    - title: first\n      message: |-\n        {}\n\nruntime:\n  scripts:\n    - type: grpc:after-call-end\n      code: |-\n        console.log(1);\n",
        )
        .unwrap();
        let block = grpc.block("grpc").unwrap();
        assert_eq!(
            (
                block.get("url"),
                block.get("method"),
                block.get("protoPath")
            ),
            (
                Some("localhost:50051".into()),
                Some("/hello.Greeter/SayHello".into()),
                Some("protos/hello.proto".into())
            )
        );
        assert_eq!(
            grpc.block("metadata").unwrap().get("x-token"),
            Some("t0k".into())
        );
        let message = grpc.block("body:grpc").unwrap();
        assert_eq!(
            (message.get("name"), message.get("content")),
            (Some("first".into()), Some("{}".into()))
        );
        assert!(grpc.block("script:grpc:after-call-end").is_some());
        let ws = to_bru("info:\n  name: S\n  type: websocket\n").unwrap();
        assert!(ws.block("ws").is_some());
        assert!(to_bru("- a\n- b\n").is_err());
    }

    #[test]
    fn saving_unchanged_writes_nothing() {
        let r = BruRequest::read(&to_bru(REQUEST).unwrap(), "x");
        assert_eq!(apply(REQUEST, &r).unwrap(), None);
    }

    #[test]
    fn saving_changes_only_what_changed() {
        let mut r = BruRequest::read(&to_bru(REQUEST).unwrap(), "x");
        r.method = "put".into();
        r.params[1].enabled = true;
        r.headers.push(Kv {
            name: "x-new".into(),
            value: "1".into(),
            enabled: false,
            description: String::new(),
        });
        r.asserts[1].value = "isString".into();
        r.vars_post[0].value = "res.body.user.id".into();
        r.docs.clear();
        let out = apply(REQUEST, &r).unwrap().unwrap();
        // It reads back as what was saved.
        assert_eq!(BruRequest::read(&to_bru(&out).unwrap(), "x"), r, "{out}");
        assert!(out.contains("method: PUT"), "{out}");
        assert!(
            out.contains("    - name: x-new\n      value: \"1\"\n      disabled: true\n"),
            "{out}"
        );
        assert!(
            out.contains("    - expression: res.body.id\n      operator: isString\n"),
            "{out}"
        );
        // The action keeps its method and scope; only the expression changed.
        assert!(out.contains("selector:\n        expression: res.body.user.id\n        method: jsonq\n      variable:\n        name: user_id\n        scope: runtime\n"), "{out}");
        // The typed variable stays typed.
        assert!(
            out.contains("value:\n        type: number\n        data: \"3\""),
            "{out}"
        );
        assert!(!out.contains("docs:"), "{out}");
    }

    #[test]
    fn a_new_request_is_what_bruno_writes() {
        let text = new_request("Health", 3);
        assert_eq!(
            text,
            "info:\n  name: Health\n  type: http\n  seq: 3\n\nhttp:\n  method: GET\n  url: \"\"\n  auth: inherit\n"
        );
        let mut r = BruRequest::read(&to_bru(&text).unwrap(), "x");
        r.url = "{{host}}/health".into();
        r.asserts.push(Kv {
            name: "res.status".into(),
            value: "eq 200".into(),
            enabled: true,
            description: String::new(),
        });
        let out = apply(&text, &r).unwrap().unwrap();
        assert_eq!(
            out,
            "info:\n  name: Health\n  type: http\n  seq: 3\n\nhttp:\n  method: GET\n  url: \"{{host}}/health\"\n  auth: inherit\n\nruntime:\n  assertions:\n    - expression: res.status\n      operator: eq\n      value: \"200\"\n"
        );
    }

    #[test]
    fn oauth2_in_yaml() {
        let yaml = "info:\n  name: T\n  type: http\nhttp:\n  method: GET\n  url: x\n  auth:\n    type: oauth2\n    flow: resource_owner_password_credentials\n    accessTokenUrl: https://a/token\n    credentials:\n      clientId: app\n      clientSecret: s\n    resourceOwner:\n      username: ada\n      password: pw\n    tokenConfig:\n      placement:\n        header: Token\n";
        let bru = to_bru(yaml).unwrap();
        let block = bru.block("auth:oauth2").unwrap();
        assert_eq!(block.get("grant_type").as_deref(), Some("password"));
        assert_eq!(block.get("client_id").as_deref(), Some("app"));
        assert_eq!(block.get("username").as_deref(), Some("ada"));
        assert_eq!(block.get("token_header_prefix").as_deref(), Some("Token"));
        // Written back, it keeps OpenCollection's shape.
        let mut r = BruRequest::read(&bru, "T");
        r.auth
            .iter_mut()
            .find(|k| k.name == "client_id")
            .unwrap()
            .value = "app2".into();
        let out = apply(yaml, &r).unwrap().unwrap();
        assert!(
            out.contains("flow: resource_owner_password_credentials"),
            "{out}"
        );
        assert!(out.contains("clientId: app2"), "{out}");
        assert!(out.contains("header: Token"), "{out}");
        assert!(!out.contains("client_id"), "{out}");

        // The authorization code grant, with PKCE.
        let yaml = "info:\n  name: T\n  type: http\nhttp:\n  method: GET\n  url: x\n  auth:\n    type: oauth2\n    flow: authorization_code\n    authorizationUrl: https://a/authorize\n    accessTokenUrl: https://a/token\n    callbackUrl: http://127.0.0.1:7777/cb\n    credentials:\n      clientId: app\n    pkce: {}\n";
        let bru = to_bru(yaml).unwrap();
        let block = bru.block("auth:oauth2").unwrap();
        assert_eq!(
            block.get("grant_type").as_deref(),
            Some("authorization_code")
        );
        assert_eq!(
            block.get("callback_url").as_deref(),
            Some("http://127.0.0.1:7777/cb")
        );
        assert_eq!(block.get("pkce").as_deref(), Some("true"));
        let mut r = BruRequest::read(&bru, "T");
        r.auth.iter_mut().find(|k| k.name == "pkce").unwrap().value = "false".into();
        let out = apply(yaml, &r).unwrap().unwrap();
        assert!(
            out.contains("authorizationUrl: https://a/authorize"),
            "{out}"
        );
        assert!(out.contains("disabled: true"), "{out}");
    }

    #[test]
    fn switching_body_and_auth() {
        let mut r = BruRequest::read(&to_bru(REQUEST).unwrap(), "x");
        r.body_mode = "formUrlEncoded".into();
        r.form = vec![Kv {
            name: "a".into(),
            value: "1".into(),
            enabled: true,
            description: String::new(),
        }];
        r.auth_mode = "apikey".into();
        r.auth = vec![
            Kv {
                name: "key".into(),
                value: "x-key".into(),
                enabled: true,
                description: String::new(),
            },
            Kv {
                name: "value".into(),
                value: "{{k}}".into(),
                enabled: true,
                description: String::new(),
            },
            Kv {
                name: "placement".into(),
                value: "queryparams".into(),
                enabled: true,
                description: String::new(),
            },
        ];
        let out = apply(REQUEST, &r).unwrap().unwrap();
        assert!(out.contains("  body:\n    type: form-urlencoded\n    data:\n      - name: a\n        value: \"1\"\n"), "{out}");
        assert!(out.contains("  auth:\n    type: apikey\n    key: x-key\n    value: \"{{k}}\"\n    placement: query\n"), "{out}");
        // One body per request in YAML: the JSON text is gone.
        r.body.clear();
        assert_eq!(BruRequest::read(&to_bru(&out).unwrap(), "x"), r);
    }

    /// Every request in Bruno's YAML fixtures: saving it unchanged writes
    /// nothing, and saving a change reads back as what was saved.
    #[test]
    fn bruno_e2e_requests_save() {
        let Ok(root) = std::env::var("BRUNO_E2E") else {
            return;
        };
        let mut dirs = vec![std::path::PathBuf::from(root)];
        let mut count = 0;
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
                if !is_yaml(&path) || !path.components().any(|c| c.as_os_str() == "fixtures") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                let Ok(doc) = parse_yaml(&text) else { continue };
                if !matches!(
                    get(&doc, &["info", "type"]).and_then(Value::as_str),
                    Some("http" | "graphql")
                ) {
                    continue;
                }
                let r = BruRequest::read(&to_bru(&text).unwrap(), "x");
                assert_eq!(apply(&text, &r).unwrap(), None, "{}", path.display());
                let mut changed = r.clone();
                changed.url.push_str("/more");
                changed.headers.push(Kv {
                    name: "x-hermetic".into(),
                    value: "1".into(),
                    enabled: true,
                    description: String::new(),
                });
                let out = apply(&text, &changed).unwrap().unwrap();
                let back = BruRequest::read(&to_bru(&out).unwrap(), "x");
                assert_eq!(back, changed, "{}\n{out}", path.display());
                count += 1;
            }
        }
        assert!(count > 100, "{count}");
    }

    /// Every OpenCollection YAML file in Bruno's end-to-end tests reads.
    /// Set BRUNO_E2E to a checkout of Bruno's e2e/tests folder.
    #[test]
    fn bruno_e2e_collections_read() {
        let Ok(root) = std::env::var("BRUNO_E2E") else {
            return;
        };
        let mut dirs = vec![std::path::PathBuf::from(root)];
        let (mut count, mut failed) = (0, Vec::new());
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else if is_yaml(&path) && path.components().any(|c| c.as_os_str() == "fixtures") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    let in_envs = path.parent().is_some_and(|p| p.ends_with("environments"));
                    let result = if in_envs {
                        env_to_bru(&text)
                    } else {
                        to_bru(&text)
                    };
                    // Bruno breaks some files on purpose, to test its errors.
                    let name = path.file_name().unwrap().to_string_lossy();
                    let broken = name.contains("broken") || name.contains("malformed");
                    match (result, broken) {
                        (Ok(_), false) | (Err(_), true) => count += 1,
                        (Ok(_), true) => {
                            failed.push(format!("{}: read, but it's broken", path.display()))
                        }
                        (Err(e), false) => failed.push(format!("{}: {e:#}", path.display())),
                    }
                }
            }
        }
        assert!(failed.is_empty(), "{}", failed.join("\n"));
        assert!(count > 300, "{count}");
    }
}
