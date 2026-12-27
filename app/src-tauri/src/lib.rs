//! Hermetic's desktop app, the Rust side. The window (app/src) calls the
//! commands below and listens for "webhook" events. The work itself is done
//! by the same library the `api-tester` command uses.

use std::error::Error;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant, UNIX_EPOCH};

use api_tester::catcher::{self, Captured};
use api_tester::fixture::Fixture;
use api_tester::signature::Scheme;
use http::StatusCode;
use serde::{Deserialize, Serialize};
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter, Manager, State};

/// The app's state, shared by every command (Tauri hands it to them).
#[derive(Default)]
struct Inspector {
    /// The task forwarding the running catcher's webhooks. It owns the
    /// catcher, so aborting it drops the catcher, which stops its server.
    forwarder: Mutex<Option<JoinHandle<()>>>,
    /// Everything caught, in order: a webhook's id is its index. Kept here,
    /// not in the window, so a fixture is saved from the exact bytes.
    caught: Mutex<Vec<Captured>>,
    /// For replays. One client reuses connections across them.
    client: reqwest::Client,
}

/// Give up on a replay after this long.
const REPLAY_TIMEOUT: Duration = Duration::from_secs(30);

/// Show at most this much of a replay's response body.
const SHOWN_BODY: usize = 256 * 1024;

/// How to re-sign a replay. The secret lives only in this request: it is
/// never written anywhere.
#[derive(Deserialize)]
struct Sign {
    scheme: Scheme,
    secret: String,
}

/// What came back from a replay.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReplayResult {
    status: u16,
    /// Like "OK" or "Not Found".
    reason: String,
    ms: u64,
    headers: Vec<(String, String)>,
    /// The body as text (at most SHOWN_BODY bytes), or None when not UTF-8.
    body_text: Option<String>,
    size: usize,
}

/// A webhook as the window sees it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Webhook {
    id: usize,
    method: String,
    path: String,
    query: Option<String>,
    headers: Vec<(String, String)>,
    /// The body as text, or None when it is not UTF-8.
    body_text: Option<String>,
    size: usize,
    from: String,
    received_ms: u64,
}

impl Webhook {
    fn new(id: usize, c: &Captured) -> Self {
        Webhook {
            id,
            method: c.method.to_string(),
            path: c.uri.path().to_string(),
            query: c.uri.query().map(str::to_string),
            headers: c
                .headers
                .iter()
                .map(|(name, value)| {
                    let value = String::from_utf8_lossy(value.as_bytes()).into_owned();
                    (name.to_string(), value)
                })
                .collect(),
            body_text: std::str::from_utf8(&c.body).ok().map(str::to_string),
            size: c.body.len(),
            from: c.from.ip().to_string(),
            received_ms: c
                .received_at
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64),
        }
    }
}

/// Starts the catcher (stopping one already running) and returns its URL.
#[tauri::command]
async fn start_catcher(
    app: AppHandle,
    state: State<'_, Inspector>,
    host: String,
    port: u16,
    status: u16,
) -> Result<String, String> {
    stop(&state);
    let host: IpAddr = host
        .trim()
        .parse()
        .map_err(|_| format!("{host:?} is not an IP address, like 127.0.0.1"))?;
    let status = StatusCode::from_u16(status).map_err(|e| e.to_string())?;
    let mut running = catcher::start(SocketAddr::new(host, port), status)
        .await
        .map_err(|e| format!("{e:#}"))?;
    let url = running.url();

    let forwarder = tauri::async_runtime::spawn(async move {
        while let Some(captured) = running.requests.recv().await {
            let webhook = {
                // The lock is held only for this block: never across an await.
                let inspector = app.state::<Inspector>();
                let mut caught = inspector.caught.lock().unwrap();
                let webhook = Webhook::new(caught.len(), &captured);
                caught.push(captured);
                webhook
            };
            let _ = app.emit("webhook", webhook);
        }
    });
    *state.forwarder.lock().unwrap() = Some(forwarder);
    Ok(url)
}

#[tauri::command]
fn stop_catcher(state: State<'_, Inspector>) {
    stop(&state);
}

fn stop(inspector: &Inspector) {
    if let Some(forwarder) = inspector.forwarder.lock().unwrap().take() {
        forwarder.abort();
    }
}

