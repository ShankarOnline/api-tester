//! Contract checks: each response is held against the API's OpenAPI
//! description (3.0 or 3.1). The path and method must be documented, the
//! status must be one of the operation's responses, and a JSON body must
//! fit the response's schema.
//!
//! The schema checks cover the JSON Schema keywords API descriptions use:
//! `type` (and 3.0's `nullable`), `enum`, `const`, `properties`,
//! `required`, `additionalProperties`, `items`, `allOf`, `anyOf`, `oneOf`,
//! `not`, number and string limits, `pattern`, array limits and
//! `uniqueItems`, with `$ref`s inside the document. `format` is left
//! unchecked, as JSON Schema 2020-12 does by default.

use std::path::Path;

use anyhow::{Context, Result};
use regex::Regex;
use serde_json::Value;
use url::Url;

use crate::openapi::Seen;

/// At most this many schema errors are reported for one response.
const MAX_ERRORS: usize = 5;

/// An OpenAPI description, ready to check responses against.
pub struct Contract {
    doc: Value,
    /// What to call it in messages, like "openapi.yaml".
    name: String,
    /// The path part of each server URL (like `/api`), longest first.
    prefixes: Vec<String>,
    /// Each path, with a pattern that matches it and how specific it is.
    paths: Vec<(String, Regex, usize)>,
}

