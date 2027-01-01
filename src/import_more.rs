//! More importers, into the same Bruno collections as [`crate::import`]:
//! Insomnia (v4 JSON exports and v5 YAML), Hoppscotch collections and
//! environments, and HAR files (a browser's or proxy's record of the
//! requests it made).

use std::collections::BTreeMap;

use regex::Regex;
use serde_json::{Value, json};

use crate::bruno_edit::Kv;
use crate::import::{
    Collection, Item, Request, Shared, blank, description, kv, list, text, value_text,
};

// ---------------------------------------------------------------- Insomnia

/// Insomnia's `{{ _.name }}` (and `{{ name }}`) as `{{name}}`; its
/// template tags (`{% ... %}`) are noted, since only Insomnia runs them.
fn insomnia_text(s: &str, notes: &mut Vec<String>, at: &str) -> String {
    static VAR: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"\{\{\s*(?:_\.)?([A-Za-z0-9_.\-\[\]]+)\s*\}\}").unwrap()
    });
    if s.contains("{%") {
        notes.push(format!("{at}: Insomnia template tags ({{% ... %}}) are kept as text: replace them with variables or a script"));
    }
    VAR.replace_all(s, "{{$1}}").into_owned()
}

/// Nested values flattened to `a.b` and `a[0]` names, as Bruno does.
fn flatten(prefix: &str, value: &Value, out: &mut Vec<Kv>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                let name = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                flatten(&name, v, out);
            }
        }
        Value::Array(items) => {
            for (i, v) in items.iter().enumerate() {
                flatten(&format!("{prefix}[{i}]"), v, out);
            }
        }
        Value::Null => out.push(kv(prefix, "")),
        other => out.push(kv(prefix, &value_text(other))),
    }
}

fn env_rows(data: &Value) -> Vec<Kv> {
    let mut rows = Vec::new();
    flatten("", data, &mut rows);
    rows
}

/// A base environment's rows with a sub-environment's on top.
fn merged(base: &[Kv], over: &[Kv]) -> Vec<Kv> {
    let mut rows: Vec<Kv> = base.to_vec();
    for o in over {
        match rows.iter_mut().find(|r| r.name == o.name) {
            Some(r) => r.value = o.value.clone(),
            None => rows.push(o.clone()),
        }
    }
    rows
}

/// An Insomnia export: v4 (`_type: export`) or v5 (`type:
/// collection.insomnia.rest/5.0`).
pub fn insomnia(doc: &Value) -> Collection {
    if doc.get("resources").is_some() {
        insomnia_v4(doc)
    } else {
        insomnia_v5(doc)
    }
}

fn insomnia_v4(doc: &Value) -> Collection {
    let resources: Vec<&Value> = list(&doc["resources"]).collect();
    let of = |t: &'static str| resources.iter().copied().filter(move |r| r["_type"] == t);
    let workspace = of("workspace").next();
    let mut c = Collection {
        name: workspace
            .and_then(|w| text(&w["name"]))
            .unwrap_or_else(|| "Insomnia".into()),
        ..Default::default()
    };
    let root = workspace.and_then(|w| text(&w["_id"])).unwrap_or_default();
    // Environments: the base one (child of the workspace) and its
    // sub-environments, each with the base's values under its own.
    let base = of("environment").find(|e| text(&e["parentId"]).as_deref() == Some(root.as_str()));
    if let Some(base) = base {
        let base_rows = env_rows(&base["data"]);
        let base_id = text(&base["_id"]).unwrap_or_default();
        let subs: Vec<&Value> = of("environment")
            .filter(|e| text(&e["parentId"]).as_deref() == Some(base_id.as_str()))
            .collect();
        if subs.is_empty() {
            if !base_rows.is_empty() {
                c.envs.push((
                    text(&base["name"]).unwrap_or_else(|| "Base".into()),
                    base_rows,
                ));
            }
        } else {
            for sub in subs {
                let name = text(&sub["name"]).unwrap_or_else(|| "Environment".into());
                c.envs
                    .push((name, merged(&base_rows, &env_rows(&sub["data"]))));
            }
        }
    }
    fn children(
        parent: &str,
        resources: &[&Value],
        notes: &mut Vec<String>,
        at: &str,
    ) -> Vec<Item> {
        let mut kids: Vec<&Value> = resources
            .iter()
            .copied()
            .filter(|r| text(&r["parentId"]).as_deref() == Some(parent))
            .filter(|r| r["_type"] == "request" || r["_type"] == "request_group")
            .collect();
        kids.sort_by(|a, b| {
            a["metaSortKey"]
                .as_f64()
                .unwrap_or(0.0)
                .total_cmp(&b["metaSortKey"].as_f64().unwrap_or(0.0))
        });
        let mut items = Vec::new();
        for r in kids {
            let name = text(&r["name"]).unwrap_or_else(|| "Request".into());
            let here = if at.is_empty() {
                name.clone()
            } else {
                format!("{at} / {name}")
            };
            if r["_type"] == "request_group" {
                let id = text(&r["_id"]).unwrap_or_default();
                items.push(Item::Folder {
                    name,
                    shared: Box::new(insomnia_shared(r, notes, &here)),
                    items: children(&id, resources, notes, &here),
                });
            } else {
                items.push(Item::Request(Box::new(insomnia_request(
                    &name, r, notes, &here,
                ))));
            }
        }
        items
    }
    let mut notes = Vec::new();
    c.items = children(&root, &resources, &mut notes, "");
    c.notes = notes;
    c
}

