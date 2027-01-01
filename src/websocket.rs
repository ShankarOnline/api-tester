//! WebSocket tests: a test whose URL starts `ws://` or `wss://` connects,
//! sends its `send` messages in order, waits for `receive` messages (one
//! if not said), and closes.
//!
//! What comes back is given to the checks as a response, so `expect`,
//! `save`, assertions and scripts work as they do for HTTP: the status is
//! 101 (Switching Protocols), the headers are the handshake's, and the
//! body is a JSON list of the messages received, each one as JSON if it
//! is JSON and as text otherwise.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use reqwest::header::HeaderMap;
use serde_json::Value;
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};
use url::Url;

use crate::check::Response;

/// What a WebSocket test does once it's connected.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// The messages to send, in order, as text.
    pub send: Vec<String>,
    /// How many messages to wait for.
    pub receive: usize,
    /// How long to wait for them, connecting included.
    pub wait: Duration,
}

/// True for a `ws://` or `wss://` URL.
pub fn is_websocket(url: &str) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    lower.starts_with("ws://") || lower.starts_with("wss://")
}

/// A message as it is sent: text as it is, anything else as JSON.
pub fn message_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// A received message for the response body: JSON if it is, else text.
fn received(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|_| Value::from(text))
}

/// Connects, sends, and collects the messages that come back.
pub async fn exchange(url: &Url, headers: &HeaderMap, plan: &Plan) -> Result<Response> {
    let mut request = url
        .as_str()
        .into_client_request()
        .with_context(|| format!("bad WebSocket URL {url}"))?;
    for (name, value) in headers {
        request.headers_mut().insert(name.clone(), value.clone());
    }
    let seconds = plan.wait.as_secs_f32();
    let work = async {
        let (mut socket, handshake) = tokio_tungstenite::connect_async(request)
            .await
            .context("could not connect")?;
        for text in &plan.send {
            socket
                .send(Message::text(text.as_str()))
                .await
                .context("could not send a message")?;
        }
        let mut messages = Vec::new();
        while messages.len() < plan.receive {
            match socket.next().await {
                Some(Ok(Message::Text(text))) => messages.push(received(text.as_str())),
                Some(Ok(Message::Binary(bytes))) => {
                    messages.push(received(&String::from_utf8_lossy(&bytes)));
                }
                // Pings are answered by the library; a pong is not a message.
                Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => {}
                Some(Ok(Message::Close(_))) | None => break,
                Some(Err(e)) => return Err(e).context("the connection failed"),
            }
        }
        // Say goodbye; a server that's already gone is not an error.
        let _ = socket.close(None).await;
        Ok((handshake, messages))
    };
    let (handshake, messages) = match tokio::time::timeout(plan.wait, work).await {
        Ok(done) => done?,
        Err(_) => bail!(
            "websocket: waited {seconds} s for {} message(s) and gave up",
            plan.receive
        ),
    };
    if messages.len() < plan.receive {
        bail!(
            "websocket: the server closed after {} of {} message(s)",
            messages.len(),
            plan.receive
        );
    }
    Ok(Response {
        status: handshake.status().as_u16(),
        headers: handshake.headers().clone(),
        body: Value::Array(messages).to_string(),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use tokio::net::TcpListener;

    /// A server that answers each text message with `{"echo": <message>}`
    /// (the message as JSON if it is), and "bye" closes. Its `ws://` URL.
    pub(crate) async fn serve_echo() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let Ok(mut socket) = tokio_tungstenite::accept_async(stream).await else {
                        return;
                    };
                    while let Some(Ok(message)) = socket.next().await {
                        let Message::Text(text) = message else {
                            continue;
                        };
                        if text.as_str() == "bye" {
                            break;
                        }
                        let reply = serde_json::json!({ "echo": received(text.as_str()) });
                        if socket.send(Message::text(reply.to_string())).await.is_err() {
                            break;
                        }
                    }
                    let _ = socket.close(None).await;
                });
            }
        });
        format!("ws://{addr}")
    }

    fn plan(send: &[&str], receive: usize) -> Plan {
        Plan {
            send: send.iter().map(|s| s.to_string()).collect(),
            receive,
            wait: Duration::from_secs(5),
        }
    }

    #[tokio::test]
    async fn sends_and_collects() {
        let url = Url::parse(&serve_echo().await).unwrap();
        let response = exchange(&url, &HeaderMap::new(), &plan(&["hi", r#"{"n":1}"#], 2))
            .await
            .unwrap();
        assert_eq!(response.status, 101);
        assert_eq!(response.body, r#"[{"echo":"hi"},{"echo":{"n":1}}]"#);
    }

    #[tokio::test]
    async fn says_what_went_wrong() {
        let url = Url::parse(&serve_echo().await).unwrap();
        // The server closes before the second message.
        let err = exchange(&url, &HeaderMap::new(), &plan(&["hi", "bye"], 2))
            .await
            .unwrap_err();
        assert!(
            format!("{err:#}").contains("closed after 1 of 2"),
            "{err:#}"
        );
        // Nothing is sent, so nothing comes.
        let mut waiting = plan(&[], 1);
        waiting.wait = Duration::from_millis(200);
        let err = exchange(&url, &HeaderMap::new(), &waiting)
            .await
            .unwrap_err();
        assert!(format!("{err:#}").contains("gave up"), "{err:#}");
        // Nobody listening.
        let closed = Url::parse("ws://127.0.0.1:1/").unwrap();
        let err = exchange(&closed, &HeaderMap::new(), &plan(&[], 1))
            .await
            .unwrap_err();
        assert!(format!("{err:#}").contains("could not connect"), "{err:#}");
    }
}