impl Contract {
    /// Reads an OpenAPI file (YAML or JSON).
    pub fn load(path: &Path) -> Result<Contract> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("could not read {}", path.display()))?;
        let doc: Value = serde_yaml_ng::from_str(&text)
            .with_context(|| format!("{} is not YAML or JSON", path.display()))?;
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        Contract::new(doc, name)
    }

    pub fn new(doc: Value, name: String) -> Result<Contract> {
        let version = doc.get("openapi").and_then(Value::as_str).unwrap_or("");
        if !version.starts_with('3') {
            anyhow::bail!("{name} is not an OpenAPI 3 description (no `openapi: 3.x` at the top)");
        }
        let mut prefixes: Vec<String> = doc
            .get("servers")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|s| s.get("url").and_then(Value::as_str))
            .map(|u| {
                let path = match Url::parse(u) {
                    Ok(url) => url.path().to_string(),
                    Err(_) => u.to_string(),
                };
                path.trim_end_matches('/').to_string()
            })
            .collect();
        prefixes.push(String::new());
        prefixes.sort_by_key(|p| std::cmp::Reverse(p.len()));
        prefixes.dedup();
        let mut paths = Vec::new();
        for key in doc
            .get("paths")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|p| p.keys())
        {
            let mut pattern = String::from("^");
            let mut literal = 0;
            let mut rest = key.as_str();
            while let Some(open) = rest.find('{') {
                let Some(close) = rest[open..].find('}') else {
                    break;
                };
                pattern.push_str(&regex::escape(&rest[..open]));
                literal += open;
                pattern.push_str("[^/]+");
                rest = &rest[open + close + 1..];
            }
            pattern.push_str(&regex::escape(rest));
            literal += rest.len();
            pattern.push_str("/?$");
            let re = Regex::new(&pattern)
                .with_context(|| format!("{name}: can't read the path {key:?}"))?;
            paths.push((key.clone(), re, literal));
        }
        // A concrete path wins over a templated one that also matches.
        paths.sort_by_key(|(_, _, literal)| std::cmp::Reverse(*literal));
        Ok(Contract {
            doc,
            name,
            prefixes,
            paths,
        })
    }

    /// The documented path (like `/pets/{id}`) a request's path is, after
    /// a server's prefix.
    fn path_for(&self, request_path: &str) -> Option<&String> {
        self.prefixes.iter().find_map(|prefix| {
            let rest = request_path.strip_prefix(prefix.as_str())?;
            let rest = if rest.is_empty() { "/" } else { rest };
            if !rest.starts_with('/') {
                return None;
            }
            self.paths
                .iter()
                .find(|(_, re, _)| re.is_match(rest))
                .map(|(key, ..)| key)
        })
    }

    /// The operation for a request, if the description has it.
    pub fn operation(&self, method: &str, request_path: &str) -> Option<&Value> {
        let path = self.path_for(request_path)?;
        let item = self.resolve(&self.doc["paths"][path]);
        item.get(method.to_ascii_lowercase())
            .map(|o| self.resolve(o))
    }

    /// Every operation, as (METHOD, path).
    pub fn operations(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (path, ..) in &self.paths {
            let item = self.resolve(&self.doc["paths"][path]);
            for m in [
                "get", "put", "post", "delete", "options", "head", "patch", "trace",
            ] {
                if item.get(m).is_some() {
                    out.push((m.to_ascii_uppercase(), path.clone()));
                }
            }
        }
        out
    }

    /// What it's called in messages, like "openapi.yaml".
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn doc(&self) -> &Value {
        &self.doc
    }

    /// A value, with its `$ref` followed.
    pub fn resolve_ref<'a>(&'a self, value: &'a Value) -> &'a Value {
        self.resolve(value)
    }

    /// What's wrong with this exchange, one line each; empty if it keeps
    /// the contract.
    pub fn check(&self, seen: &Seen) -> Vec<String> {
        let Ok(url) = Url::parse(&seen.url) else {
            return Vec::new();
        };
        // A gRPC call is described by its .proto file, not by OpenAPI.
        if crate::grpc::is_grpc(&seen.url) {
            return Vec::new();
        }
        let request_path = url.path();
        let method = seen.method.to_ascii_lowercase();
        let Some(path) = self.path_for(request_path) else {
            return vec![format!(
                "contract: {} {request_path} is not in {}",
                seen.method, self.name
            )];
        };
        let item = self.resolve(&self.doc["paths"][path]);
        let Some(op) = item.get(&method).map(|o| self.resolve(o)) else {
            let has: Vec<String> = [
                "get", "put", "post", "delete", "options", "head", "patch", "trace",
            ]
            .iter()
            .filter(|m| item.get(**m).is_some())
            .map(|m| m.to_ascii_uppercase())
            .collect();
            return vec![format!(
                "contract: {} {path} is not documented in {} (it has {})",
                seen.method,
                self.name,
                has.join(", ")
            )];
        };
        let responses = op.get("responses").and_then(Value::as_object);
        let status = seen.status.to_string();
        let range = format!("{}XX", status.chars().next().unwrap_or('0'));
        let response = responses.and_then(|r| {
            r.get(&status)
                .or_else(|| r.get(&range))
                .or_else(|| r.get(&range.to_ascii_lowercase()))
                .or_else(|| r.get("default"))
        });
        let Some(response) = response.map(|r| self.resolve(r)) else {
            let has: Vec<&String> = responses.into_iter().flat_map(|r| r.keys()).collect();
            let has: Vec<&str> = has.iter().map(|s| s.as_str()).collect();
            return vec![format!(
                "contract: status {status} is not documented for {} {path} (it has {})",
                seen.method,
                has.join(", ")
            )];
        };
        let Some(content) = response.get("content").and_then(Value::as_object) else {
            return Vec::new();
        };
        if seen.response_body.is_empty() || content.is_empty() {
            return Vec::new();
        }
        let kind = seen
            .response_headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            .map(|(_, v)| {
                v.split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase()
            })
            .unwrap_or_default();
        let (top, _) = kind.split_once('/').unwrap_or((&kind, ""));
        let media = content
            .get(&kind)
            .or_else(|| content.get(&format!("{top}/*")))
            .or_else(|| content.get("*/*"));
        let Some(media) = media else {
            let has: Vec<&str> = content.keys().map(String::as_str).collect();
            return vec![format!(
                "contract: {status} response is {}, but {} {path} documents {}",
                if kind.is_empty() { "untyped" } else { &kind },
                seen.method,
                has.join(", ")
            )];
        };
        let Some(schema) = media.get("schema") else {
            return Vec::new();
        };
        if !kind.contains("json") {
            return Vec::new();
        }
        let body: Value = match serde_json::from_str(&seen.response_body) {
            Ok(v) => v,
            Err(_) => return vec![format!("contract: the {status} response body is not JSON")],
        };
        let mut errors = Vec::new();
        self.validate(schema, &body, "body", &mut errors, 0);
        let more = errors.len().saturating_sub(MAX_ERRORS);
        errors.truncate(MAX_ERRORS);
        let mut out: Vec<String> = errors
            .into_iter()
            .map(|e| format!("contract: {e}"))
            .collect();
        if more > 0 {
            out.push(format!("contract: and {more} more"));
        }
        out
    }

    /// Follows `$ref`s within the document.
    fn resolve<'a>(&'a self, mut value: &'a Value) -> &'a Value {
        for _ in 0..32 {
            let Some(reference) = value.get("$ref").and_then(Value::as_str) else {
                return value;
            };
            let Some(pointer) = reference.strip_prefix('#') else {
                return value;
            };
            match self.doc.pointer(pointer) {
                Some(target) => value = target,
                None => return value,
            }
        }
        value
    }

    fn validate(
        &self,
        schema: &Value,
        value: &Value,
        at: &str,
        errors: &mut Vec<String>,
        depth: usize,
    ) {
        if depth > 64 || errors.len() > MAX_ERRORS {
            return;
        }
        let schema = self.resolve(schema);
        let Some(s) = schema.as_object() else {
            if schema == &Value::Bool(false) {
                errors.push(format!("{at}: is not allowed here"));
            }
            return;
        };
        let nullable = s.get("nullable") == Some(&Value::Bool(true));
        if let Some(types) = s.get("type") {
            let types: Vec<&str> = match types {
                Value::String(t) => vec![t.as_str()],
                Value::Array(list) => list.iter().filter_map(Value::as_str).collect(),
                _ => Vec::new(),
            };
            let fits = types.iter().any(|t| type_fits(t, value)) || (nullable && value.is_null());
            if !types.is_empty() && !fits {
                errors.push(format!(
                    "{at}: expected {}, got {}",
                    types.join(" or "),
                    type_name(value)
                ));
                return;
            }
        }
        if value.is_null() && nullable {
            return;
        }
        if let Some(options) = s.get("enum").and_then(Value::as_array)
            && !options.contains(value)
        {
            errors.push(format!(
                "{at}: {} is not one of {}",
                short(value),
                short(&Value::Array(options.clone()))
            ));
        }
        if let Some(c) = s.get("const")
            && c != value
        {
            errors.push(format!("{at}: expected {}, got {}", short(c), short(value)));
        }
        for sub in s
            .get("allOf")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            self.validate(sub, value, at, errors, depth + 1);
        }
        if let Some(list) = s.get("anyOf").and_then(Value::as_array) {
            let fits = list.iter().any(|sub| self.fits(sub, value, depth));
            if !fits {
                errors.push(format!("{at}: fits none of the anyOf schemas"));
            }
        }
        if let Some(list) = s.get("oneOf").and_then(Value::as_array) {
            let n = list
                .iter()
                .filter(|sub| self.fits(sub, value, depth))
                .count();
            if n != 1 {
                errors.push(format!(
                    "{at}: fits {n} of the oneOf schemas, not exactly 1"
                ));
            }
        }
        if let Some(sub) = s.get("not")
            && self.fits(sub, value, depth)
        {
            errors.push(format!("{at}: fits the schema it must not"));
        }
        match value {
            Value::Object(map) => {
                let props = s.get("properties").and_then(Value::as_object);
                for name in s
                    .get("required")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let Some(name) = name.as_str()
                        && !map.contains_key(name)
                    {
                        errors.push(format!("{at}: {name} is required but missing"));
                    }
                }
                for (k, v) in map {
                    let here = format!("{at}.{k}");
                    match props.and_then(|p| p.get(k)) {
                        Some(sub) => self.validate(sub, v, &here, errors, depth + 1),
                        None => match s.get("additionalProperties") {
                            Some(Value::Bool(false)) => {
                                errors.push(format!("{here}: is not a documented property"));
                            }
                            Some(sub @ Value::Object(_)) => {
                                self.validate(sub, v, &here, errors, depth + 1)
                            }
                            _ => {}
                        },
                    }
                }
            }
            Value::Array(items) => {
                if let Some(sub) = s.get("items").filter(|i| i.is_object() || i.is_boolean()) {
                    for (i, item) in items.iter().enumerate() {
                        self.validate(sub, item, &format!("{at}[{i}]"), errors, depth + 1);
                    }
                }
                if let Some(min) = s.get("minItems").and_then(Value::as_u64)
                    && (items.len() as u64) < min
                {
                    errors.push(format!("{at}: has {} items, fewer than {min}", items.len()));
                }
                if let Some(max) = s.get("maxItems").and_then(Value::as_u64)
                    && items.len() as u64 > max
                {
                    errors.push(format!("{at}: has {} items, more than {max}", items.len()));
                }
                if s.get("uniqueItems") == Some(&Value::Bool(true)) {
                    let dup = items
                        .iter()
                        .enumerate()
                        .any(|(i, a)| items[..i].contains(a));
                    if dup {
                        errors.push(format!("{at}: has repeated items"));
                    }
                }
            }
            Value::String(text) => {
                let len = text.chars().count() as u64;
                if let Some(min) = s.get("minLength").and_then(Value::as_u64)
                    && len < min
                {
                    errors.push(format!("{at}: is shorter than {min} characters"));
                }
                if let Some(max) = s.get("maxLength").and_then(Value::as_u64)
                    && len > max
                {
                    errors.push(format!("{at}: is longer than {max} characters"));
                }
                if let Some(pattern) = s.get("pattern").and_then(Value::as_str)
                    && let Ok(re) = Regex::new(pattern)
                    && !re.is_match(text)
                {
                    errors.push(format!("{at}: {} doesn't match {pattern}", short(value)));
                }
            }
            Value::Number(n) => {
                let x = n.as_f64().unwrap_or(0.0);
                let num = |k: &str| s.get(k).and_then(Value::as_f64);
                let flag = |k: &str| s.get(k) == Some(&Value::Bool(true));
                if let Some(min) = num("minimum") {
                    // OpenAPI 3.0 writes exclusiveMinimum: true beside minimum.
                    if x < min || (flag("exclusiveMinimum") && x == min) {
                        errors.push(format!("{at}: {x} is below the minimum {min}"));
                    }
                }
                if let Some(max) = num("maximum")
                    && (x > max || (flag("exclusiveMaximum") && x == max))
                {
                    errors.push(format!("{at}: {x} is above the maximum {max}"));
                }
                if let Some(min) = num("exclusiveMinimum")
                    && x <= min
                {
                    errors.push(format!("{at}: {x} is not above {min}"));
                }
                if let Some(max) = num("exclusiveMaximum")
                    && x >= max
                {
                    errors.push(format!("{at}: {x} is not below {max}"));
                }
                if let Some(step) = num("multipleOf")
                    && step > 0.0
                    && ((x / step) - (x / step).round()).abs() > 1e-9
                {
                    errors.push(format!("{at}: {x} is not a multiple of {step}"));
                }
            }
            _ => {}
        }
    }

    fn fits(&self, schema: &Value, value: &Value, depth: usize) -> bool {
        let mut errors = Vec::new();
        self.validate(schema, value, "", &mut errors, depth + 1);
        errors.is_empty()
    }
}