fn insomnia_v5(doc: &Value) -> Collection {
    let mut c = Collection {
        name: text(&doc["name"]).unwrap_or_else(|| "Insomnia".into()),
        ..Default::default()
    };
    let envs = &doc["environments"];
    if envs.is_object() {
        let base_rows = env_rows(&envs["data"]);
        let subs: Vec<&Value> = list(&envs["subEnvironments"]).collect();
        if subs.is_empty() {
            if !base_rows.is_empty() {
                c.envs.push((
                    text(&envs["name"]).unwrap_or_else(|| "Base".into()),
                    base_rows,
                ));
            }
        } else {
            for sub in subs {
                let name = text(&sub["name"]).unwrap_or_else(|| "Environment".into());
                c.envs
                    .push((name, merged(&base_rows, &env_rows(&sub["data"]))));
            }
        }
    }
    fn items(nodes: &Value, notes: &mut Vec<String>, at: &str) -> Vec<Item> {
        let mut out = Vec::new();
        for node in list(nodes) {
            let name = text(&node["name"]).unwrap_or_else(|| "Request".into());
            let here = if at.is_empty() {
                name.clone()
            } else {
                format!("{at} / {name}")
            };
            if node.get("children").is_some() {
                out.push(Item::Folder {
                    name,
                    shared: Box::new(insomnia_shared(node, notes, &here)),
                    items: items(&node["children"], notes, &here),
                });
            } else {
                out.push(Item::Request(Box::new(insomnia_request(
                    &name, node, notes, &here,
                ))));
            }
        }
        out
    }
    let mut notes = Vec::new();
    c.items = items(&doc["collection"], &mut notes, "");
    c.notes = notes;
    c
}

/// A folder's environment, headers, auth and scripts.
fn insomnia_shared(node: &Value, notes: &mut Vec<String>, at: &str) -> Shared {
    let mut shared = Shared::default();
    let env = &node["environment"];
    shared.vars = env_rows(env);
    for h in list(&node["headers"]) {
        if let Some(name) = text(&h["name"]) {
            shared.headers.push(Kv {
                enabled: h["disabled"] != json!(true),
                ..kv(&name, &insomnia_text(&value_text(&h["value"]), notes, at))
            });
        }
    }
    let auth = node.get("authentication").or(node.get("auth"));
    if let Some(auth) = auth.filter(|a| a.as_object().is_some_and(|o| !o.is_empty())) {
        let (mode, rows) = insomnia_auth(auth, notes, at);
        shared.auth_mode = mode;
        shared.auth = rows;
    }
    let (pre, post) = insomnia_scripts(node);
    shared.script_pre = pre;
    shared.script_post = post;
    shared.docs = description(&node["description"]);
    shared
}

fn insomnia_scripts(node: &Value) -> (String, String) {
    let pre = text(&node["scripts"]["preRequest"]).or_else(|| text(&node["preRequestScript"]));
    let post =
        text(&node["scripts"]["afterResponse"]).or_else(|| text(&node["afterResponseScript"]));
    (pre.unwrap_or_default(), post.unwrap_or_default())
}