/// Forgets every webhook caught so far.
#[tauri::command]
fn clear(state: State<'_, Inspector>) {
    state.caught.lock().unwrap().clear();
}

/// Saves a webhook as a fixture file in `dir`; returns the file's path.
#[tauri::command]
fn save_fixture(state: State<'_, Inspector>, id: usize, dir: String) -> Result<String, String> {
    let fixture = {
        let caught = state.caught.lock().unwrap();
        let captured = caught.get(id).ok_or("that webhook is no longer here")?;
        Fixture::from_captured(captured)
    };
    let path = fixture
        .save_in(Path::new(&dir))
        .map_err(|e| format!("{e:#}"))?;
    Ok(path.display().to_string())
}

/// Sends a caught webhook again, to `url`, optionally re-signed.
#[tauri::command]
async fn replay(
    state: State<'_, Inspector>,
    id: usize,
    url: String,
    sign: Option<Sign>,
) -> Result<ReplayResult, String> {
    let fixture = {
        let caught = state.caught.lock().unwrap();
        let captured = caught.get(id).ok_or("that webhook is no longer here")?;
        Fixture::from_captured(captured)
    };
    send_replay(&state.client, &fixture, &url, sign.as_ref()).await
}

/// The replay itself, apart from Tauri so tests can run it. It goes through
/// the same `Fixture::request` as `api-tester replay`: same bytes either way.
async fn send_replay(
    client: &reqwest::Client,
    fixture: &Fixture,
    url: &str,
    sign: Option<&Sign>,
) -> Result<ReplayResult, String> {
    let url = url.trim();
    if url.is_empty() {
        return Err("Enter the URL to send it to.".to_string());
    }
    if sign.is_some_and(|s| s.secret.is_empty()) {
        return Err("Enter the signing secret, or choose not to sign.".to_string());
    }
    let request = fixture
        .request(client, url, sign.map(|s| (s.scheme, s.secret.as_str())))
        .map_err(|e| format!("{e:#}"))?
        .timeout(REPLAY_TIMEOUT);

    let started = Instant::now();
    let response = request.send().await.map_err(|e| with_causes(&e))?;
    let status = response.status();
    let headers = response
        .headers()
        .iter()
        .map(|(name, value)| {
            let value = String::from_utf8_lossy(value.as_bytes()).into_owned();
            (name.to_string(), value)
        })
        .collect();
    let body = response.bytes().await.map_err(|e| with_causes(&e))?;
    let ms = started.elapsed().as_millis() as u64;

    let shown = &body[..body.len().min(SHOWN_BODY)];
    Ok(ReplayResult {
        status: status.as_u16(),
        reason: status.canonical_reason().unwrap_or("").to_string(),
        ms,
        headers,
        // A cut can land inside a character: keep the text up to there.
        body_text: match std::str::from_utf8(shown) {
            Ok(text) => Some(text.to_string()),
            Err(e) if e.error_len().is_none() => {
                Some(String::from_utf8_lossy(&shown[..e.valid_up_to()]).into_owned())
            }
            Err(_) => None,
        },
        size: body.len(),
    })
}