fn type_fits(t: &str, value: &Value) -> bool {
    match t {
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => value.as_f64().is_some_and(|x| x.fract() == 0.0),
        _ => true,
    }
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn short(value: &Value) -> String {
    let text = value.to_string();
    if text.chars().count() > 40 {
        format!("{}…", text.chars().take(39).collect::<String>())
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn contract() -> Contract {
        let doc = json!({
            "openapi": "3.0.3",
            "servers": [{ "url": "http://localhost:3000/api" }],
            "paths": {
                "/users/{id}": {
                    "get": { "responses": {
                        "200": { "content": { "application/json": { "schema": { "$ref": "#/components/schemas/User" } } } },
                        "4XX": { "description": "Client error" }
                    } }
                },
                "/users/me": {
                    "get": { "responses": { "200": { "content": { "application/json": {
                        "schema": { "type": "object", "required": ["me"] } } } } } }
                }
            },
            "components": { "schemas": { "User": {
                "type": "object",
                "required": ["id", "name"],
                "additionalProperties": false,
                "properties": {
                    "id": { "type": "integer", "minimum": 1 },
                    "name": { "type": "string", "minLength": 1 },
                    "email": { "type": "string", "nullable": true },
                    "role": { "enum": ["admin", "user"] },
                    "tags": { "type": "array", "items": { "type": "string" }, "uniqueItems": true },
                    "score": { "oneOf": [ { "type": "integer" }, { "type": "string", "pattern": "^[a-z]+$" } ] }
                }
            } } }
        });
        Contract::new(doc, "openapi.yaml".into()).unwrap()
    }

    fn seen(method: &str, url: &str, status: u16, body: &str) -> Seen {
        Seen {
            name: "t".into(),
            template: url.into(),
            method: method.into(),
            url: url.into(),
            request_headers: vec![],
            request_body: None,
            status,
            response_headers: vec![(
                "Content-Type".into(),
                "application/json; charset=utf-8".into(),
            )],
            response_body: body.into(),
            webhook: None,
            flow: Default::default(),
        }
    }

    #[test]
    fn responses_that_keep_it() {
        let c = contract();
        let ok =
            r#"{"id":1,"name":"Ada","email":null,"role":"admin","tags":["a","b"],"score":"abc"}"#;
        assert_eq!(
            c.check(&seen("GET", "http://localhost:3000/api/users/1", 200, ok)),
            Vec::<String>::new()
        );
        // 404 falls under 4XX, which has no body to check.
        assert!(
            c.check(&seen("GET", "http://localhost:3000/api/users/9", 404, "{}"))
                .is_empty()
        );
        // The concrete path is matched before /users/{id}.
        assert_eq!(
            c.check(&seen(
                "GET",
                "http://localhost:3000/api/users/me",
                200,
                "{}"
            )),
            ["contract: body: me is required but missing"]
        );
    }

    #[test]
    fn responses_that_break_it() {
        let c = contract();
        let check = |m: &str, u: &str, s: u16, b: &str| {
            c.check(&seen(m, &format!("http://localhost:3000/api{u}"), s, b))
        };
        assert_eq!(
            check("GET", "/orders", 200, "{}"),
            ["contract: GET /api/orders is not in openapi.yaml"]
        );
        assert_eq!(
            check("DELETE", "/users/1", 204, ""),
            ["contract: DELETE /users/{id} is not documented in openapi.yaml (it has GET)"]
        );
        assert_eq!(
            check("GET", "/users/1", 500, "{}"),
            ["contract: status 500 is not documented for GET /users/{id} (it has 200, 4XX)"]
        );
        let bad = r#"{"id":0,"name":"","role":"root","tags":["a","a"],"score":"ABC","extra":1}"#;
        assert_eq!(
            check("GET", "/users/1", 200, bad),
            [
                "contract: body.id: 0 is below the minimum 1",
                "contract: body.name: is shorter than 1 characters",
                "contract: body.role: \"root\" is not one of [\"admin\",\"user\"]",
                "contract: body.tags: has repeated items",
                "contract: body.score: fits 0 of the oneOf schemas, not exactly 1",
                "contract: and 1 more",
            ]
        );
        assert_eq!(
            check("GET", "/users/1", 200, r#"{"id":"1"}"#),
            [
                "contract: body: name is required but missing",
                "contract: body.id: expected integer, got string",
            ]
        );
        let mut html = seen("GET", "http://localhost:3000/api/users/1", 200, "<p>");
        html.response_headers = vec![("content-type".into(), "text/html".into())];
        assert_eq!(
            c.check(&html),
            ["contract: 200 response is text/html, but GET /users/{id} documents application/json"]
        );
    }

    #[test]
    fn needs_openapi_3() {
        let err = Contract::new(json!({ "swagger": "2.0" }), "old.json".into())
            .err()
            .unwrap();
        assert!(err.to_string().contains("not an OpenAPI 3"));
    }
}
