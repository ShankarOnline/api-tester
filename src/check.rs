//! Comparing a response with what a test expects.

use reqwest::header::HeaderMap;
use serde_json::Value;

use crate::testfile::Expect;

/// The parts of an HTTP response that tests can check.
#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: String,
}

/// Returns one message per failed expectation; empty means the test passed.
pub fn check(expect: &Expect, response: &Response) -> Vec<String> {
    let mut failures = Vec::new();

    if let Some(status) = expect.status
        && status != response.status
    {
        failures.push(format!(
            "status: expected {status}, got {}",
            response.status
        ));
    }

    for (name, expected) in &expect.headers {
        match response.headers.get(name.as_str()) {
            None => failures.push(format!("header {name}: missing")),
            Some(actual) if actual.as_bytes() != expected.as_bytes() => failures.push(format!(
                "header {name}: expected {expected:?}, got {:?}",
                String::from_utf8_lossy(actual.as_bytes())
            )),
            Some(_) => {}
        }
    }

    if let Some(needle) = &expect.body_contains
        && !response.body.contains(needle.as_str())
    {
        failures.push(format!("body: does not contain {needle:?}"));
    }

    if !expect.json.is_empty() {
        match serde_json::from_str::<Value>(&response.body) {
            Err(e) => failures.push(format!("json: body is not valid JSON ({e})")),
            Ok(body) => {
                for (pointer, expected) in &expect.json {
                    match crate::query::lookup(&body, pointer) {
                        Err(e) => failures.push(format!("json {pointer}: {e:#}")),
                        Ok(None) => failures.push(format!("json {pointer}: missing")),
                        Ok(Some(actual)) if actual != *expected => failures
                            .push(format!("json {pointer}: expected {expected}, got {actual}")),
                        Ok(Some(_)) => {}
                    }
                }
            }
        }
    }

    failures
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::CONTENT_TYPE;

    fn response(status: u16, body: &str) -> Response {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, "application/json".parse().unwrap());
        Response {
            status,
            headers,
            body: body.to_string(),
        }
    }

    fn expect(toml: &str) -> Expect {
        toml::from_str(toml).unwrap()
    }

    #[test]
    fn empty_expect_always_passes() {
        assert!(check(&Expect::default(), &response(500, "")).is_empty());
    }

    #[test]
    fn everything_matches() {
        let e = expect(
            r#"
            status = 200
            headers = { Content-Type = "application/json" }
            body_contains = "alice"
            json = { "/user/name" = "alice", "/user/id" = 7, "/tags/1" = "b" }
            "#,
        );
        let r = response(200, r#"{"user":{"id":7,"name":"alice"},"tags":["a","b"]}"#);
        assert_eq!(check(&e, &r), Vec::<String>::new());
    }

    #[test]
    fn reports_every_mismatch() {
        let e = expect(
            r#"
            status = 201
            headers = { content-type = "text/plain", x-missing = "1" }
            body_contains = "bob"
            json = { "/user/id" = 8, "/nope" = true }
            "#,
        );
        let r = response(200, r#"{"user":{"id":7}}"#);
        assert_eq!(
            check(&e, &r),
            [
                "status: expected 201, got 200",
                r#"header content-type: expected "text/plain", got "application/json""#,
                "header x-missing: missing",
                r#"body: does not contain "bob""#,
                "json /nope: missing",
                "json /user/id: expected 8, got 7",
            ]
        );
    }

    #[test]
    fn json_check_on_non_json_body() {
        let e = expect(r#"json = { "/a" = 1 }"#);
        let failures = check(&e, &response(200, "<html>"));
        assert_eq!(failures.len(), 1);
        assert!(failures[0].starts_with("json: body is not valid JSON"));
    }
}
