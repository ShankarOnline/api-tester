//! WebSocket tests: a test whose URL starts `ws://` or `wss://` connects,
//! sends its `send` messages in order, waits for `receive` messages (one
//! if not said), and closes.
//!
//! What comes back is given to the checks as a response, so `expect`,
//! `save`, assertions and scripts work as they do for HTTP: the status is
//! 101 (Switching Protocols), the headers are the handshake's, and the
//! body is a JSON list of the messages received, each one as JSON if it
//! is JSON and as text otherwise.
//!
//! A GraphQL request to a `ws://` URL is a subscription: see
//! [`subscription`].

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
    /// A GraphQL subscription: the request (`{"query", "variables"}`, as
    /// JSON text) to subscribe with. Nothing in `send` is sent then, and
    /// `receive` counts the results.
    pub subscribe: Option<String>,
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

/// The two protocols GraphQL servers speak over a WebSocket: the current
/// one (the `graphql-ws` library's) and the older one it replaced (the
/// `subscriptions-transport-ws` library's). The server picks.
const GRAPHQL_PROTOCOLS: &str = "graphql-transport-ws, graphql-ws";
const SUBSCRIPTION_ID: &str = "1";

/// A GraphQL subscription: connects, subscribes, and collects `receive`
/// results. The response body is a JSON list of them, each as an HTTP
/// GraphQL response would be (`{"data": ...}`); an error from the server
/// ends the list with `{"errors": [...]}`.
async fn subscription(url: &Url, headers: &HeaderMap, plan: &Plan) -> Result<Response> {
    let payload: Value = serde_json::from_str(plan.subscribe.as_deref().unwrap_or_default())
        .context("graphql: the request isn't JSON (are its variables?)")?;
    let mut request = url
        .as_str()
        .into_client_request()
        .with_context(|| format!("bad WebSocket URL {url}"))?;
    for (name, value) in headers {
        // The body goes in a message, not the handshake.
        if name != reqwest::header::CONTENT_TYPE {
            request.headers_mut().insert(name.clone(), value.clone());
        }
    }
    let protocol = reqwest::header::SEC_WEBSOCKET_PROTOCOL;
    if !request.headers().contains_key(&protocol) {
        request.headers_mut().insert(
            protocol.clone(),
            reqwest::header::HeaderValue::from_static(GRAPHQL_PROTOCOLS),
        );
    }
    let seconds = plan.wait.as_secs_f32();
    let work = async {
        let (mut socket, handshake) = tokio_tungstenite::connect_async(request)
            .await
            .context("could not connect")?;
        // The older protocol has other names for the same steps.
        let old = handshake
            .headers()
            .get(&protocol)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|p| p.trim().eq_ignore_ascii_case("graphql-ws"));
        let (subscribe, result, stop) = if old {
            ("start", "data", "stop")
        } else {
            ("subscribe", "next", "complete")
        };
        let say = |value: Value| Message::text(value.to_string());
        socket
            .send(say(
                serde_json::json!({ "type": "connection_init", "payload": {} }),
            ))
            .await
            .context("could not send a message")?;
        let mut results = Vec::new();
        let mut ended = false;
        while results.len() < plan.receive && !ended {
            let text = match socket.next().await {
                Some(Ok(Message::Text(text))) => text.as_str().to_string(),
                Some(Ok(Message::Binary(bytes))) => String::from_utf8_lossy(&bytes).into_owned(),
                Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => continue,
                Some(Ok(Message::Close(frame))) => {
                    // A server refusing says why as it closes.
                    if let Some(frame) = frame.filter(|f| !f.reason.is_empty()) {
                        bail!(
                            "graphql: the server closed the connection: {}",
                            frame.reason
                        );
                    }
                    break;
                }
                None => break,
                Some(Err(e)) => return Err(e).context("the connection failed"),
            };
            let Ok(message) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let mine = message["id"]
                .as_str()
                .is_none_or(|id| id == SUBSCRIPTION_ID);
            match message["type"].as_str().unwrap_or_default() {
                "connection_ack" => socket
                    .send(say(serde_json::json!({
                        "type": subscribe, "id": SUBSCRIPTION_ID, "payload": payload
                    })))
                    .await
                    .context("could not send a message")?,
                "ping" => socket
                    .send(say(serde_json::json!({ "type": "pong" })))
                    .await
                    .context("could not send a message")?,
                "connection_error" => bail!(
                    "graphql: the server refused the connection: {}",
                    message["payload"]
                ),
                kind if kind == result && mine => results.push(message["payload"].clone()),
                "error" if mine => {
                    // A list of errors, or (the older protocol) one.
                    let errors = match &message["payload"] {
                        Value::Array(list) => Value::Array(list.clone()),
                        one => Value::Array(vec![one.clone()]),
                    };
                    results.push(serde_json::json!({ "errors": errors }));
                    ended = true;
                }
                "complete" if mine => ended = true,
                _ => {}
            }
        }
        if !ended {
            let _ = socket
                .send(say(
                    serde_json::json!({ "type": stop, "id": SUBSCRIPTION_ID }),
                ))
                .await;
        }
        let _ = socket.close(None).await;
        Ok((handshake, results, ended))
    };
    let (handshake, results, ended) = match tokio::time::timeout(plan.wait, work).await {
        Ok(done) => done?,
        Err(_) => bail!(
            "graphql: waited {seconds} s for {} result(s) from the subscription and gave up",
            plan.receive
        ),
    };
    // One that ended with an error is for the checks to judge.
    let failed = results.last().is_some_and(|r| r.get("errors").is_some());
    if results.len() < plan.receive && !(ended && failed) {
        bail!(
            "graphql: the subscription ended after {} of {} result(s)",
            results.len(),
            plan.receive
        );
    }
    Ok(Response {
        status: handshake.status().as_u16(),
        headers: handshake.headers().clone(),
        body: Value::Array(results).to_string(),
    })
}

