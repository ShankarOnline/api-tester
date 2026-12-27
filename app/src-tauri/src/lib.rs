//! Hermetic's desktop app, the Rust side. The window (app/src) calls the
//! commands below and listens for "webhook" events. The work itself is done
//! by the same library the `api-tester` command uses.

use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use api_tester::catcher::{self, Captured};
use api_tester::fixture::Fixture;
use http::StatusCode;
use serde::Serialize;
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Inspector::default())
        .invoke_handler(tauri::generate_handler![
            start_catcher,
            stop_catcher,
            clear,
            save_fixture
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