fn insomnia_request(name: &str, r: &Value, notes: &mut Vec<String>, at: &str) -> Request {
    let method = text(&r["method"]).unwrap_or_else(|| "GET".into());
    let url = insomnia_text(&value_text(&r["url"]), notes, at);
    let mut b = blank(name, &method, &url);
    for p in list(&r["parameters"]) {
        if let Some(n) = text(&p["name"]) {
            b.params.push(Kv {
                enabled: p["disabled"] != json!(true),
                ..kv(&n, &insomnia_text(&value_text(&p["value"]), notes, at))
            });
        }
    }
    // Query parameters that are on go in Bruno's URL too.
    let on: Vec<String> = b
        .params
        .iter()
        .filter(|p| p.enabled)
        .map(|p| format!("{}={}", p.name, p.value))
        .collect();
    if !on.is_empty() && !b.url.contains('?') {
        b.url = format!("{}?{}", b.url, on.join("&"));
    }
    for p in list(&r["pathParameters"]) {
        if let Some(n) = text(&p["name"]) {
            b.path_params
                .push(kv(&n, &insomnia_text(&value_text(&p["value"]), notes, at)));
        }
    }
    for h in list(&r["headers"]) {
        if let Some(n) = text(&h["name"]) {
            b.headers.push(Kv {
                enabled: h["disabled"] != json!(true),
                ..kv(&n, &insomnia_text(&value_text(&h["value"]), notes, at))
            });
        }
    }
    let mut multipart = Vec::new();
    let body = &r["body"];
    let mime = body["mimeType"].as_str().unwrap_or("");
    let body_text = insomnia_text(&value_text(&body["text"]), notes, at);
    match mime {
        "" => {}
        m if m.contains("json") => {
            b.body_mode = "json".into();
            b.body = body_text;
        }
        m if m.contains("xml") => {
            b.body_mode = "xml".into();
            b.body = body_text;
        }
        "application/x-www-form-urlencoded" => {
            b.body_mode = "formUrlEncoded".into();
            for p in list(&body["params"]) {
                if let Some(n) = text(&p["name"]) {
                    b.form.push(Kv {
                        enabled: p["disabled"] != json!(true),
                        ..kv(&n, &insomnia_text(&value_text(&p["value"]), notes, at))
                    });
                }
            }
        }
        "multipart/form-data" => {
            b.body_mode = "multipartForm".into();
            for p in list(&body["params"]) {
                if p["type"] == "file" {
                    notes.push(format!(
                        "{at}: the file field {:?} isn't imported",
                        value_text(&p["name"])
                    ));
                    continue;
                }
                if let Some(n) = text(&p["name"]) {
                    multipart.push(Kv {
                        enabled: p["disabled"] != json!(true),
                        ..kv(&n, &insomnia_text(&value_text(&p["value"]), notes, at))
                    });
                }
            }
        }
        "application/graphql" => {
            b.body_mode = "graphql".into();
            let g: Value = serde_json::from_str(&body_text).unwrap_or(Value::Null);
            b.body = value_text(&g["query"]);
            if !g["variables"].is_null() {
                b.graphql_vars = serde_json::to_string_pretty(&g["variables"]).unwrap_or_default();
            }
        }
        "application/octet-stream" => notes.push(format!("{at}: a file body isn't imported")),
        _ => {
            b.body_mode = "text".into();
            b.body = body_text;
        }
    }
    if let Some(auth) = r.get("authentication").filter(|a| !a.is_null()) {
        let (mode, rows) = if auth.as_object().is_some_and(|o| o.is_empty()) {
            ("inherit".to_string(), Vec::new())
        } else {
            insomnia_auth(auth, notes, at)
        };
        b.auth_mode = mode;
        b.auth = rows;
    }
    let (pre, post) = insomnia_scripts(r);
    b.script_pre = pre;
    b.tests = post;
    b.docs = description(&r["description"]);
    Request { bru: b, multipart }
}

fn insomnia_auth(a: &Value, notes: &mut Vec<String>, at: &str) -> (String, Vec<Kv>) {
    if a["disabled"] == json!(true) {
        return ("none".into(), Vec::new());
    }
    let f = |k: &str| insomnia_text(&value_text(&a[k]), &mut Vec::new(), at);
    match a["type"].as_str().unwrap_or("") {
        "none" => ("none".into(), Vec::new()),
        "inherit" => ("inherit".into(), Vec::new()),
        "basic" => (
            "basic".into(),
            vec![
                kv("username", &f("username")),
                kv("password", &f("password")),
            ],
        ),
        "bearer" => {
            let prefix = f("prefix");
            if !prefix.is_empty() && !prefix.eq_ignore_ascii_case("bearer") {
                notes.push(format!("{at}: the token prefix {prefix:?} became Bearer"));
            }
            ("bearer".into(), vec![kv("token", &f("token"))])
        }
        "apikey" => {
            let placement = if a["addTo"] == "queryParams" {
                "queryparams"
            } else {
                "header"
            };
            if a["addTo"] == "cookie" {
                notes.push(format!(
                    "{at}: an API key sent as a cookie is sent as a header"
                ));
            }
            (
                "apikey".into(),
                vec![
                    kv("key", &f("key")),
                    kv("value", &f("value")),
                    kv("placement", placement),
                ],
            )
        }
        "digest" => (
            "digest".into(),
            vec![
                kv("username", &f("username")),
                kv("password", &f("password")),
            ],
        ),
        "iam" => (
            "awsv4".into(),
            vec![
                kv("accessKeyId", &f("accessKeyId")),
                kv("secretAccessKey", &f("secretAccessKey")),
                kv("sessionToken", &f("sessionToken")),
                kv("service", &f("service")),
                kv("region", &f("region")),
            ],
        ),
        "oauth2" => {
            let grant = match a["grantType"].as_str().unwrap_or("") {
                "password" => "password",
                "client_credentials" => "client_credentials",
                "authorization_code" => "authorization_code",
                other => {
                    notes.push(format!("{at}: the OAuth 2 grant {other:?} isn't supported; set one up in the Auth tab"));
                    "client_credentials"
                }
            };
            let prefix = match f("tokenPrefix") {
                p if p.is_empty() => "Bearer".to_string(),
                p => p,
            };
            let mut rows = vec![
                kv("grant_type", grant),
                kv("access_token_url", &f("accessTokenUrl")),
                kv("client_id", &f("clientId")),
                kv("client_secret", &f("clientSecret")),
                kv("scope", &f("scope")),
                kv(
                    "credentials_placement",
                    if a["credentialsInBody"] == json!(false) {
                        "basic_auth_header"
                    } else {
                        "body"
                    },
                ),
                kv("token_placement", "header"),
                kv("token_header_prefix", &prefix),
            ];
            if grant == "password" {
                rows.push(kv("username", &f("username")));
                rows.push(kv("password", &f("password")));
            }
            if grant == "authorization_code" {
                rows.push(kv("authorization_url", &f("authorizationUrl")));
                rows.push(kv(
                    "callback_url",
                    &crate::import::local_callback(&f("redirectUrl"), notes, at),
                ));
                rows.push(kv(
                    "pkce",
                    if a["usePkce"] == json!(true) {
                        "true"
                    } else {
                        "false"
                    },
                ));
            }
            ("oauth2".into(), rows)
        }
        other => {
            notes.push(format!(
                "{at}: {other} auth isn't supported and wasn't imported"
            ));
            ("none".into(), Vec::new())
        }
    }
}

