//! A mock server: `hermetic mock SOURCE` answers requests on a local port
//! the way an API would, so a front end or another service can be worked
//! on before the API exists or while it's out of reach.
//!
//! The answers come from a cassette (`--cassette` recordings: each request
//! gets the response that was recorded for it, in the order they were) or
//! from an OpenAPI description (each documented operation answers with its
//! example, or a body made from its schema; the status is the first
//! success the operation lists). With OpenAPI, `Prefer: code=404` asks for
//! another documented status, as Prism does.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use axum::body::{Body, to_bytes};
use axum::http::{HeaderName, HeaderValue, Request, Response, StatusCode};
use serde_json::Value;

use crate::cassette::{Cassette, Interaction};
use crate::contract::Contract;

/// Where a mock's answers come from.
pub enum Source {
    Cassette(Vec<Interaction>),
    OpenApi(Contract),
}

impl Source {
    /// Reads a cassette (JSON with `hermetic_cassette`) or an OpenAPI
    /// description (YAML or JSON).
    pub fn load(path: &Path) -> Result<Source> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("could not read {}", path.display()))?;
        let doc: Value = serde_yaml_ng::from_str(&text)
            .with_context(|| format!("{} is not YAML or JSON", path.display()))?;
        if doc.get("hermetic_cassette").is_some() {
            let cassette = Cassette::open(path, false)?;
            return Ok(Source::Cassette(cassette.interactions));
        }
        if doc.get("openapi").is_some() {
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            return Ok(Source::OpenApi(Contract::new(doc, name)?));
        }
        anyhow::bail!(
            "{} is neither a cassette (recorded with --cassette) nor an OpenAPI 3 description",
            path.display()
        )
    }

    /// How many requests (or operations) it can answer.
    pub fn size(&self) -> usize {
        match self {
            Source::Cassette(i) => i.len(),
            Source::OpenApi(c) => c.operations().len(),
        }
    }
}

/// An answer: status, headers, body.
#[derive(Debug, PartialEq)]
pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

/// Answers requests from a source. A cassette's answers for the same
/// request come in the order they were recorded, then the last one again.
pub struct Mock {
    source: Source,
    /// How many times each cassette request was answered.
    served: Mutex<HashMap<(String, String), usize>>,
}

impl Mock {
    pub fn new(source: Source) -> Mock {
        Mock {
            source,
            served: Mutex::new(HashMap::new()),
        }
    }

    /// The answer to `method` `target` (path and query), with the request's
    /// headers (for `Prefer`).
    pub fn answer(&self, method: &str, target: &str, prefer: Option<&str>) -> Answer {
        match &self.source {
            Source::Cassette(interactions) => self.cassette_answer(interactions, method, target),
            Source::OpenApi(contract) => from_openapi(contract, method, target, prefer),
        }
    }

    fn cassette_answer(&self, interactions: &[Interaction], method: &str, target: &str) -> Answer {
        let path = target.split('?').next().unwrap_or(target);
        let target_of = |i: &Interaction| match url::Url::parse(&i.request.url) {
            Ok(u) => match u.query() {
                Some(q) => format!("{}?{q}", u.path()),
                None => u.path().to_string(),
            },
            Err(_) => i.request.url.clone(),
        };
        let same = |exact: bool| -> Vec<&Interaction> {
            interactions
                .iter()
                .filter(|i| i.request.method.eq_ignore_ascii_case(method))
                .filter(|i| {
                    let t = target_of(i);
                    if exact {
                        t == target
                    } else {
                        t.split('?').next() == Some(path)
                    }
                })
                .collect()
        };
        let mut found = same(true);
        let exact = !found.is_empty();
        if !exact {
            found = same(false);
        }
        if found.is_empty() {
            return not_found(format!("{method} {target} isn't in the cassette"));
        }
        let key = (
            method.to_ascii_uppercase(),
            if exact {
                target.to_string()
            } else {
                path.to_string()
            },
        );
        let mut served = self.served.lock().unwrap();
        let n = served.entry(key).or_insert(0);
        let i = found[(*n).min(found.len() - 1)];
        *n += 1;
        Answer {
            status: i.response.status,
            headers: i.response.headers.clone(),
            body: i.response.body.clone(),
        }
    }
}

fn not_found(why: String) -> Answer {
    Answer {
        status: 404,
        headers: vec![("content-type".into(), "application/json".into())],
        body: serde_json::json!({ "error": "hermetic mock", "detail": why }).to_string(),
    }
}