/// "error sending request: Connection refused", not just the first part:
/// the useful reason is usually at the end of the chain.
fn with_causes(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if !text.contains(&cause_text) {
            text = format!("{text}: {cause_text}");
        }
        source = cause.source();
    }
    text
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Inspector::default())
        .invoke_handler(tauri::generate_handler![
            start_catcher,
            stop_catcher,
            clear,
            save_fixture,
            replay
        ])
        .run(tauri::generate_context!())
        .expect("error while running Hermetic");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn webhook_for_the_window() {
        let mut headers = http::HeaderMap::new();
        headers.insert("content-type", "application/json".parse().unwrap());
        let c = Captured {
            method: http::Method::POST,
            uri: "/hooks/stripe?attempt=2".parse().unwrap(),
            headers,
            body: axum_body(br#"{"ok":true}"#),
            from: "10.0.0.5:51234".parse().unwrap(),
            received: Instant::now(),
            received_at: UNIX_EPOCH + Duration::from_millis(1_767_225_600_123),
        };
        let w = Webhook::new(4, &c);
        assert_eq!(w.id, 4);
        assert_eq!(
            (w.method.as_str(), w.path.as_str()),
            ("POST", "/hooks/stripe")
        );
        assert_eq!(w.query.as_deref(), Some("attempt=2"));
        assert_eq!(
            w.headers,
            [("content-type".into(), "application/json".into())]
        );
        assert_eq!(w.body_text.as_deref(), Some(r#"{"ok":true}"#));
        assert_eq!((w.size, w.from.as_str()), (11, "10.0.0.5"));
        assert_eq!(w.received_ms, 1_767_225_600_123);

        // Not text: no body_text, but the size is still there.
        let binary = Captured {
            body: axum_body(&[0xff, 0xfe]),
            ..c
        };
        let w = Webhook::new(5, &binary);
        assert_eq!((w.body_text, w.size), (None, 2));
    }

    #[tokio::test]
    async fn replays_the_exact_body_and_re_signs_it() {
        let mut c = catcher::start("127.0.0.1:0".parse().unwrap(), StatusCode::ACCEPTED)
            .await
            .unwrap();
        let client = reqwest::Client::new();
        let body = "{\"ref\":\"refs/heads/main\"}\r\n";
        client
            .post(format!("{}/hooks/github", c.url()))
            .header("x-hub-signature-256", "sha256=signed-with-their-secret")
            .body(body)
            .send()
            .await
            .unwrap();
        let fixture = Fixture::from_captured(&c.requests.recv().await.unwrap());

        let sign = Sign {
            scheme: Scheme::Github,
            secret: "my-test-secret".into(),
        };
        let url = format!("{}/again", c.url());
        let result = send_replay(&client, &fixture, &url, Some(&sign))
            .await
            .unwrap();
        assert_eq!((result.status, result.reason.as_str()), (202, "Accepted"));
        assert_eq!((result.body_text.as_deref(), result.size), (Some(""), 0));

        let replayed = c.requests.recv().await.unwrap();
        assert_eq!(replayed.uri, "/again");
        assert_eq!(&replayed.body[..], body.as_bytes());
        // One signature header, the new one, made with our secret.
        assert_eq!(
            replayed
                .headers
                .get_all("x-hub-signature-256")
                .iter()
                .count(),
            1
        );
        let header = replayed.headers["x-hub-signature-256"].to_str().unwrap();
        assert_eq!(
            Scheme::Github.verify("my-test-secret", body.as_bytes(), Some(header), 0),
            Ok(())
        );
    }

    #[tokio::test]
    async fn replay_errors_say_what_is_wrong() {
        let fixture = Fixture::parse("method = \"POST\"\npath = \"/\"\nbody = \"x\"").unwrap();
        let client = reqwest::Client::new();

        let err = send_replay(&client, &fixture, "  ", None)
            .await
            .unwrap_err();
        assert!(err.contains("Enter the URL"), "{err}");

        let no_secret = Sign {
            scheme: Scheme::Stripe,
            secret: String::new(),
        };
        let err = send_replay(&client, &fixture, "http://x", Some(&no_secret))
            .await
            .unwrap_err();
        assert!(err.contains("signing secret"), "{err}");

        // A port nobody listens on: the reason (refused) must be in the text.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let url = format!("http://127.0.0.1:{port}/");
        let err = send_replay(&client, &fixture, &url, None)
            .await
            .unwrap_err();
        assert!(err.to_lowercase().contains("refused"), "{err}");
    }

    fn axum_body(bytes: &[u8]) -> bytes::Bytes {
        bytes::Bytes::copy_from_slice(bytes)
    }

    #[test]
    fn json_field_names_match_the_window() {
        let w = Webhook {
            id: 0,
            method: "GET".into(),
            path: "/".into(),
            query: None,
            headers: vec![],
            body_text: None,
            size: 0,
            from: "::1".into(),
            received_ms: 1,
        };
        let json = serde_json::to_value(&w).unwrap();
        // Must match the Webhook interface in app/src/lib/types.ts.
        for key in [
            "id",
            "method",
            "path",
            "query",
            "headers",
            "bodyText",
            "size",
            "from",
            "receivedMs",
        ] {
            assert!(json.get(key).is_some(), "missing {key}");
        }
    }
}