// ---------------------------------------------------------------- Hoppscotch

/// Hoppscotch's `<<name>>` variables as `{{name}}`.
fn hopp_text(s: &str) -> String {
    static VAR: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"<<\s*([A-Za-z0-9_.\-]+)\s*>>").unwrap());
    VAR.replace_all(s, "{{$1}}").into_owned()
}

/// A Hoppscotch collection export (one collection, or a list of them: each
/// becomes a folder).
pub fn hoppscotch(doc: &Value) -> Collection {
    let mut notes = Vec::new();
    match doc {
        Value::Array(cols) if cols.len() == 1 => hopp_collection(&cols[0], &mut notes),
        Value::Array(cols) => {
            let mut c = Collection {
                name: "Hoppscotch".into(),
                ..Default::default()
            };
            for col in cols {
                let name = text(&col["name"]).unwrap_or_else(|| "Collection".into());
                let inner = hopp_collection(col, &mut notes);
                c.items.push(Item::Folder {
                    name,
                    shared: Box::new(inner.shared),
                    items: inner.items,
                });
            }
            c.notes = notes;
            c
        }
        col => hopp_collection(col, &mut notes),
    }
}

fn hopp_collection(col: &Value, notes: &mut Vec<String>) -> Collection {
    let name = text(&col["name"]).unwrap_or_else(|| "Hoppscotch".into());
    let mut c = Collection {
        name: name.clone(),
        shared: hopp_shared(col, notes, &name),
        items: hopp_items(col, notes, ""),
        ..Default::default()
    };
    c.notes = std::mem::take(notes);
    if hopp_has_pw_scripts(col) {
        c.notes.push(
            "Hoppscotch scripts (pw.*) are kept as they are: Hermetic runs bru, pm and client scripts, so rewrite them in the Script and Tests tabs".into(),
        );
    }
    c
}

fn hopp_has_pw_scripts(col: &Value) -> bool {
    list(&col["requests"]).any(|r| {
        value_text(&r["preRequestScript"]).contains("pw.")
            || value_text(&r["testScript"]).contains("pw.")
    }) || list(&col["folders"]).any(hopp_has_pw_scripts)
}

fn hopp_shared(node: &Value, notes: &mut Vec<String>, at: &str) -> Shared {
    let mut s = Shared::default();
    for h in list(&node["headers"]) {
        if let Some(k) = text(&h["key"]) {
            s.headers.push(Kv {
                enabled: h["active"] != json!(false),
                ..kv(&k, &hopp_text(&value_text(&h["value"])))
            });
        }
    }
    for v in list(&node["variables"]) {
        if let Some(k) = text(&v["key"]) {
            s.vars
                .push(kv(&k, &hopp_text(&value_text(&v["value"]).to_string())));
        }
    }
    if node["auth"].is_object() {
        let (mode, rows) = hopp_auth(&node["auth"], notes, at);
        s.auth_mode = mode;
        s.auth = rows;
    }
    s.docs = description(&node["description"]);
    s
}

fn hopp_items(node: &Value, notes: &mut Vec<String>, at: &str) -> Vec<Item> {
    let mut items = Vec::new();
    for f in list(&node["folders"]) {
        let name = text(&f["name"]).unwrap_or_else(|| "Folder".into());
        let here = if at.is_empty() {
            name.clone()
        } else {
            format!("{at} / {name}")
        };
        items.push(Item::Folder {
            name,
            shared: Box::new(hopp_shared(f, notes, &here)),
            items: hopp_items(f, notes, &here),
        });
    }
    for r in list(&node["requests"]) {
        let name = text(&r["name"]).unwrap_or_else(|| "Request".into());
        let here = if at.is_empty() {
            name.clone()
        } else {
            format!("{at} / {name}")
        };
        items.push(Item::Request(Box::new(hopp_request(
            &name, r, notes, &here,
        ))));
    }
    items
}

