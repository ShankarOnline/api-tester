//! Running test files: send each request, check the response, report.

use std::io::{self, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use reqwest::Client;

use crate::check::{Response, check};
use crate::testfile::{TestCase, TestFile};

/// Runs every test in every file, in order. Returns true if all passed.
pub async fn run_files(paths: &[PathBuf], timeout: Duration) -> Result<bool> {
    // Load every file first, so a mistake in one fails before any request is sent.
    let files = paths
        .iter()
        .map(|path| Ok((path, TestFile::load(path)?)))
        .collect::<Result<Vec<_>>>()?;

    let client = Client::builder().timeout(timeout).build()?;
    let mut out = io::stdout();
    let (mut passed, mut failed) = (0, 0);

    for (path, file) in &files {
        writeln!(out, "{}", path.display())?;
        for case in &file.tests {
            let started = Instant::now();
            let failures = match execute(&client, case).await {
                Ok(response) => check(&case.expect, &response),
                // Could not get a response at all (DNS, refused, timeout...).
                Err(e) => vec![format!("{e:#}")],
            };
            let ms = started.elapsed().as_millis();

            if failures.is_empty() {
                passed += 1;
                writeln!(out, "  ✓ {} ({ms} ms)", case.name)?;
            } else {
                failed += 1;
                writeln!(out, "  ✗ {} ({ms} ms)", case.name)?;
                for failure in failures {
                    writeln!(out, "      {failure}")?;
                }
            }
        }
    }

    writeln!(
        out,
        "\n{} tests: {passed} passed, {failed} failed",
        passed + failed
    )?;
    Ok(failed == 0)
}

/// Sends one test's request and collects the response.
async fn execute(client: &Client, case: &TestCase) -> Result<Response> {
    let mut request = client.request(case.method()?, &case.url);
    for (name, value) in &case.headers {
        request = request.header(name, value);
    }
    if let Some(body) = &case.body {
        request = request.body(body.clone());
    }
    if let Some(json) = &case.json {
        request = request.json(json);
    }

    let response = request.send().await.context("request failed")?;
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let body = response
        .text()
        .await
        .context("could not read response body")?;
    Ok(Response {
        status,
        headers,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// A tiny HTTP server on localhost that answers every request with `body`.
    /// Localhost works inside the Nix sandbox, so these tests stay hermetic.
    async fn serve_json(body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let _ = socket.read(&mut buf).await;
                let _ = socket.write_all(reply.as_bytes()).await;
                // Read until the client hangs up, so the reply is not cut off.
                while matches!(socket.read(&mut buf).await, Ok(n) if n > 0) {}
            }
        });
        format!("http://{addr}")
    }

    fn one_test(toml: &str) -> TestCase {
        TestFile::parse(toml).unwrap().tests.remove(0)
    }

    #[tokio::test]
    async fn passing_test_against_local_server() {
        let url = serve_json(r#"{"id":7,"name":"alice"}"#).await;
        let case = one_test(&format!(
            r#"
            [[test]]
            name = "get user"
            url = "{url}/users/7"
            [test.expect]
            status = 200
            headers = {{ content-type = "application/json" }}
            json = {{ "/id" = 7, "/name" = "alice" }}
            "#
        ));
        let response = execute(&Client::new(), &case).await.unwrap();
        assert_eq!(check(&case.expect, &response), Vec::<String>::new());
    }

    #[tokio::test]
    async fn failing_test_against_local_server() {
        let url = serve_json(r#"{"id":7}"#).await;
        let case = one_test(&format!(
            r#"
            [[test]]
            name = "create user"
            method = "POST"
            url = "{url}/users"
            json = {{ name = "bob" }}
            [test.expect]
            status = 201
            json = {{ "/id" = 8 }}
            "#
        ));
        let response = execute(&Client::new(), &case).await.unwrap();
        assert_eq!(
            check(&case.expect, &response),
            [
                "status: expected 201, got 200",
                "json /id: expected 8, got 7"
            ]
        );
    }

    #[tokio::test]
    async fn unreachable_server_is_an_error() {
        // Bind a port, then free it, so nothing is listening there.
        let addr = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap()
            .local_addr()
            .unwrap();
        let case = one_test(&format!("[[test]]\nname = \"x\"\nurl = \"http://{addr}\""));
        assert!(execute(&Client::new(), &case).await.is_err());
    }
}
