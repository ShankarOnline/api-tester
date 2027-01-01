//! Editing one Bruno request: what the app's Bruno editor shows, read from
//! a `.bru` file and saved back into it.
//!
//! The editor works on [`BruRequest`], which has the same parts as Bruno's
//! request tabs. Saving changes only the blocks that changed; a block that
//! becomes empty is removed, and a new one goes where Bruno puts it. Blocks
//! the editor doesn't know (settings, examples, gRPC...) are kept as they
//! are.
//!
//! The block names and their order follow Bruno's `jsonToBru`
//! (<https://github.com/usebruno/bruno>, packages/bruno-lang/v2/src),
//! Copyright (c) 2022 Anoop M D, Anusree P S and Contributors, MIT License.
//! See THIRD_PARTY.md.

use serde::{Deserialize, Serialize};

use crate::bru::{Block, Body, BruFile, Pair, Value};

/// One row of a table: a header, a parameter, a variable, an assertion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Kv {
    pub name: String,
    pub value: String,
    pub enabled: bool,
    /// Bruno's `@description(...)`, OpenCollection's `description`.
    #[serde(default)]
    pub description: String,
}

/// A request as Bruno's tabs show it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BruRequest {
    pub name: String,
    /// Lowercase, as Bruno writes it: get, post...
    pub method: String,
    /// The URL, with its query string, as Bruno keeps it.
    pub url: String,
    pub params: Vec<Kv>,
    pub path_params: Vec<Kv>,
    pub headers: Vec<Kv>,
    /// none, json, text, xml, sparql, formUrlEncoded, multipartForm,
    /// graphql, file.
    pub body_mode: String,
    /// The text of the body for json, text, xml, sparql and graphql (the
    /// query).
    pub body: String,
    pub graphql_vars: String,
    pub form: Vec<Kv>,
    /// none, inherit, basic, bearer, apikey, or another of Bruno's modes.
    pub auth_mode: String,
    /// The fields of the mode's `auth:MODE` block, like username and
    /// password.
    pub auth: Vec<Kv>,
    pub vars_pre: Vec<Kv>,
    pub vars_post: Vec<Kv>,
    pub asserts: Vec<Kv>,
    pub script_pre: String,
    pub script_post: String,
    pub tests: String,
    pub docs: String,
}

const METHODS: [&str; 9] = [
    "get", "post", "put", "delete", "patch", "options", "head", "connect", "trace",
];

/// Where each block goes, as Bruno writes them.
const ORDER: &[&str] = &[
    "meta",
    "get",
    "post",
    "put",
    "delete",
    "patch",
    "options",
    "head",
    "connect",
    "trace",
    "http",
    "grpc",
    "ws",
    "params:query",
    "params:path",
    "headers",
    "metadata",
    "auth",
    "auth:awsv4",
    "auth:basic",
    "auth:bearer",
    "auth:digest",
    "auth:ntlm",
    "auth:oauth1",
    "auth:oauth2",
    "auth:wsse",
    "auth:apikey",
    "auth:akamai-edgegrid",
    "body:json",
    "body:text",
    "body:xml",
    "body:sparql",
    "body:form-urlencoded",
    "body:multipart-form",
    "body:file",
    "body:graphql",
    "body:graphql:vars",
    "body:ws",
    "body:grpc",
    "vars:pre-request",
    "vars:post-response",
    "assert",
    "script:pre-request",
    "script:post-response",
    "tests",
    "settings",
    "docs",
];

/// The block holding a body mode's text.
fn body_block(mode: &str) -> Option<&'static str> {
    Some(match mode {
        "json" => "body:json",
        "text" => "body:text",
        "xml" => "body:xml",
        "sparql" => "body:sparql",
        "graphql" => "body:graphql",
        _ => return None,
    })
}