fn hopp_request(name: &str, r: &Value, notes: &mut Vec<String>, at: &str) -> Request {
    let method = text(&r["method"]).unwrap_or_else(|| "GET".into());
    let mut b = blank(name, &method, &hopp_text(&value_text(&r["endpoint"])));
    for p in list(&r["params"]) {
        if let Some(k) = text(&p["key"]) {
            b.params.push(Kv {
                enabled: p["active"] != json!(false),
                ..kv(&k, &hopp_text(&value_text(&p["value"])))
            });
        }
    }
    let on: Vec<String> = b
        .params
        .iter()
        .filter(|p| p.enabled)
        .map(|p| format!("{}={}", p.name, p.value))
        .collect();
    if !on.is_empty() && !b.url.contains('?') {
        b.url = format!("{}?{}", b.url, on.join("&"));
    }
    for h in list(&r["headers"]) {
        if let Some(k) = text(&h["key"]) {
            b.headers.push(Kv {
                enabled: h["active"] != json!(false),
                ..kv(&k, &hopp_text(&value_text(&h["value"])))
            });
        }
    }
    for v in list(&r["requestVariables"]) {
        if let Some(k) = text(&v["key"]) {
            b.vars_pre.push(Kv {
                enabled: v["active"] != json!(false),
                ..kv(&k, &hopp_text(&value_text(&v["value"])))
            });
        }
    }
    let mut multipart = Vec::new();
    let body = &r["body"];
    let content_type = body["contentType"].as_str().unwrap_or("");
    let raw = hopp_text(&value_text(&body["body"]));
    match content_type {
        "" => {}
        t if t.contains("json") => {
            b.body_mode = "json".into();
            b.body = raw;
        }
        t if t.contains("xml") => {
            b.body_mode = "xml".into();
            b.body = raw;
        }
        "application/x-www-form-urlencoded" => {
            b.body_mode = "formUrlEncoded".into();
            // Hoppscotch keeps these as "key: value" lines.
            for line in raw.lines().filter(|l| !l.trim().is_empty()) {
                let (off, line) = match line.trim_start().strip_prefix('#') {
                    Some(rest) => (true, rest),
                    None => (false, line),
                };
                let (k, v) = line.split_once(':').unwrap_or((line, ""));
                b.form.push(Kv {
                    enabled: !off,
                    ..kv(k.trim(), v.trim())
                });
            }
        }
        "multipart/form-data" => {
            b.body_mode = "multipartForm".into();
            for row in list(&body["body"]) {
                if row["isFile"] == json!(true) {
                    notes.push(format!(
                        "{at}: the file field {:?} isn't imported",
                        value_text(&row["key"])
                    ));
                    continue;
                }
                if let Some(k) = text(&row["key"]) {
                    multipart.push(Kv {
                        enabled: row["active"] != json!(false),
                        ..kv(&k, &hopp_text(&value_text(&row["value"])))
                    });
                }
            }
        }
        _ => {
            b.body_mode = "text".into();
            b.body = raw;
        }
    }
    if r["auth"].is_object() {
        let (mode, rows) = hopp_auth(&r["auth"], notes, at);
        b.auth_mode = mode;
        b.auth = rows;
    }
    b.script_pre = value_text(&r["preRequestScript"]);
    b.tests = value_text(&r["testScript"]);
    Request { bru: b, multipart }
}

fn hopp_auth(a: &Value, notes: &mut Vec<String>, at: &str) -> (String, Vec<Kv>) {
    if a["authActive"] == json!(false) {
        return ("none".into(), Vec::new());
    }
    let f = |k: &str| hopp_text(&value_text(&a[k]));
    match a["authType"].as_str().unwrap_or("none") {
        "none" => ("none".into(), Vec::new()),
        "inherit" => ("inherit".into(), Vec::new()),
        "basic" => (
            "basic".into(),
            vec![
                kv("username", &f("username")),
                kv("password", &f("password")),
            ],
        ),
        "bearer" => ("bearer".into(), vec![kv("token", &f("token"))]),
        "api-key" => {
            let placement = if a["addTo"] == "QUERY_PARAMS" {
                "queryparams"
            } else {
                "header"
            };
            (
                "apikey".into(),
                vec![
                    kv("key", &f("key")),
                    kv("value", &f("value")),
                    kv("placement", placement),
                ],
            )
        }
        "digest" => (
            "digest".into(),
            vec![
                kv("username", &f("username")),
                kv("password", &f("password")),
            ],
        ),
        "aws-signature" => (
            "awsv4".into(),
            vec![
                kv("accessKeyId", &f("accessKey")),
                kv("secretAccessKey", &f("secretKey")),
                kv("sessionToken", &f("serviceToken")),
                kv("service", &f("serviceName")),
                kv("region", &f("region")),
            ],
        ),
        "oauth-2" => {
            let g = &a["grantTypeInfo"];
            let gf = |k: &str| hopp_text(&value_text(&g[k]));
            let grant = match g["grantType"].as_str().unwrap_or("") {
                "CLIENT_CREDENTIALS" => "client_credentials",
                "PASSWORD" => "password",
                "AUTHORIZATION_CODE" => "authorization_code",
                other => {
                    notes.push(format!("{at}: the OAuth 2 grant {other:?} isn't supported; set one up in the Auth tab"));
                    "client_credentials"
                }
            };
            let mut rows = vec![
                kv("grant_type", grant),
                kv("access_token_url", &gf("tokenEndpoint")),
                kv("client_id", &gf("clientID")),
                kv("client_secret", &gf("clientSecret")),
                kv("scope", &gf("scopes")),
                kv("credentials_placement", "body"),
                kv(
                    "token_placement",
                    if a["addTo"] == "QUERY_PARAMS" {
                        "url"
                    } else {
                        "header"
                    },
                ),
                kv("token_header_prefix", "Bearer"),
            ];
            if grant == "password" {
                rows.push(kv("username", &gf("username")));
                rows.push(kv("password", &gf("password")));
            }
            if grant == "authorization_code" {
                rows.push(kv("authorization_url", &gf("authEndpoint")));
                rows.push(kv(
                    "callback_url",
                    &crate::import::local_callback(&gf("redirectURI"), notes, at),
                ));
                rows.push(kv(
                    "pkce",
                    if g["isPKCE"] == json!(true) {
                        "true"
                    } else {
                        "false"
                    },
                ));
            }
            ("oauth2".into(), rows)
        }
        other => {
            notes.push(format!(
                "{at}: {other} auth isn't supported and wasn't imported"
            ));
            ("none".into(), Vec::new())
        }
    }
}

