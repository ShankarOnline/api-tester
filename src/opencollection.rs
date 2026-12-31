//! OpenCollection YAML, Bruno's newer collection format: a folder with an
//! `opencollection.yml`, a `.yml` file per request, `folder.yml` in folders
//! and `environments/*.yml`.
//!
//! Each file is read into the same [`BruFile`] a `.bru` file gives, so the
//! rest of Hermetic (running, the app's tree and editor) works the same for
//! both formats. Writing YAML back comes later; for now these files are
//! read-only in the app.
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
        // Kinds Hermetic doesn't send: a block that says what it is.
        "grpc" => blocks.push(Block::new("grpc", Body::Dict(Vec::new()))),
        "websocket" => blocks.push(Block::new("ws", Body::Dict(Vec::new()))),
        // The collection itself, or a folder.
        _ => shared(doc.get("request"), &mut blocks),
    }
    blocks.extend(text_block("docs", text(doc.get("docs"))));
    let mut file = BruFile::default();
    file.blocks = blocks;
    Ok(file)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bruno_edit::BruRequest;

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
        let ws = to_bru("info:\n  name: S\n  type: websocket\n").unwrap();
        assert!(ws.block("ws").is_some());
        assert!(to_bru("- a\n- b\n").is_err());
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
