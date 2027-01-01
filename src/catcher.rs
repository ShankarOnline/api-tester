//! A local webhook catcher: a small HTTP server that accepts any request on
//! any path and hands it over, so you can see exactly what your app sends.

use std::fmt::Write as _;
use std::io::{self, Write};
use std::net::SocketAddr;
use std::path::Path;
use std::time::{Instant, SystemTime};

use anyhow::{Context, Result};
use axum::Router;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, DefaultBodyLimit, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use crate::fixture::Fixture;

/// Webhook bodies larger than this are refused (413).
const MAX_BODY: usize = 10 * 1024 * 1024;

/// One request the catcher received.
#[derive(Debug, Clone)]
pub struct Captured {
    pub method: Method,
    /// Path and query, like `/hooks/stripe?attempt=1`.
    pub uri: Uri,
    pub headers: HeaderMap,
    pub body: Bytes,
    pub from: SocketAddr,
    pub received: Instant,
    /// Wall-clock time it arrived, for showing to people.
    pub received_at: SystemTime,
}

/// What every request handler gets: where captured requests go, and what to
/// answer. axum clones this for each request; cloning a channel sender is
/// cheap and every clone feeds the same receiver.
#[derive(Clone)]
struct Shared {
    tx: mpsc::Sender<Captured>,
    status: StatusCode,
}

/// A catcher running in the background. Dropping it stops the server.
pub struct Running {
    /// The real address it listens on (useful with port 0).
    pub addr: SocketAddr,
    /// Every request, in the order it arrived.
    pub requests: mpsc::Receiver<Captured>,
    server: tokio::task::JoinHandle<()>,
}

impl Running {
    /// The URL to send webhooks to. A catcher listening on every interface
    /// (0.0.0.0) is reached through 127.0.0.1 from this machine.
    pub fn url(&self) -> String {
        let ip = if self.addr.ip().is_unspecified() {
            std::net::Ipv4Addr::LOCALHOST.into()
        } else {
            self.addr.ip()
        };
        format!("http://{}", SocketAddr::new(ip, self.addr.port()))
    }
}

impl Drop for Running {
    // RAII: when the owner goes away (say, a test file has finished), so does
    // the server, and its port is free again.
    fn drop(&mut self) {
        self.server.abort();
    }
}

/// Starts listening on `addr` in the background.
pub async fn start(addr: SocketAddr, status: StatusCode) -> Result<Running> {
    let listener = TcpListener::bind(addr)
        .await
        .with_context(|| format!("could not listen on {addr}"))?;
    let local = listener.local_addr()?;

    // Bounded: if the reader falls behind, handlers wait instead of
    // queueing requests in memory without limit.
    let (tx, rx) = mpsc::channel(256);
    let app = Router::new()
        .fallback(catch)
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .with_state(Shared { tx, status });

    let server = tokio::spawn(async move {
        let service = app.into_make_service_with_connect_info::<SocketAddr>();
        if let Err(e) = axum::serve(listener, service).await {
            eprintln!("catcher stopped: {e}");
        }
    });
    Ok(Running {
        addr: local,
        requests: rx,
        server,
    })
}