/// A Hoppscotch environment export (one, or a list).
pub fn hoppscotch_environments(doc: &Value) -> Vec<(String, Vec<Kv>)> {
    let one = |e: &Value| {
        let name = text(&e["name"]).unwrap_or_else(|| "Environment".into());
        let rows = list(&e["variables"])
            .filter_map(|v| {
                let value = if v
                    .get("currentValue")
                    .is_some_and(|c| !c.as_str().unwrap_or("").is_empty())
                {
                    &v["currentValue"]
                } else if v.get("initialValue").is_some() {
                    &v["initialValue"]
                } else {
                    &v["value"]
                };
                text(&v["key"]).map(|k| kv(&k, &value_text(value)))
            })
            .collect();
        (name, rows)
    };
    match doc {
        Value::Array(items) => items.iter().map(one).collect(),
        e => vec![one(e)],
    }
}

// ---------------------------------------------------------------- HAR

/// Headers a HAR has that a request file shouldn't: what the browser adds
/// by itself, and cookies.
const HAR_SKIPPED_HEADERS: &[&str] = &[
    "host",
    "content-length",
    "connection",
    "accept-encoding",
    "user-agent",
    "cookie",
    "origin",
    "referer",
    "priority",
    "pragma",
    "cache-control",
    "upgrade-insecure-requests",
];

/// A HAR file: the API calls it recorded (pages, scripts, styles, images
/// and fonts are left out), a request each, with `{{baseUrl}}` for the
/// origin most of them went to.
pub fn har(doc: &Value, name: &str) -> Collection {
    let mut c = Collection {
        name: name.to_string(),
        ..Default::default()
    };
    let entries: Vec<&Value> = list(&doc["log"]["entries"])
        .filter(|e| is_api_call(e))
        .collect();
    let skipped = list(&doc["log"]["entries"]).count() - entries.len();
    if skipped > 0 {
        c.notes.push(format!(
            "{skipped} page, script, style, image or font loads were left out"
        ));
    }
    let mut origins: BTreeMap<String, usize> = BTreeMap::new();
    for e in &entries {
        if let Ok(u) = url::Url::parse(&value_text(&e["request"]["url"])) {
            *origins.entry(u.origin().ascii_serialization()).or_default() += 1;
        }
    }
    let base = origins
        .iter()
        .max_by_key(|(_, n)| **n)
        .map(|(o, _)| o.clone());
    if let Some(base) = &base {
        c.envs.push(("har".into(), vec![kv("baseUrl", base)]));
    }
    let mut seen = std::collections::HashSet::new();
    let mut hidden_auth = false;
    let mut hidden_cookies = false;
    for e in entries {
        let r = &e["request"];
        let method = text(&r["method"]).unwrap_or_else(|| "GET".into());
        let full = value_text(&r["url"]);
        let body_text = value_text(&r["postData"]["text"]);
        if !seen.insert((method.clone(), full.clone(), body_text.clone())) {
            continue;
        }
        let url = match &base {
            Some(b) if full.starts_with(b.as_str()) => {
                format!("{{{{baseUrl}}}}{}", &full[b.len()..])
            }
            _ => full.clone(),
        };
        let path = url::Url::parse(&full)
            .map(|u| u.path().to_string())
            .unwrap_or_else(|_| full.clone());
        let mut b = blank(&format!("{method} {path}"), &method, &url);
        if let Ok(u) = url::Url::parse(&full) {
            for (k, v) in u.query_pairs() {
                b.params.push(kv(&k, &v));
            }
        }
        for h in list(&r["headers"]) {
            let Some(n) = text(&h["name"]) else { continue };
            let lower = n.to_ascii_lowercase();
            if lower.starts_with(':')
                || lower.starts_with("sec-")
                || HAR_SKIPPED_HEADERS.contains(&lower.as_str())
            {
                hidden_cookies |= lower == "cookie";
                continue;
            }
            // Keep secrets out of the files: a variable stands in.
            let value = if lower == "authorization" {
                hidden_auth = true;
                "{{authorization}}".to_string()
            } else {
                value_text(&h["value"])
            };
            if !b.headers.iter().any(|x| x.name.eq_ignore_ascii_case(&n)) {
                b.headers.push(kv(&n, &value));
            }
        }
        let mime = r["postData"]["mimeType"].as_str().unwrap_or("");
        if !body_text.is_empty() || r["postData"]["params"].is_array() {
            match mime.split(';').next().unwrap_or("").trim() {
                m if m.contains("json") => {
                    b.body_mode = "json".into();
                    b.body = serde_json::from_str::<Value>(&body_text)
                        .ok()
                        .and_then(|v| serde_json::to_string_pretty(&v).ok())
                        .unwrap_or(body_text);
                }
                m if m.contains("xml") => {
                    b.body_mode = "xml".into();
                    b.body = body_text;
                }
                "application/x-www-form-urlencoded" => {
                    b.body_mode = "formUrlEncoded".into();
                    let pairs: Vec<(String, String)> =
                        url::form_urlencoded::parse(body_text.as_bytes())
                            .map(|(k, v)| (k.into_owned(), v.into_owned()))
                            .collect();
                    b.form = pairs.iter().map(|(k, v)| kv(k, v)).collect();
                }
                "multipart/form-data" => {
                    b.body_mode = "multipartForm".into();
                    c.notes.push(format!(
                        "{method} {path}: its multipart body isn't imported"
                    ));
                }
                _ => {
                    b.body_mode = "text".into();
                    b.body = body_text;
                }
            }
        }
        c.items.push(Item::Request(Box::new(Request {
            bru: b,
            multipart: Vec::new(),
        })));
    }
    if hidden_auth {
        c.notes.push("Authorization headers became {{authorization}}: set it in an environment or with --var".into());
        if let Some((_, rows)) = c.envs.first_mut() {
            rows.push(kv("authorization", ""));
        }
    }
    if hidden_cookies {
        c.notes.push("cookies were left out".into());
    }
    c
}