/// Connects, sends, and collects the messages that come back.
pub async fn exchange(url: &Url, headers: &HeaderMap, plan: &Plan) -> Result<Response> {
    if plan.subscribe.is_some() {
        return subscription(url, headers, plan).await;
    }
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
            subscribe: None,
        }
    }

    /// A GraphQL server for subscriptions, speaking the protocol named
    /// (`graphql-transport-ws` or the older `graphql-ws`): it counts up
    /// from 1 to the `to` variable, then completes. A query with `fail`
    /// in it gets an error instead. Its `ws://` URL.
    pub(crate) async fn serve_graphql(protocol: &'static str) -> String {
        use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (result, old) = match protocol {
            "graphql-ws" => ("data", true),
            _ => ("next", false),
        };
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let pick = |_: &Request, mut response: Response| {
                        response
                            .headers_mut()
                            .insert("sec-websocket-protocol", protocol.parse().unwrap());
                        Ok(response)
                    };
                    let Ok(mut socket) = tokio_tungstenite::accept_hdr_async(stream, pick).await
                    else {
                        return;
                    };
                    let say = |value: Value| Message::text(value.to_string());
                    while let Some(Ok(Message::Text(text))) = socket.next().await {
                        let message: Value = serde_json::from_str(text.as_str()).unwrap();
                        let id = message["id"].clone();
                        match message["type"].as_str().unwrap() {
                            "connection_init" => {
                                let _ = socket
                                    .send(say(serde_json::json!({"type": "connection_ack"})))
                                    .await;
                                if !old {
                                    let _ =
                                        socket.send(say(serde_json::json!({"type": "ping"}))).await;
                                }
                            }
                            "subscribe" | "start" => {
                                let query = message["payload"]["query"].as_str().unwrap();
                                if query.contains("fail") {
                                    let error = serde_json::json!({"message": "Not signed in"});
                                    let payload = if old {
                                        error
                                    } else {
                                        Value::Array(vec![error])
                                    };
                                    let _ = socket
                                        .send(say(serde_json::json!({
                                            "type": "error", "id": id, "payload": payload
                                        })))
                                        .await;
                                    continue;
                                }
                                let to = message["payload"]["variables"]["to"].as_u64().unwrap();
                                for n in 1..=to {
                                    let _ = socket
                                        .send(say(serde_json::json!({
                                            "type": result, "id": id,
                                            "payload": {"data": {"count": n}}
                                        })))
                                        .await;
                                }
                                let _ = socket
                                    .send(say(serde_json::json!({"type": "complete", "id": id})))
                                    .await;
                            }
                            _ => {}
                        }
                    }
                });
            }
        });
        format!("ws://{addr}")
    }

    #[tokio::test]
    async fn graphql_subscriptions() {
        let subscribe = |query: &str, to: u64, receive: usize| Plan {
            send: Vec::new(),
            receive,
            wait: Duration::from_secs(5),
            subscribe: Some(
                serde_json::json!({"query": query, "variables": {"to": to}}).to_string(),
            ),
        };
        for protocol in ["graphql-transport-ws", "graphql-ws"] {
            let url = Url::parse(&serve_graphql(protocol).await).unwrap();
            let count = "subscription($to: Int) { count(to: $to) }";
            let response = exchange(&url, &HeaderMap::new(), &subscribe(count, 3, 2))
                .await
                .unwrap();
            assert_eq!(response.status, 101, "{protocol}");
            assert_eq!(
                response.body, r#"[{"data":{"count":1}},{"data":{"count":2}}]"#,
                "{protocol}"
            );
            // It ends before there are enough results.
            let err = exchange(&url, &HeaderMap::new(), &subscribe(count, 1, 2))
                .await
                .unwrap_err();
            assert!(
                format!("{err:#}").contains("ended after 1 of 2"),
                "{protocol}: {err:#}"
            );
            // An error is a result, for the checks.
            let response = exchange(&url, &HeaderMap::new(), &subscribe("{ fail }", 1, 2))
                .await
                .unwrap();
            assert_eq!(
                response.body, r#"[{"errors":[{"message":"Not signed in"}]}]"#,
                "{protocol}"
            );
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