/// Handles every request, whatever its method and path.
/// `Bytes` must come last: it reads the body, which can only be read once.
async fn catch(
    State(shared): State<Shared>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> StatusCode {
    let captured = Captured {
        method,
        uri,
        headers,
        body,
        from,
        received: Instant::now(),
        received_at: SystemTime::now(),
    };
    // Fails only if nobody reads any more (we are shutting down).
    let _ = shared.tx.send(captured).await;
    shared.status
}

/// Runs the catcher and prints every request until Ctrl+C. With `record`,
/// also saves each one there as a fixture file.
pub async fn run(addr: SocketAddr, status: StatusCode, record: Option<&Path>) -> Result<()> {
    if let Some(dir) = record {
        // Fail now, not on the first webhook.
        std::fs::create_dir_all(dir)
            .with_context(|| format!("could not create {}", dir.display()))?;
    }
    let mut catcher = start(addr, status).await?;
    let (local, requests) = (catcher.addr, &mut catcher.requests);
    let started = Instant::now();
    let mut out = io::stdout();

    writeln!(
        out,
        "Catching webhooks on http://{local}  (answering {status}; Ctrl+C to stop)"
    )?;
    if local.ip().is_unspecified() {
        writeln!(
            out,
            "Listening on every network interface: use this machine's address from other devices."
        )?;
    }
    if let Some(dir) = record {
        writeln!(out, "Recording every request to {}/", dir.display())?;
    }
    writeln!(out)?;

    let mut count = 0;
    loop {
        tokio::select! {
            Some(captured) = requests.recv() => {
                count += 1;
                write!(out, "{}", format_captured(count, &captured, started))?;
                if let Some(dir) = record {
                    // A full disk should not stop the catcher: say so, go on.
                    match Fixture::from_captured(&captured).save_in(dir) {
                        Ok(path) => writeln!(out, "  saved as {}\n", path.display())?,
                        Err(e) => writeln!(out, "  NOT saved: {e:#}\n")?,
                    }
                }
                out.flush()?;
            }
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    writeln!(out, "Stopped after {count} request(s).")?;
    Ok(())
}

/// How a captured request is printed: request line, headers, then the body.
pub fn format_captured(n: usize, c: &Captured, since: Instant) -> String {
    let secs = c.received.saturating_duration_since(since).as_secs_f64();
    let mut s = format!(
        "#{n}  {} {}  from {}  (+{secs:.1}s)\n",
        c.method,
        c.uri,
        c.from.ip()
    );
    for (name, value) in &c.headers {
        let _ = writeln!(
            s,
            "  {name}: {}",
            value.to_str().unwrap_or("<non-text value>")
        );
    }
    s.push('\n');
    for line in body_text(&c.body).lines() {
        let _ = writeln!(s, "  {line}");
    }
    s.push('\n');
    s
}

/// The body as readable text: pretty JSON, plain text, or a size for binary data.
fn body_text(body: &[u8]) -> String {
    if body.is_empty() {
        return "(no body)".to_string();
    }
    if let Ok(json) = serde_json::from_slice::<serde_json::Value>(body) {
        // Turning a Value back into text cannot fail.
        return serde_json::to_string_pretty(&json).unwrap_or_default();
    }
    match std::str::from_utf8(body) {
        Ok(text) => text.to_string(),
        Err(_) => format!("({} bytes of binary data)", body.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    async fn catcher(status: StatusCode) -> (String, Running) {
        let c = start("127.0.0.1:0".parse().unwrap(), status).await.unwrap();
        (c.url(), c)
    }

    #[tokio::test]
    async fn dropping_the_catcher_frees_its_port() {
        let (base, c) = catcher(StatusCode::OK).await;
        let addr = c.addr;
        reqwest::get(&base).await.unwrap();
        drop(c);
        // The same port can be taken again once the old server is gone,
        // which is a moment after the drop.
        let mut again = start(addr, StatusCode::OK).await;
        for _ in 0..50 {
            if again.is_ok() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            again = start(addr, StatusCode::OK).await;
        }
        assert_eq!(again.unwrap().addr, addr);
    }

    #[tokio::test]
    async fn url_uses_localhost_for_every_interface() {
        let c = start("0.0.0.0:0".parse().unwrap(), StatusCode::OK)
            .await
            .unwrap();
        assert_eq!(c.url(), format!("http://127.0.0.1:{}", c.addr.port()));
    }

    #[tokio::test]
    async fn captures_a_json_webhook() {
        let (base, mut c) = catcher(StatusCode::OK).await;
        let response = reqwest::Client::new()
            .post(format!("{base}/hooks/stripe?attempt=1"))
            .header("stripe-signature", "t=1,v1=abc")
            .json(&json!({ "type": "payment.succeeded", "id": 7 }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);

        let got = c.requests.recv().await.unwrap();
        assert_eq!(got.method, Method::POST);
        assert_eq!(got.uri, "/hooks/stripe?attempt=1");
        assert_eq!(got.headers["stripe-signature"], "t=1,v1=abc");
        assert_eq!(&got.body[..], br#"{"type":"payment.succeeded","id":7}"#);
        assert!(got.from.ip().is_loopback());
    }

    #[tokio::test]
    async fn answers_with_the_chosen_status() {
        let (base, mut c) = catcher(StatusCode::ACCEPTED).await;
        let response = reqwest::get(format!("{base}/anything")).await.unwrap();
        assert_eq!(response.status(), 202);
        assert_eq!(c.requests.recv().await.unwrap().method, Method::GET);
    }

    #[tokio::test]
    async fn requests_arrive_in_order() {
        let (base, mut c) = catcher(StatusCode::OK).await;
        let client = reqwest::Client::new();
        for n in 1..=3 {
            client
                .put(format!("{base}/item/{n}"))
                .body("x")
                .send()
                .await
                .unwrap();
        }
        for n in 1..=3 {
            assert_eq!(
                c.requests.recv().await.unwrap().uri.path(),
                format!("/item/{n}")
            );
        }
    }

    #[tokio::test]
    async fn refuses_bodies_over_the_limit() {
        let (base, _c) = catcher(StatusCode::OK).await;
        let response = reqwest::Client::new()
            .post(&base)
            .body(vec![b'x'; MAX_BODY + 1])
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 413);
    }

    #[test]
    fn body_text_shows_json_text_or_binary() {
        assert_eq!(body_text(b""), "(no body)");
        // Field order is kept as sent (serde_json's preserve_order).
        assert_eq!(
            body_text(br#"{"z":1,"a":[2]}"#),
            "{\n  \"z\": 1,\n  \"a\": [\n    2\n  ]\n}"
        );
        assert_eq!(body_text(b"name=alice&x=1"), "name=alice&x=1");
        assert_eq!(body_text(&[0xff, 0xfe, 0x00]), "(3 bytes of binary data)");
    }

    #[test]
    fn format_shows_request_line_headers_and_body() {
        let since = Instant::now();
        let mut headers = HeaderMap::new();
        headers.insert("content-type", "application/json".parse().unwrap());
        let c = Captured {
            method: Method::POST,
            uri: "/hooks?x=1".parse().unwrap(),
            headers,
            body: Bytes::from_static(br#"{"ok":true}"#),
            from: "10.0.0.5:51234".parse().unwrap(),
            received: since,
            received_at: SystemTime::now(),
        };
        assert_eq!(
            format_captured(3, &c, since),
            "#3  POST /hooks?x=1  from 10.0.0.5  (+0.0s)\n  content-type: application/json\n\n  {\n    \"ok\": true\n  }\n\n"
        );
    }
}