/// True for a HAR entry that called an API, rather than loading a page or
/// its scripts, styles, images or fonts.
fn is_api_call(e: &Value) -> bool {
    if let Some(kind) = e["_resourceType"].as_str() {
        return matches!(kind, "xhr" | "fetch" | "other" | "");
    }
    let mime = e["response"]["content"]["mimeType"]
        .as_str()
        .unwrap_or("")
        .to_ascii_lowercase();
    let method = e["request"]["method"].as_str().unwrap_or("GET");
    method != "GET"
        || ![
            "text/html",
            "javascript",
            "text/css",
            "image/",
            "font/",
            "video/",
            "audio/",
            "wasm",
        ]
        .iter()
        .any(|m| mime.contains(m))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::{Written, write};

    fn requests(items: &[Item]) -> Vec<&Request> {
        let mut out = Vec::new();
        for i in items {
            match i {
                Item::Request(r) => out.push(r.as_ref()),
                Item::Folder { items, .. } => out.extend(requests(items)),
            }
        }
        out
    }

    #[test]
    fn insomnia_v5() {
        let doc: Value = serde_yaml_ng::from_str(
            r#"
type: collection.insomnia.rest/5.0
name: Shop
collection:
  - name: Users
    environment: { page: 1 }
    children:
      - url: "{{ _.base_url }}/users"
        name: Create
        method: POST
        headers: [{ name: Authorization, value: "Bearer {{ _.token }}" }]
        parameters: [{ name: dry, value: "1" }, { name: off, value: "x", disabled: true }]
        body: { mimeType: application/json, text: '{"name":"ada"}' }
        authentication: { type: basic, username: ada, password: "{{ _.pw }}" }
        scripts: { preRequest: "insomnia.environment.set('a', 1)", afterResponse: "insomnia.test('ok', () => {})" }
environments:
  name: Base
  data: { base_url: https://api.test, user: { roles: [admin, dev] } }
  subEnvironments:
    - name: Staging
      data: { base_url: https://staging.test }
"#,
        )
        .unwrap();
        let c = insomnia(&doc);
        assert_eq!(c.name, "Shop");
        let Item::Folder {
            name,
            shared,
            items,
        } = &c.items[0]
        else {
            panic!()
        };
        assert_eq!(name, "Users");
        assert_eq!(shared.vars[0].name, "page");
        let Item::Request(r) = &items[0] else {
            panic!()
        };
        let b = &r.bru;
        assert_eq!(b.method, "post");
        assert_eq!(b.url, "{{base_url}}/users?dry=1");
        assert_eq!(b.headers[0].value, "Bearer {{token}}");
        assert!(!b.params[1].enabled);
        assert_eq!(
            (b.body_mode.as_str(), b.body.as_str()),
            ("json", r#"{"name":"ada"}"#)
        );
        assert_eq!(b.auth_mode, "basic");
        assert_eq!(b.auth[1].value, "{{pw}}");
        assert!(b.script_pre.contains("insomnia.environment.set"));
        assert_eq!(c.envs.len(), 1);
        let (env, rows) = &c.envs[0];
        assert_eq!(env, "Staging");
        let get = |n: &str| rows.iter().find(|r| r.name == n).map(|r| r.value.as_str());
        assert_eq!(get("base_url"), Some("https://staging.test"));
        assert_eq!(get("user.roles[1]"), Some("dev"));
    }

    #[test]
    fn hoppscotch_collection() {
        let doc = json!({
            "v": 2, "name": "Pets",
            "auth": { "authType": "bearer", "authActive": true, "token": "<<token>>" },
            "headers": [], "variables": [{ "key": "base", "value": "https://pets.test" }],
            "folders": [{ "v": 2, "name": "Admin", "folders": [], "requests": [], "auth": { "authType": "inherit", "authActive": true }, "headers": [] }],
            "requests": [{
                "v": "6", "name": "Add", "method": "POST", "endpoint": "<<base>>/pets",
                "params": [{ "key": "q", "value": "1", "active": true }],
                "headers": [{ "key": "X-Id", "value": "<<id>>", "active": false }],
                "body": { "contentType": "application/x-www-form-urlencoded", "body": "name: rex\n#age: 3" },
                "auth": { "authType": "api-key", "authActive": true, "key": "k", "value": "<<key>>", "addTo": "QUERY_PARAMS" },
                "preRequestScript": "", "testScript": "pw.test('ok', () => {})",
                "requestVariables": []
            }]
        });
        let c = hoppscotch(&doc);
        assert_eq!(c.shared.auth_mode, "bearer");
        assert_eq!(c.shared.auth[0].value, "{{token}}");
        let r = &requests(&c.items)[0].bru;
        assert_eq!(r.url, "{{base}}/pets?q=1");
        assert!(!r.headers[0].enabled);
        assert_eq!(r.form.len(), 2);
        assert!(!r.form[1].enabled);
        assert_eq!(r.auth[2].value, "queryparams");
        assert!(c.notes.iter().any(|n| n.contains("pw.")));
        let envs = hoppscotch_environments(
            &json!([{ "name": "dev", "variables": [{ "key": "base", "value": "x" }] }]),
        );
        assert_eq!(envs[0].1[0].value, "x");
    }

    #[test]
    fn har_file() {
        let doc = json!({ "log": { "entries": [
            { "_resourceType": "document", "request": { "method": "GET", "url": "https://app.test/", "headers": [] }, "response": {} },
            { "_resourceType": "fetch", "request": { "method": "POST", "url": "https://api.test/v1/orders?src=web",
                "headers": [
                    { "name": ":authority", "value": "api.test" },
                    { "name": "Content-Type", "value": "application/json" },
                    { "name": "Authorization", "value": "Bearer secret-token" },
                    { "name": "Cookie", "value": "sid=1" }
                ],
                "postData": { "mimeType": "application/json", "text": "{\"item\":1}" } }, "response": {} },
            { "_resourceType": "xhr", "request": { "method": "GET", "url": "https://api.test/v1/orders/7", "headers": [] }, "response": {} },
            { "_resourceType": "xhr", "request": { "method": "GET", "url": "https://api.test/v1/orders/7", "headers": [] }, "response": {} }
        ]}});
        let c = har(&doc, "shop");
        let rs = requests(&c.items);
        assert_eq!(rs.len(), 2, "the page load and the repeat are left out");
        let post = &rs[0].bru;
        assert_eq!(post.name, "POST /v1/orders");
        assert_eq!(post.url, "{{baseUrl}}/v1/orders?src=web");
        assert_eq!(post.params[0].name, "src");
        assert_eq!(post.body_mode, "json");
        assert!(post.body.contains("\"item\": 1"));
        let names: Vec<&str> = post.headers.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(names, ["Content-Type", "Authorization"]);
        assert_eq!(post.headers[1].value, "{{authorization}}");
        assert_eq!(c.envs[0].1[0].value, "https://api.test");
        assert!(c.notes.iter().any(|n| n.contains("1 page")));
        assert!(!format!("{:?}", c).contains("secret-token"));
    }

    #[test]
    fn brunos_insomnia_fixtures() {
        let Ok(e2e) = std::env::var("BRUNO_E2E") else {
            return;
        };
        let dir = std::path::Path::new(&e2e).join("import/insomnia/fixtures");
        for name in [
            "insomnia-v4.json",
            "insomnia-v4-with-envs.json",
            "insomnia-v5.yaml",
            "insomnia-v5-with-envs.yaml",
            "insomnia-v5-unquoted-query-params.yaml",
            "insomnia-v5-dates.yaml",
        ] {
            let (kind, doc) = crate::import::read(&dir.join(name)).unwrap();
            assert_eq!(kind, crate::import::Kind::Insomnia, "{name}");
            let c = insomnia(&doc);
            assert!(!requests(&c.items).is_empty(), "{name}");
            let out =
                std::env::temp_dir().join(format!("hermetic-ins-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&out);
            let Written { requests: n, .. } = write(&c, &out).unwrap();
            assert!(n > 0);
            crate::testfile::TestFile::load_any(&out).unwrap_or_else(|e| panic!("{name}: {e:#}"));
            std::fs::remove_dir_all(&out).unwrap();
        }
        // The v4 environments, as Bruno's test expects them.
        let (_, doc) = crate::import::read(&dir.join("insomnia-v4-with-envs.json")).unwrap();
        let c = insomnia(&doc);
        let names: Vec<&str> = c.envs.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["Staging", "Development"]);
        let staging = &c.envs[0].1;
        let get = |n: &str| {
            staging
                .iter()
                .find(|r| r.name == n)
                .map(|r| r.value.as_str())
        };
        assert_eq!(get("user.name"), Some("staging_admin"));
        assert_eq!(get("user.roles[0]"), Some("admin"));
        assert_eq!(get("config.timeout"), Some("60000"));
        assert!(
            crate::import::read(&dir.join("insomnia-malformed.json")).is_err()
                || insomnia(
                    &crate::import::read(&dir.join("insomnia-malformed.json"))
                        .unwrap()
                        .1
                )
                .items
                .is_empty()
        );
    }
}