fn from_openapi(contract: &Contract, method: &str, target: &str, prefer: Option<&str>) -> Answer {
    let path = target.split('?').next().unwrap_or(target);
    let Some(op) = contract.operation(method, path) else {
        return not_found(format!("{method} {path} isn't in {}", contract.name()));
    };
    let responses = op.get("responses").and_then(Value::as_object);
    let wanted = prefer
        .and_then(|p| {
            p.split([',', ';'])
                .find_map(|part| part.trim().strip_prefix("code="))
        })
        .map(|c| c.trim().to_string());
    let codes: Vec<&String> = responses.into_iter().flat_map(|r| r.keys()).collect();
    let code = match &wanted {
        Some(w) if codes.contains(&w) => w.clone(),
        Some(w) => {
            return not_found(format!("{method} {path} doesn't document a {w} response"));
        }
        None => {
            let mut ok: Vec<&&String> = codes.iter().filter(|c| c.starts_with('2')).collect();
            ok.sort();
            ok.first()
                .map(|c| c.to_string())
                .or_else(|| codes.first().map(|c| c.to_string()))
                .unwrap_or_else(|| "200".into())
        }
    };
    let status = match code.as_str() {
        "default" => 200,
        c if c.ends_with("XX") || c.ends_with("xx") => c[..1].parse::<u16>().unwrap_or(2) * 100,
        c => c.parse().unwrap_or(200),
    };
    let response = responses
        .and_then(|r| r.get(&code))
        .map(|r| contract.resolve_ref(r));
    let Some((media_type, media)) = response
        .and_then(|r| r.get("content"))
        .and_then(Value::as_object)
        .and_then(|c| {
            c.iter()
                .find(|(k, _)| k.contains("json"))
                .or_else(|| c.iter().next())
        })
    else {
        return Answer {
            status,
            headers: Vec::new(),
            body: String::new(),
        };
    };
    let example = crate::import::media_example(contract.doc(), media);
    let body = match example {
        Value::String(s) if !media_type.contains("json") => s,
        other => serde_json::to_string_pretty(&other).unwrap_or_default(),
    };
    Answer {
        status,
        headers: vec![("content-type".into(), media_type.clone())],
        body,
    }
}

/// Serves the mock on `addr` until the process stops. Prints each request.
pub async fn serve(mock: Mock, addr: SocketAddr, log: bool) -> Result<()> {
    let mock = Arc::new(mock);
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("could not listen on {addr}"))?;
    let app = axum::Router::new().fallback(move |request: Request<Body>| {
        let mock = mock.clone();
        async move {
            let method = request.method().to_string();
            let target = request
                .uri()
                .path_and_query()
                .map_or_else(|| "/".to_string(), |p| p.as_str().to_string());
            let prefer = request
                .headers()
                .get("prefer")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            // Read (and drop) the body, so the client isn't cut off.
            let _ = to_bytes(request.into_body(), 16 * 1024 * 1024).await;
            let answer = mock.answer(&method, &target, prefer.as_deref());
            if log {
                println!("{method} {target} -> {}", answer.status);
            }
            let mut response = Response::new(Body::from(answer.body));
            *response.status_mut() = StatusCode::from_u16(answer.status).unwrap_or(StatusCode::OK);
            for (k, v) in answer.headers {
                if let (Ok(k), Ok(v)) = (
                    HeaderName::try_from(k.as_str()),
                    HeaderValue::try_from(v.as_str()),
                ) {
                    response.headers_mut().append(k, v);
                }
            }
            response
        }
    });
    axum::serve(listener, app).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cassette::{Recorded, Request as Req};

    fn interaction(method: &str, url: &str, status: u16, body: &str) -> Interaction {
        Interaction {
            request: Req {
                method: method.into(),
                url: url.into(),
                headers: Default::default(),
                body: None,
            },
            response: Recorded {
                status,
                headers: vec![("content-type".into(), "application/json".into())],
                body: body.into(),
            },
            webhook: None,
        }
    }

    #[test]
    fn answers_from_a_cassette() {
        let mock = Mock::new(Source::Cassette(vec![
            interaction("GET", "http://api.test/users/7", 404, "{}"),
            interaction("POST", "http://api.test/users", 201, r#"{"id":7}"#),
            interaction("GET", "http://api.test/users/7", 200, r#"{"id":7}"#),
            interaction("GET", "http://api.test/search?q=a", 200, "[1]"),
        ]));
        // In order, then the last one again.
        assert_eq!(mock.answer("GET", "/users/7", None).status, 404);
        assert_eq!(mock.answer("POST", "/users", None).status, 201);
        assert_eq!(mock.answer("GET", "/users/7", None).status, 200);
        assert_eq!(mock.answer("GET", "/users/7", None).status, 200);
        // Another query: the same path's answer.
        assert_eq!(mock.answer("GET", "/search?q=b", None).body, "[1]");
        let missing = mock.answer("DELETE", "/users/7", None);
        assert_eq!(missing.status, 404);
        assert!(missing.body.contains("isn't in the cassette"));
    }

    #[test]
    fn answers_from_openapi() {
        let doc: Value = serde_yaml_ng::from_str(
            r##"
openapi: 3.1.0
info: { title: T, version: "1" }
servers: [{ url: "https://api.test/v1" }]
paths:
  /pets/{id}:
    get:
      responses:
        "200":
          content:
            application/json:
              schema: { $ref: "#/components/schemas/Pet" }
        "404":
          content:
            application/json:
              example: { error: gone }
  /pets:
    post:
      responses:
        "201": { description: made }
components:
  schemas:
    Pet:
      type: object
      properties:
        id: { type: integer, example: 7 }
        name: { type: string }
"##,
        )
        .unwrap();
        let mock = Mock::new(Source::OpenApi(
            Contract::new(doc, "pets.yaml".into()).unwrap(),
        ));
        let ok = mock.answer("GET", "/v1/pets/3", None);
        assert_eq!(ok.status, 200);
        let body: Value = serde_json::from_str(&ok.body).unwrap();
        assert_eq!(body, serde_json::json!({ "id": 7, "name": "" }));
        let gone = mock.answer("GET", "/v1/pets/3", Some("code=404"));
        assert_eq!((gone.status, gone.body.contains("gone")), (404, true));
        assert_eq!(mock.answer("POST", "/v1/pets", None).status, 201);
        assert_eq!(
            mock.answer("GET", "/v1/pets/3", Some("code=500")).status,
            404
        );
        assert!(
            mock.answer("GET", "/nowhere", None)
                .body
                .contains("isn't in pets.yaml")
        );
    }
}