pub(crate) fn rows(file: &BruFile, block: &str) -> Vec<Kv> {
    file.block(block)
        .map(|b| {
            b.pairs()
                .iter()
                .map(|p| Kv {
                    name: p.key.clone(),
                    value: p.value.text(),
                    enabled: p.enabled,
                    description: p.annotation("description").unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn text(file: &BruFile, block: &str) -> String {
    file.block(block)
        .and_then(Block::text)
        .unwrap_or_default()
        .to_string()
}

/// The request's method block (`get { ... }`, or `http { method: ... }`),
/// or a WebSocket request's `ws` block, or a gRPC request's `grpc`.
fn http_block(file: &BruFile) -> Option<&Block> {
    file.blocks
        .iter()
        .find(|b| METHODS.contains(&b.name.as_str()) || b.name == "http")
        .or_else(|| file.block(WS))
        .or_else(|| file.block(GRPC))
}

/// The block of a WebSocket request, which the editor shows with the
/// method "ws". Its messages (`body:ws` blocks) are kept as they are.
const WS: &str = "ws";
/// The block of a gRPC request, shown with the method "grpc". Its
/// method, `.proto` file, metadata and messages are kept as they are.
const GRPC: &str = "grpc";

impl BruRequest {
    /// Reads the parts the editor shows. `fallback_name` is used when the
    /// file has no `meta` name (Bruno uses the file name).
    pub fn read(file: &BruFile, fallback_name: &str) -> BruRequest {
        let http = http_block(file);
        let get = |key: &str| http.and_then(|b| b.get(key)).unwrap_or_default();
        let method = match http {
            Some(b) if b.name == "http" => get("method").to_lowercase(),
            Some(b) => b.name.clone(),
            None => "get".into(),
        };
        let auth_mode = http
            .and_then(|b| b.get("auth"))
            .unwrap_or_else(|| "none".into());
        let body_mode = http
            .and_then(|b| b.get("body"))
            .unwrap_or_else(|| "none".into());
        BruRequest {
            name: file
                .block("meta")
                .and_then(|m| m.get("name"))
                .unwrap_or_else(|| fallback_name.to_string()),
            url: get("url"),
            params: rows(file, "params:query"),
            path_params: rows(file, "params:path"),
            headers: rows(file, "headers"),
            body: body_block(&body_mode)
                .map(|b| text(file, b))
                .unwrap_or_default(),
            graphql_vars: text(file, "body:graphql:vars"),
            form: rows(file, "body:form-urlencoded"),
            auth: rows(file, &format!("auth:{auth_mode}")),
            vars_pre: rows(file, "vars:pre-request"),
            vars_post: rows(file, "vars:post-response"),
            asserts: rows(file, "assert"),
            script_pre: text(file, "script:pre-request"),
            script_post: text(file, "script:post-response"),
            tests: text(file, "tests"),
            docs: text(file, "docs"),
            method,
            body_mode,
            auth_mode,
        }
    }

    /// Writes the request into `file`, changing only what changed.
    pub fn apply(&self, file: &mut BruFile) {
        // meta: the name (Bruno keeps type and seq there too).
        set_pairs_by_key(file, "meta", &[("name", &self.name)]);

        // The method block: its name is the method. A changed method moves
        // its keys to a block with the new name.
        let method = self.method.to_lowercase();
        // A WebSocket or gRPC request stays one: its block has no method.
        let own = http_block(file)
            .map(|b| b.name.as_str())
            .and_then(|name| [WS, GRPC].into_iter().find(|kind| *kind == name));
        let standard = own.is_some() || METHODS.contains(&method.as_str());
        let wanted = if let Some(own) = own {
            own
        } else if standard {
            method.as_str()
        } else {
            "http"
        };
        if let Some(block) = file
            .blocks
            .iter_mut()
            .find(|b| METHODS.contains(&b.name.as_str()) || b.name == "http")
            && block.name != wanted
        {
            let mut pairs: Vec<Pair> = block
                .pairs()
                .iter()
                .filter(|p| p.key != "method")
                .cloned()
                .collect();
            if !standard {
                pairs.insert(0, Pair::new("method", method.as_str()));
            }
            *block = Block::new(wanted, Body::Dict(pairs));
        }
        let mut http_pairs = vec![("url", self.url.as_str())];
        if !standard {
            http_pairs.insert(0, ("method", method.as_str()));
        }
        // `body: none` and `auth: none` are what a file without them means:
        // they're only written if the file has the key, or it's another mode.
        let has = |key: &str| {
            file.block(wanted)
                .is_some_and(|b| b.pairs().iter().any(|p| p.key == key))
        };
        if has("body") || self.body_mode != "none" {
            http_pairs.push(("body", self.body_mode.as_str()));
        }
        if has("auth") || self.auth_mode != "none" {
            http_pairs.push(("auth", self.auth_mode.as_str()));
        }
        set_pairs_by_key(file, wanted, &http_pairs);

        set_rows(file, "params:query", &self.params);
        set_rows(file, "params:path", &self.path_params);
        set_rows(file, "headers", &self.headers);
        if !matches!(self.auth_mode.as_str(), "none" | "inherit") {
            set_rows(file, &format!("auth:{}", self.auth_mode), &self.auth);
        }
        if let Some(block) = body_block(&self.body_mode) {
            set_text(file, block, &self.body);
        }
        if self.body_mode == "graphql" {
            set_text(file, "body:graphql:vars", &self.graphql_vars);
        }
        if self.body_mode == "formUrlEncoded" {
            set_rows(file, "body:form-urlencoded", &self.form);
        }
        set_rows(file, "vars:pre-request", &self.vars_pre);
        set_rows(file, "vars:post-response", &self.vars_post);
        set_rows(file, "assert", &self.asserts);
        set_text(file, "script:pre-request", &self.script_pre);
        set_text(file, "script:post-response", &self.script_post);
        set_text(file, "tests", &self.tests);
        set_text(file, "docs", &self.docs);
    }

    /// A new request, as Bruno creates one.
    pub fn new_file(name: &str, seq: u32) -> BruFile {
        let mut file = BruFile::default();
        file.blocks.push(Block::new(
            "meta",
            Body::Dict(vec![
                Pair::new("name", name),
                Pair::new("type", "http"),
                Pair::new("seq", seq.to_string()),
            ]),
        ));
        file.blocks.push(Block::new(
            "get",
            Body::Dict(vec![
                Pair::new("url", ""),
                Pair::new("body", "none"),
                Pair::new("auth", "inherit"),
            ]),
        ));
        file
    }
}

/// Puts a block in Bruno's order, after the last block that comes before
/// it.
fn insert_block(file: &mut BruFile, block: Block) {
    let rank = |name: &str| ORDER.iter().position(|n| *n == name).unwrap_or(ORDER.len());
    let mine = rank(&block.name);
    let at = file
        .blocks
        .iter()
        .rposition(|b| rank(&b.name) <= mine)
        .map_or(0, |i| i + 1);
    file.blocks.insert(at, block);
}

/// Sets some keys of a dictionary block, keeping its other keys (and
/// their annotations) as they are.
pub(crate) fn set_pairs_by_key(file: &mut BruFile, name: &str, values: &[(&str, &str)]) {
    if file.block(name).is_none() {
        insert_block(file, Block::new(name, Body::Dict(Vec::new())));
    }
    let block = file.block_mut(name).expect("just added");
    let Body::Dict(pairs) = &block.body else {
        return;
    };
    let mut pairs = pairs.clone();
    for (key, value) in values {
        match pairs.iter_mut().find(|p| p.key == *key) {
            Some(pair) => {
                if pair.value.text() != *value {
                    pair.value = Pair::new(*key, *value).value;
                }
            }
            None => pairs.push(Pair::new(*key, *value)),
        }
    }
    if block.body != Body::Dict(pairs.clone()) {
        block.body = Body::Dict(pairs);
    }
}

/// Replaces a dictionary block's rows, in the editor's order. Rows keep the
/// annotations of the pair they were (matched by name, in order); the block
/// goes if it ends up empty.
pub(crate) fn set_rows(file: &mut BruFile, name: &str, rows: &[Kv]) {
    let old: Vec<Pair> = file
        .block(name)
        .map(|b| b.pairs().to_vec())
        .unwrap_or_default();
    let mut used = vec![false; old.len()];
    let pairs: Vec<Pair> = rows
        .iter()
        .filter(|r| !(r.name.is_empty() && r.value.is_empty()))
        .map(|row| {
            let found = old
                .iter()
                .enumerate()
                .position(|(i, p)| !used[i] && p.key == row.name);
            let mut pair = match found {
                Some(i) => {
                    used[i] = true;
                    old[i].clone()
                }
                None => Pair::new(row.name.as_str(), ""),
            };
            if pair.value.text() != row.value {
                pair.value = match (&pair.value, row.value.contains('\n')) {
                    (Value::Multiline { content_type, .. }, true) => Value::Multiline {
                        text: row.value.clone(),
                        content_type: content_type.clone(),
                    },
                    _ => Pair::new("", row.value.as_str()).value,
                };
            }
            pair.enabled = row.enabled;
            set_description(&mut pair, &row.description);
            pair
        })
        .collect();
    if pairs.is_empty() {
        file.blocks.retain(|b| b.name != name);
        return;
    }
    match file.block_mut(name) {
        Some(block) => {
            if block.body != Body::Dict(pairs.clone()) {
                block.body = Body::Dict(pairs);
            }
        }
        None => insert_block(file, Block::new(name, Body::Dict(pairs))),
    }
}

/// True if any row (parameter, header, variable, check) has a description:
/// .http and .toml files have nowhere to keep one.
pub fn has_descriptions(r: &BruRequest) -> bool {
    [
        &r.params,
        &r.path_params,
        &r.headers,
        &r.form,
        &r.auth,
        &r.vars_pre,
        &r.vars_post,
        &r.asserts,
    ]
    .iter()
    .any(|rows| rows.iter().any(|row| !row.description.is_empty()))
}

/// Puts a row's description in the pair's `@description` annotation (or
/// takes it out), leaving an unchanged one exactly as it was written.
fn set_description(pair: &mut Pair, description: &str) {
    if pair.annotation("description").unwrap_or_default() == description {
        return;
    }
    pair.annotations
        .retain(|a| !(a == "@description" || a.starts_with("@description(")));
    if !description.is_empty() {
        pair.annotations
            .push(format!("@description('''{description}''')"));
    }
}

/// Sets a text block; empty text removes it.
pub(crate) fn set_text(file: &mut BruFile, name: &str, text: &str) {
    if text.trim().is_empty() {
        file.blocks.retain(|b| b.name != name);
        return;
    }
    match file.block_mut(name) {
        Some(block) => {
            if block.text() != Some(text) {
                block.body = Body::Text(text.to_string());
            }
        }
        None => insert_block(file, Block::new(name, Body::Text(text.to_string()))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "meta {\n  name: Create user\n  type: http\n  seq: 2\n}\n\npost {\n  url: {{host}}/users?page=1\n  body: json\n  auth: bearer\n}\n\nparams:query {\n  page: 1\n  ~debug: true\n}\n\nheaders {\n  @description('''the app''')\n  x-app: hermetic\n}\n\nauth:bearer {\n  token: {{token}}\n}\n\nbody:json {\n  {\n    \"name\": \"Ada\"\n  }\n}\n\nassert {\n  res.status: eq 201\n}\n\ntests {\n  test(\"ok\", () => {});\n}\n\nsettings {\n  encodeUrl: true\n}\n";

    fn read() -> (BruFile, BruRequest) {
        let file = BruFile::parse(FILE).unwrap();
        let request = BruRequest::read(&file, "fallback");
        (file, request)
    }

    #[test]
    fn reads_what_the_tabs_show() {
        let (_, r) = read();
        assert_eq!(r.name, "Create user");
        assert_eq!(r.method, "post");
        assert_eq!(r.url, "{{host}}/users?page=1");
        assert_eq!(
            r.params[1],
            Kv {
                name: "debug".into(),
                value: "true".into(),
                enabled: false,
                description: String::new(),
            }
        );
        assert_eq!(r.body_mode, "json");
        assert_eq!(r.body, "{\n  \"name\": \"Ada\"\n}");
        assert_eq!(r.auth_mode, "bearer");
        assert_eq!(r.auth[0].value, "{{token}}");
        assert_eq!(r.asserts[0].name, "res.status");
        assert!(r.tests.contains("test(\"ok\""));
    }

    #[test]
    fn saving_unchanged_keeps_the_file_exactly() {
        let (mut file, r) = read();
        r.apply(&mut file);
        assert_eq!(file.to_bru(), FILE);
    }

    #[test]
    fn edits_change_only_their_blocks() {
        let (mut file, mut r) = read();
        r.method = "put".into();
        r.headers[0].value = "other".into();
        r.asserts.push(Kv {
            name: "res.body.id".into(),
            value: "isNumber".into(),
            enabled: true,
            description: String::new(),
        });
        r.tests.clear();
        r.vars_post.push(Kv {
            name: "user_id".into(),
            value: "res.body.id".into(),
            enabled: true,
            description: String::new(),
        });
        r.apply(&mut file);
        let text = file.to_bru();
        assert!(
            text.contains("put {\n  url: {{host}}/users?page=1\n  body: json\n  auth: bearer\n}"),
            "{text}"
        );
        assert!(!text.contains("post {"));
        // The header keeps its annotation.
        assert!(
            text.contains("headers {\n  @description('''the app''')\n  x-app: other\n}"),
            "{text}"
        );
        assert!(
            text.contains("assert {\n  res.status: eq 201\n  res.body.id: isNumber\n}"),
            "{text}"
        );
        assert!(!text.contains("tests {"));
        // New blocks go where Bruno puts them: post-response vars before assert.
        let vars = text.find("vars:post-response").unwrap();
        assert!(
            vars < text.find("assert {").unwrap() && vars > text.find("body:json").unwrap(),
            "{text}"
        );
        // What the editor doesn't know stays.
        assert!(text.contains("settings {\n  encodeUrl: true\n}"));
        assert_eq!(
            BruRequest::read(&BruFile::parse(&text).unwrap(), "x").method,
            "put"
        );
    }

    #[test]
    fn websocket_requests_stay_websocket() {
        let text = "meta {\n  name: Chat\n  type: ws\n  seq: 1\n}\n\nws {\n  url: ws://localhost:3000/chat\n  body: ws\n  auth: inherit\n}\n\nbody:ws {\n  name: message 1\n  type: text\n  content: '''\n    hello\n  '''\n}\n";
        let mut file = BruFile::parse(text).unwrap();
        let mut r = BruRequest::read(&file, "Chat");
        assert_eq!(
            (r.method.as_str(), r.url.as_str(), r.body_mode.as_str()),
            ("ws", "ws://localhost:3000/chat", "ws")
        );
        // Unchanged: the same text.
        r.apply(&mut file);
        assert_eq!(file.to_bru(), text);
        // The URL, a header and a check can be edited; the messages stay.
        r.url = "ws://localhost:3000/lobby".into();
        let kv = |name: &str, value: &str| Kv {
            name: name.into(),
            value: value.into(),
            enabled: true,
            description: String::new(),
        };
        r.headers.push(kv("x-room", "lobby"));
        r.asserts.push(kv("res.status", "eq 101"));
        r.apply(&mut file);
        let out = file.to_bru();
        assert_eq!(
            out,
            "meta {\n  name: Chat\n  type: ws\n  seq: 1\n}\n\nws {\n  url: ws://localhost:3000/lobby\n  body: ws\n  auth: inherit\n}\n\nheaders {\n  x-room: lobby\n}\n\nbody:ws {\n  name: message 1\n  type: text\n  content: '''\n    hello\n  '''\n}\n\nassert {\n  res.status: eq 101\n}\n"
        );
    }

    #[test]
    fn grpc_requests_stay_grpc() {
        let text = "meta {\n  name: Hello\n  type: grpc\n  seq: 1\n}\n\ngrpc {\n  url: grpc://localhost:50051\n  method: /hello.Greeter/SayHello\n  body: grpc\n  auth: inherit\n  methodType: unary\n  protoPath: protos/hello.proto\n}\n\nmetadata {\n  x-token: t0k\n}\n\nbody:grpc {\n  name: message 1\n  content: '''\n    {}\n  '''\n}\n";
        let mut file = BruFile::parse(text).unwrap();
        let mut r = BruRequest::read(&file, "Hello");
        assert_eq!(
            (r.method.as_str(), r.url.as_str(), r.body_mode.as_str()),
            ("grpc", "grpc://localhost:50051", "grpc")
        );
        // Unchanged: the same text.
        r.apply(&mut file);
        assert_eq!(file.to_bru(), text);
        // The URL and a check can be edited; the rest stays.
        r.url = "grpc://localhost:50052".into();
        r.asserts.push(Kv {
            name: "res.body.message".into(),
            value: "eq Hello".into(),
            enabled: true,
            description: String::new(),
        });
        r.apply(&mut file);
        assert_eq!(
            file.to_bru(),
            text.replace("50051", "50052") + "\nassert {\n  res.body.message: eq Hello\n}\n"
        );
    }

    #[test]
    fn switching_body_and_auth_modes() {
        let (mut file, mut r) = read();
        r.body_mode = "formUrlEncoded".into();
        r.form = vec![Kv {
            name: "a".into(),
            value: "1".into(),
            enabled: true,
            description: String::new(),
        }];
        r.auth_mode = "basic".into();
        r.auth = vec![
            Kv {
                name: "username".into(),
                value: "ada".into(),
                enabled: true,
                description: String::new(),
            },
            Kv {
                name: "password".into(),
                value: "{{pw}}".into(),
                enabled: true,
                description: String::new(),
            },
        ];
        r.apply(&mut file);
        let text = file.to_bru();
        assert!(
            text.contains("body: formUrlEncoded") && text.contains("auth: basic"),
            "{text}"
        );
        assert!(
            text.contains("auth:basic {\n  username: ada\n  password: {{pw}}\n}"),
            "{text}"
        );
        assert!(text.contains("body:form-urlencoded {\n  a: 1\n}"), "{text}");
        // The JSON body and bearer token stay, as Bruno keeps them.
        assert!(text.contains("body:json {") && text.contains("auth:bearer {"));
    }

    #[test]
    fn a_new_request_is_what_bruno_writes() {
        let mut file = BruRequest::new_file("Health", 3);
        let mut r = BruRequest::read(&file, "x");
        r.url = "{{host}}/health".into();
        r.asserts.push(Kv {
            name: "res.status".into(),
            value: "eq 200".into(),
            enabled: true,
            description: String::new(),
        });
        r.apply(&mut file);
        assert_eq!(
            file.to_bru(),
            "meta {\n  name: Health\n  type: http\n  seq: 3\n}\n\nget {\n  url: {{host}}/health\n  body: none\n  auth: inherit\n}\n\nassert {\n  res.status: eq 200\n}\n"
        );
    }

    #[test]
    fn switching_rows_on_and_off_keeps_their_order() {
        let (mut file, mut r) = read();
        r.params[0].enabled = false;
        r.params[1].enabled = true;
        r.apply(&mut file);
        assert!(
            file.to_bru()
                .contains("params:query {\n  ~page: 1\n  debug: true\n}")
        );
    }

    /// Every request of Bruno's own test collection, opened in the editor
    /// and saved without changes, stays exactly as it was. Set
    /// BRUNO_COLLECTION to a checkout of packages/bruno-tests/collection.
    #[test]
    fn bruno_test_collection_saves_unchanged() {
        let Ok(root) = std::env::var("BRUNO_COLLECTION") else {
            return;
        };
        let mut dirs = vec![std::path::PathBuf::from(root)];
        let mut count = 0;
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if path.is_dir() {
                    if name != "environments" {
                        dirs.push(path);
                    }
                } else if name.ends_with(".bru") && name != "folder.bru" && name != "collection.bru"
                {
                    let text = std::fs::read_to_string(&path).unwrap();
                    let mut file = BruFile::parse(&text).unwrap();
                    if http_block(&file).is_none() {
                        continue;
                    }
                    BruRequest::read(&file, "x").apply(&mut file);
                    assert_eq!(file.to_bru(), text, "{}", path.display());
                    count += 1;
                }
            }
        }
        assert!(count > 150, "{count}");
    }
}
