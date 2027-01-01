//! gRPC requests: a test with a `grpc` method calls it with its messages
//! (written as JSON) and gets the answers back as JSON.
//!
//! What the messages look like comes from the service's `.proto` file, or,
//! when the test names none, from the server itself (gRPC server
//! reflection). The call is HTTP/2, as gRPC is: the messages go in the
//! request body, each behind a five-byte header, and the call's status
//! comes back in the trailers.
//!
//! What comes back is given to the checks as a response, so `expect`,
//! `save`, assertions and scripts work as they do for HTTP. The status is
//! the HTTP one (200). The headers are the response's headers and
//! trailers together, so `grpc-status` (0 when the call worked) and
//! `grpc-message` are among them. The body is the answer as JSON: one
//! message, or a JSON list of them when the server streams.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};
use http_body_util::BodyExt;
use prost_reflect::prost::Message;
use prost_reflect::prost_types::{FileDescriptorProto, FileDescriptorSet};
use prost_reflect::{DescriptorPool, DynamicMessage, MethodDescriptor, SerializeOptions};
use reqwest::header::{CONTENT_LENGTH, CONTENT_TYPE, HeaderMap};
use serde_json::Value;
use url::Url;

use crate::check::Response;

/// What a gRPC test does.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// The method to call: `package.Service/Method`.
    pub method: String,
    /// The `.proto` file that describes the service. None asks the server
    /// (reflection).
    pub proto: Option<PathBuf>,
    /// Folders to look in for the files the `.proto` file imports.
    pub includes: Vec<PathBuf>,
    /// The messages to send, in order, as JSON text.
    pub messages: Vec<String>,
    /// How many answers to wait for; None waits until the server ends the
    /// call.
    pub receive: Option<usize>,
    /// How long the call may take.
    pub wait: Duration,
}

/// True for a `grpc://` (plain) or `grpcs://` (TLS) URL.
pub fn is_grpc(url: &str) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    lower.starts_with("grpc://") || lower.starts_with("grpcs://")
}

/// A gRPC server's address as a URL: `localhost:50051` is
/// `grpc://localhost:50051`, and `http://` and `https://` are `grpc://`
/// and `grpcs://`.
pub fn address(url: &str) -> String {
    let url = url.trim();
    match url.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") => format!("grpc://{rest}"),
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => format!("grpcs://{rest}"),
        Some(_) => url.to_string(),
        None => format!("grpc://{url}"),
    }
}

/// `package.Service/Method` (with or without a `/` in front) as the
/// service's full name and the method's.
pub fn split_method(method: &str) -> Result<(&str, &str)> {
    let trimmed = method.trim().trim_start_matches('/');
    match trimmed.rsplit_once('/') {
        Some((service, name)) if !service.is_empty() && !name.is_empty() => Ok((service, name)),
        _ => bail!(
            "grpc: {method:?} isn't a method: write the service and the method, like helloworld.Greeter/SayHello"
        ),
    }
}

/// The names of the status codes a call can end with.
fn status_name(code: u32) -> &'static str {
    const NAMES: [&str; 17] = [
        "OK",
        "CANCELLED",
        "UNKNOWN",
        "INVALID_ARGUMENT",
        "DEADLINE_EXCEEDED",
        "NOT_FOUND",
        "ALREADY_EXISTS",
        "PERMISSION_DENIED",
        "RESOURCE_EXHAUSTED",
        "FAILED_PRECONDITION",
        "ABORTED",
        "OUT_OF_RANGE",
        "UNIMPLEMENTED",
        "INTERNAL",
        "UNAVAILABLE",
        "DATA_LOSS",
        "UNAUTHENTICATED",
    ];
    NAMES
        .get(code as usize)
        .copied()
        .unwrap_or("an unknown status")
}

/// How a call ended, if not well: "NOT_FOUND (5): no such user". None
/// for status 0, or when the answers were cut short before the status.
pub fn failure(headers: &HeaderMap) -> Option<String> {
    let code: u32 = headers
        .get("grpc-status")?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()?;
    if code == 0 {
        return None;
    }
    let message = headers
        .get("grpc-message")
        .and_then(|m| m.to_str().ok())
        .map(|m| {
            percent_encoding::percent_decode_str(m)
                .decode_utf8_lossy()
                .into_owned()
        })
        .filter(|m| !m.is_empty());
    Some(match message {
        Some(message) => format!("{} ({code}): {message}", status_name(code)),
        None => format!("{} ({code})", status_name(code)),
    })
}

/// The client gRPC calls go through: HTTP/2 from the first byte, which is
/// what a gRPC server speaks (with or without TLS).
fn client() -> reqwest::Client {
    let build = || {
        reqwest::Client::builder()
            .http2_prior_knowledge()
            .build()
            .unwrap_or_default()
    };
    // Each test has its own runtime, and a connection can't be used
    // from another runtime than the one it was made on.
    if cfg!(test) {
        return build();
    }
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(build).clone()
}

/// A message as it travels: a byte saying it isn't compressed, its
/// length, then the message.
fn frame(message: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(message.len() + 5);
    out.push(0);
    out.extend_from_slice(&(message.len() as u32).to_be_bytes());
    out.extend_from_slice(message);
    out
}

/// Takes the whole messages off the front of `buffer`.
fn take_frames(buffer: &mut Vec<u8>) -> Result<Vec<Vec<u8>>> {
    let mut messages = Vec::new();
    while buffer.len() >= 5 {
        let length = u32::from_be_bytes([buffer[1], buffer[2], buffer[3], buffer[4]]) as usize;
        if buffer.len() < 5 + length {
            break;
        }
        if buffer[0] != 0 {
            bail!("grpc: the server sent a compressed message, which Hermetic didn't ask for");
        }
        messages.push(buffer[5..5 + length].to_vec());
        buffer.drain(..5 + length);
    }
    Ok(messages)
}

/// The URL a call to `path` goes to: the address with `grpc` as `http`
/// and `grpcs` as `https`.
fn http_url(url: &Url, path: &str) -> Result<Url> {
    let scheme = match url.scheme() {
        "grpc" | "http" => "http",
        "grpcs" | "https" => "https",
        other => bail!("grpc: the URL must start grpc:// (or grpcs:// for TLS), not {other}://"),
    };
    let host = url.host_str().context("grpc: the URL has no host")?;
    let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
    Url::parse(&format!("{scheme}://{host}{port}{path}"))
        .with_context(|| format!("grpc: bad URL {url}"))
}

/// The URL of a call: the server's address with the method as its path,
/// like `grpc://localhost:50051/helloworld.Greeter/SayHello`.
pub fn call_url(address: &str, method: &str) -> Result<Url> {
    let (service, name) = split_method(method)?;
    let address = self::address(address);
    if !is_grpc(&address) {
        bail!("grpc: the URL must start grpc:// (or grpcs:// for TLS): {address}");
    }
    let mut url = Url::parse(&address).with_context(|| format!("bad URL {address:?}"))?;
    let path = format!("{}/{service}/{name}", url.path().trim_end_matches('/'));
    url.set_path(&path);
    Ok(url)
}

/// The server of a call, as the test wrote it: `grpc://host:port`.
fn shown(url: &Url) -> String {
    let scheme = if url.scheme() == "https" {
        "grpcs"
    } else {
        "grpc"
    };
    let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
    format!("{scheme}://{}{port}", url.host_str().unwrap_or_default())
}

/// One call on the wire: sends the framed messages, and collects the
/// answers (up to `limit` of them) with the headers and trailers.
async fn exchange(
    url: Url,
    headers: &HeaderMap,
    body: Vec<u8>,
    limit: Option<usize>,
) -> Result<(HeaderMap, Vec<Vec<u8>>)> {
    let mut request = client()
        .post(url.clone())
        .header(CONTENT_TYPE, "application/grpc")
        .header("te", "trailers")
        .header("grpc-accept-encoding", "identity");
    for (name, value) in headers {
        // The call sets its own; the rest is the call's metadata.
        if name != CONTENT_TYPE && name != CONTENT_LENGTH {
            request = request.header(name, value);
        }
    }
    let response = request
        .body(body)
        .send()
        .await
        .with_context(|| format!("grpc: could not reach {}", shown(&url)))?;
    let status = response.status();
    let mut all = response.headers().clone();
    let is_grpc = all
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/grpc"));
    if !status.is_success() || !is_grpc {
        bail!(
            "grpc: {} answered HTTP {} without a gRPC response: is it a gRPC server?",
            shown(&url),
            status.as_u16()
        );
    }
    let response: http::Response<reqwest::Body> = response.into();
    let mut stream = response.into_body();
    let mut buffer = Vec::new();
    let mut messages = Vec::new();
    while let Some(part) = stream.frame().await {
        let part = part.context("grpc: the connection failed")?;
        match part.into_data() {
            Ok(data) => {
                buffer.extend_from_slice(&data);
                messages.extend(take_frames(&mut buffer)?);
                if limit.is_some_and(|n| messages.len() >= n) {
                    // Enough: leaving now cancels the rest of the call.
                    messages.truncate(limit.unwrap_or(usize::MAX));
                    return Ok((all, messages));
                }
            }
            Err(part) => {
                if let Ok(trailers) = part.into_trailers() {
                    all.extend(trailers);
                }
            }
        }
    }
    Ok((all, messages))
}

// ------------------------------------------------------- what the service is

/// Descriptions already read, so a run reads each once: by the `.proto`
/// file (and when it last changed), or the server and service asked.
static POOLS: LazyLock<Mutex<HashMap<String, DescriptorPool>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Reads a `.proto` file (and what it imports) into descriptions.
fn from_proto(proto: &Path, includes: &[PathBuf]) -> Result<DescriptorPool> {
    let changed = std::fs::metadata(proto)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let key = format!("{}\n{changed:?}\n{includes:?}", proto.display());
    if let Some(pool) = POOLS.lock().expect("pools").get(&key) {
        return Ok(pool.clone());
    }
    if !proto.is_file() {
        bail!("grpc: there is no .proto file at {}", proto.display());
    }
    // Imports are looked for beside the file first, then in the folders
    // given.
    let beside: Vec<PathBuf> = proto.parent().map(Path::to_path_buf).into_iter().collect();
    let mut given = Vec::new();
    for folder in includes {
        if folder.is_dir() && !beside.contains(folder) && !given.contains(folder) {
            given.push(folder.clone());
        }
    }
    // An import may also be written from a folder further up, as in
    // `import "shop/types/money.proto"` inside `protos/shop/orders/`: so
    // if that finds nothing, each folder between the file and the ones
    // given is tried as the place imports start from.
    let mut tries = vec![[beside.clone(), given.clone()].concat()];
    let mut above = beside.first().and_then(|b| b.parent());
    while let Some(folder) = above {
        if !given.iter().any(|g| folder.starts_with(g) && folder != g) {
            break;
        }
        tries.push([vec![folder.to_path_buf()], given.clone()].concat());
        above = folder.parent();
    }
    let mut compiled = None;
    let mut first_error = None;
    for folders in &tries {
        match protox::compile([proto], folders) {
            Ok(set) => {
                compiled = Some(set);
                break;
            }
            Err(e) => first_error = first_error.or(Some(e)),
        }
    }
    let set = match (compiled, first_error) {
        (Some(set), _) => set,
        // protox's errors say the file, line and what's wrong.
        (None, Some(e)) => bail!("grpc: could not read {}: {e}", proto.display()),
        (None, None) => bail!("grpc: could not read {}", proto.display()),
    };
    let pool = DescriptorPool::from_file_descriptor_set(set)
        .with_context(|| format!("grpc: could not use {}", proto.display()))?;
    POOLS.lock().expect("pools").insert(key, pool.clone());
    Ok(pool)
}

/// The length-delimited fields of a protobuf message: each field's number
/// and bytes. (The reflection messages are small enough to read by hand.)
fn fields(mut bytes: &[u8]) -> Result<Vec<(u32, Vec<u8>)>> {
    use prost_reflect::prost::bytes::Buf;
    use prost_reflect::prost::encoding::{WireType, decode_key, decode_varint};
    let mut out = Vec::new();
    while bytes.has_remaining() {
        let (number, kind) = decode_key(&mut bytes)?;
        match kind {
            WireType::LengthDelimited => {
                let length = decode_varint(&mut bytes)? as usize;
                if length > bytes.len() {
                    bail!("a field is longer than its message");
                }
                out.push((number, bytes[..length].to_vec()));
                bytes.advance(length);
            }
            WireType::Varint => {
                decode_varint(&mut bytes)?;
            }
            WireType::ThirtyTwoBit if bytes.len() >= 4 => bytes.advance(4),
            WireType::SixtyFourBit if bytes.len() >= 8 => bytes.advance(8),
            _ => bail!("a field Hermetic can't read"),
        }
    }
    Ok(out)
}

/// The two names the reflection service has had.
const REFLECTION: [&str; 2] = ["grpc.reflection.v1", "grpc.reflection.v1alpha"];

/// Asks the server's reflection service one thing (`field` 3: a file by
/// name; 4: the file with this service in it) and gives the files it
/// sends back.
async fn reflect_once(
    base: &Url,
    headers: &HeaderMap,
    package: &str,
    field: u32,
    value: &str,
) -> Result<Vec<FileDescriptorProto>> {
    let mut request = Vec::new();
    prost_reflect::prost::encoding::string::encode(field, &value.to_string(), &mut request);
    let url = http_url(
        base,
        &format!(
            "{}/{package}.ServerReflection/ServerReflectionInfo",
            base.path().trim_end_matches('/')
        ),
    )?;
    let (all, answers) = exchange(url, headers, frame(&request), Some(1)).await?;
    if let Some(why) = failure(&all) {
        bail!("{why}");
    }
    let answer = answers.first().context("no answer")?;
    let mut files = Vec::new();
    for (number, bytes) in fields(answer)? {
        match number {
            // file_descriptor_response: each field 1 is one file.
            4 => {
                for (_, file) in fields(&bytes)?.into_iter().filter(|(n, _)| *n == 1) {
                    files.push(FileDescriptorProto::decode(file.as_slice())?);
                }
            }
            // error_response: field 2 is the message.
            7 => {
                let message = fields(&bytes)?
                    .into_iter()
                    .find(|(n, _)| *n == 2)
                    .map(|(_, m)| String::from_utf8_lossy(&m).into_owned())
                    .unwrap_or_default();
                bail!("{message}");
            }
            _ => {}
        }
    }
    Ok(files)
}

/// Asks the server what `service` looks like (gRPC server reflection).
async fn from_server(base: &Url, headers: &HeaderMap, service: &str) -> Result<DescriptorPool> {
    let key = format!("{base}\n{service}");
    if let Some(pool) = POOLS.lock().expect("pools").get(&key) {
        return Ok(pool.clone());
    }
    let no_reflection = |e: anyhow::Error| {
        anyhow::anyhow!(
            "grpc: the server didn't say what {service} looks like ({e:#}): name the service's .proto file, or turn on reflection in the server"
        )
    };
    // The current name first, then the one older servers have.
    let mut package = REFLECTION[0];
    let mut files = match reflect_once(base, headers, package, 4, service).await {
        Ok(files) => files,
        Err(first) if format!("{first:#}").starts_with("UNIMPLEMENTED") => {
            package = REFLECTION[1];
            reflect_once(base, headers, package, 4, service)
                .await
                .map_err(no_reflection)?
        }
        Err(e) => return Err(no_reflection(e)),
    };
    // Then the files those import, until there are none left to ask for.
    for _ in 0..200 {
        let have: BTreeSet<&str> = files.iter().map(|f| f.name()).collect();
        let Some(missing) = files
            .iter()
            .flat_map(|f| f.dependency.iter())
            .find(|d| !have.contains(d.as_str()))
            .cloned()
        else {
            break;
        };
        let more = reflect_once(base, headers, package, 3, &missing)
            .await
            .map_err(no_reflection)?;
        if !more.iter().any(|f| f.name() == missing) {
            return Err(no_reflection(anyhow::anyhow!("it has no file {missing}")));
        }
        for file in more {
            if !files.iter().any(|f| f.name() == file.name()) {
                files.push(file);
            }
        }
    }
    let pool = DescriptorPool::from_file_descriptor_set(FileDescriptorSet { file: files })
        .map_err(|e| no_reflection(e.into()))?;
    POOLS.lock().expect("pools").insert(key, pool.clone());
    Ok(pool)
}

/// Finds the method, or says what there is.
fn find_method(pool: &DescriptorPool, service: &str, method: &str) -> Result<MethodDescriptor> {
    let Some(found) = pool.get_service_by_name(service) else {
        let mut names: Vec<String> = pool.services().map(|s| s.full_name().to_string()).collect();
        names.sort();
        bail!(
            "grpc: there is no service {service} (there is: {})",
            if names.is_empty() {
                "none".to_string()
            } else {
                names.join(", ")
            }
        );
    };
    let Some(found) = found.methods().find(|m| m.name() == method) else {
        let names: Vec<String> = found.methods().map(|m| m.name().to_string()).collect();
        bail!(
            "grpc: {service} has no method {method} (it has: {})",
            names.join(", ")
        );
    };
    Ok(found)
}

/// A message as JSON: every field shown, even one that is 0 or empty,
/// so a check on it has something to find.
fn to_json(message: &DynamicMessage) -> Result<Value> {
    let options = SerializeOptions::new().skip_default_fields(false);
    message
        .serialize_with_options(serde_json::value::Serializer, &options)
        .context("grpc: could not show an answer as JSON")
}

/// Calls the method and collects what comes back. `url` is the server's
/// address, with or without the method as its path (see [`call_url`]).
pub async fn call(url: &Url, headers: &HeaderMap, plan: &Plan) -> Result<Response> {
    let (service, name) = split_method(&plan.method)?;
    let path = format!("/{service}/{name}");
    let mut base = url.clone();
    let prefix = url.path().strip_suffix(&path).unwrap_or(url.path());
    base.set_path(prefix.trim_end_matches('/'));
    let path = format!("{}{path}", base.path().trim_end_matches('/'));
    let url = &base;
    let seconds = plan.wait.as_secs_f32();
    let work = async {
        let pool = match &plan.proto {
            Some(proto) => from_proto(proto, &plan.includes)?,
            None => from_server(url, headers, service).await?,
        };
        let method = find_method(&pool, service, name)?;
        if plan.messages.len() > 1 && !method.is_client_streaming() {
            bail!(
                "grpc: {name} takes one message, not {}: only a method that takes a stream can be sent several",
                plan.messages.len()
            );
        }
        let mut body = Vec::new();
        for (i, text) in plan.messages.iter().enumerate() {
            let mut json = serde_json::Deserializer::from_str(text);
            let message = DynamicMessage::deserialize(method.input(), &mut json)
                .and_then(|m| json.end().map(|()| m))
                .map_err(|e| {
                    anyhow::anyhow!(
                        "grpc: message {} doesn't fit {}: {e}",
                        i + 1,
                        method.input().full_name()
                    )
                })?;
            body.extend(frame(&message.encode_to_vec()));
        }
        let (all, answers) = exchange(http_url(url, &path)?, headers, body, plan.receive).await?;
        let mut messages = Vec::new();
        for bytes in &answers {
            let message =
                DynamicMessage::decode(method.output(), bytes.as_slice()).with_context(|| {
                    format!(
                        "grpc: an answer isn't a {}: is the .proto file the server's?",
                        method.output().full_name()
                    )
                })?;
            messages.push(to_json(&message)?);
        }
        Ok((all, messages, method.is_server_streaming()))
    };
    let (all, mut messages, streams) = match tokio::time::timeout(plan.wait, work).await {
        Ok(done) => done?,
        Err(_) => bail!("grpc: waited {seconds} s for the call to finish and gave up"),
    };
    if let Some(wanted) = plan.receive
        && messages.len() < wanted
        && failure(&all).is_none()
    {
        bail!(
            "grpc: the call ended after {} of {wanted} message(s)",
            messages.len()
        );
    }
    let body = if streams {
        Value::Array(messages)
    } else {
        // One answer; none when the call failed.
        messages.pop().unwrap_or(Value::Null)
    };
    Ok(Response {
        status: 200,
        headers: all,
        body: body.to_string(),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, Response as HttpResponse};
    use http_body::Frame;
    use reqwest::header::HeaderValue;
    use tokio::net::TcpListener;

    pub(crate) const PROTO: &str = r#"syntax = "proto3";
package hello;

import "names.proto";

// Says hello.
service Greeter {
  rpc SayHello (HelloRequest) returns (HelloReply);
  rpc LotsOfReplies (HelloRequest) returns (stream HelloReply);
  rpc LotsOfGreetings (stream HelloRequest) returns (HelloReply);
}

message HelloRequest {
  string name = 1;
  int32 times = 2;
  names.Title title = 3;
}

message HelloReply {
  string message = 1;
  int32 count = 2;
  string seen_token = 3;
}
"#;
    pub(crate) const NAMES: &str =
        "syntax = \"proto3\";\npackage names;\n\nenum Title {\n  NONE = 0;\n  DR = 1;\n}\n";

    /// A folder with the test service's `.proto` files in it.
    pub(crate) fn proto_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hermetic-grpc-{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("protos")).unwrap();
        std::fs::write(dir.join("protos/hello.proto"), PROTO).unwrap();
        std::fs::write(dir.join("protos/names.proto"), NAMES).unwrap();
        dir
    }

    /// A gRPC answer: messages, then the status in the trailers.
    fn answer(messages: Vec<Vec<u8>>, status: u32, message: &str) -> HttpResponse<Body> {
        let mut trailers = HeaderMap::new();
        trailers.insert("grpc-status", status.to_string().parse().unwrap());
        if !message.is_empty() {
            let encoded: String =
                percent_encoding::utf8_percent_encode(message, percent_encoding::NON_ALPHANUMERIC)
                    .to_string();
            trailers.insert("grpc-message", encoded.parse().unwrap());
        }
        let mut parts: Vec<Result<Frame<bytes::Bytes>, std::convert::Infallible>> = messages
            .into_iter()
            .map(|m| Ok(Frame::data(bytes::Bytes::from(frame(&m)))))
            .collect();
        parts.push(Ok(Frame::trailers(trailers)));
        let body = http_body_util::StreamBody::new(futures_util::stream::iter(parts));
        HttpResponse::builder()
            .header("content-type", "application/grpc")
            .body(Body::new(body))
            .unwrap()
    }

    /// The `hello.Greeter` service of [`PROTO`], with reflection under its
    /// older name only (so asking finds it the second time). Gives the
    /// server's `grpc://` URL.
    pub(crate) async fn serve() -> String {
        // Read once: tests run side by side, and share the folder.
        static POOL: OnceLock<DescriptorPool> = OnceLock::new();
        let pool = POOL
            .get_or_init(|| {
                let dir = proto_dir("server");
                from_proto(&dir.join("protos/hello.proto"), &[]).unwrap()
            })
            .clone();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = move |request: Request<Body>| {
            let pool = pool.clone();
            async move {
                let path = request.uri().path().to_string();
                let token = request
                    .headers()
                    .get("x-token")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_string();
                let mut bytes = axum::body::to_bytes(request.into_body(), usize::MAX)
                    .await
                    .unwrap()
                    .to_vec();
                let sent = take_frames(&mut bytes).unwrap();
                let input = pool.get_message_by_name("hello.HelloRequest").unwrap();
                let output = pool.get_message_by_name("hello.HelloReply").unwrap();
                let requests: Vec<Value> = sent
                    .iter()
                    .filter(|_| path.starts_with("/hello."))
                    .map(|m| {
                        to_json(&DynamicMessage::decode(input.clone(), m.as_slice()).unwrap())
                            .unwrap()
                    })
                    .collect();
                let reply = |message: String, count: u64| {
                    let json = serde_json::json!({
                        "message": message, "count": count, "seenToken": token
                    });
                    DynamicMessage::deserialize(output.clone(), json)
                        .unwrap()
                        .encode_to_vec()
                };
                match path.as_str() {
                    "/hello.Greeter/SayHello" => {
                        let name = requests[0]["name"].as_str().unwrap();
                        if name == "nobody" {
                            return answer(Vec::new(), 5, "no such person: nobody");
                        }
                        let title = match requests[0]["title"].as_str() {
                            Some("DR") => "Dr ",
                            _ => "",
                        };
                        answer(vec![reply(format!("Hello {title}{name}"), 0)], 0, "")
                    }
                    "/hello.Greeter/LotsOfReplies" => {
                        let name = requests[0]["name"].as_str().unwrap();
                        let times = requests[0]["times"].as_u64().unwrap();
                        let replies = (1..=times).map(|n| reply(format!("Hello {name}"), n));
                        answer(replies.collect(), 0, "")
                    }
                    "/hello.Greeter/LotsOfGreetings" => {
                        let names: Vec<&str> = requests
                            .iter()
                            .map(|r| r["name"].as_str().unwrap())
                            .collect();
                        let all = format!("Hello {}", names.join(" and "));
                        answer(vec![reply(all, names.len() as u64)], 0, "")
                    }
                    "/grpc.reflection.v1alpha.ServerReflection/ServerReflectionInfo" => {
                        // One question: a file by name (3), or the file
                        // with a service in it (4).
                        let (number, asked) = fields(&sent[0]).unwrap().remove(0);
                        let asked = String::from_utf8(asked).unwrap();
                        let file = pool.files().find(|f| match number {
                            3 => f.name() == asked,
                            _ => f.services().any(|s| s.full_name() == asked),
                        });
                        let mut out = Vec::new();
                        match file {
                            Some(file) => {
                                let mut inner = Vec::new();
                                prost_reflect::prost::encoding::bytes::encode(
                                    1,
                                    &file.file_descriptor_proto().encode_to_vec(),
                                    &mut inner,
                                );
                                prost_reflect::prost::encoding::bytes::encode(4, &inner, &mut out);
                            }
                            None => {
                                let mut inner = Vec::new();
                                prost_reflect::prost::encoding::string::encode(
                                    2,
                                    &format!("{asked} not found"),
                                    &mut inner,
                                );
                                prost_reflect::prost::encoding::bytes::encode(7, &inner, &mut out);
                            }
                        }
                        answer(vec![out], 0, "")
                    }
                    _ => answer(Vec::new(), 12, "unknown method"),
                }
            }
        };
        let app = axum::Router::new().fallback(handle);
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("grpc://{addr}")
    }

    fn plan(dir: Option<&Path>, method: &str, messages: &[&str]) -> Plan {
        Plan {
            method: method.to_string(),
            proto: dir.map(|d| d.join("protos/hello.proto")),
            includes: Vec::new(),
            messages: messages.iter().map(|m| m.to_string()).collect(),
            receive: None,
            wait: Duration::from_secs(10),
        }
    }

    #[tokio::test]
    async fn calls_with_a_proto_file() {
        let url = Url::parse(&serve().await).unwrap();
        let dir = proto_dir("client");
        let mut headers = HeaderMap::new();
        headers.insert("x-token", HeaderValue::from_static("t0k"));

        // One message in, one out; metadata goes as headers.
        let say = plan(
            Some(&dir),
            "hello.Greeter/SayHello",
            &[r#"{"name": "Ada", "title": "DR"}"#],
        );
        let response = call(&url, &headers, &say).await.unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.headers["grpc-status"], "0");
        assert_eq!(
            response.body,
            r#"{"message":"Hello Dr Ada","count":0,"seenToken":"t0k"}"#
        );

        // The server streams: a list. `receive` stops it early.
        let mut lots = plan(
            Some(&dir),
            "/hello.Greeter/LotsOfReplies",
            &[r#"{"name": "Ada", "times": 3}"#],
        );
        let response = call(&url, &HeaderMap::new(), &lots).await.unwrap();
        let body: Value = serde_json::from_str(&response.body).unwrap();
        assert_eq!(body.as_array().unwrap().len(), 3);
        assert_eq!(body[2]["count"], 3);
        lots.receive = Some(2);
        let response = call(&url, &HeaderMap::new(), &lots).await.unwrap();
        let body: Value = serde_json::from_str(&response.body).unwrap();
        assert_eq!(body.as_array().unwrap().len(), 2);
        lots.receive = Some(5);
        let err = call(&url, &HeaderMap::new(), &lots).await.unwrap_err();
        assert!(format!("{err:#}").contains("ended after 3 of 5"), "{err:#}");

        // The client streams: several messages, one answer.
        let greetings = plan(
            Some(&dir),
            "hello.Greeter/LotsOfGreetings",
            &[r#"{"name": "Ada"}"#, r#"{"name": "Grace"}"#],
        );
        let response = call(&url, &HeaderMap::new(), &greetings).await.unwrap();
        let body: Value = serde_json::from_str(&response.body).unwrap();
        assert_eq!(body["message"], "Hello Ada and Grace");
        assert_eq!(body["count"], 2);

        // A call that fails is a response too: its status is a header.
        let nobody = plan(
            Some(&dir),
            "hello.Greeter/SayHello",
            &[r#"{"name": "nobody"}"#],
        );
        let response = call(&url, &HeaderMap::new(), &nobody).await.unwrap();
        assert_eq!(response.headers["grpc-status"], "5");
        assert_eq!(response.body, "null");
        assert_eq!(
            failure(&response.headers).as_deref(),
            Some("NOT_FOUND (5): no such person: nobody")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn asks_the_server_when_there_is_no_proto_file() {
        let url = Url::parse(&serve().await).unwrap();
        let say = plan(None, "hello.Greeter/SayHello", &[r#"{"name": "Ada"}"#]);
        let response = call(&url, &HeaderMap::new(), &say).await.unwrap();
        assert!(response.body.contains("Hello Ada"), "{}", response.body);
        let err = call(
            &url,
            &HeaderMap::new(),
            &plan(None, "hello.Nope/SayHello", &["{}"]),
        )
        .await
        .unwrap_err();
        assert!(
            format!("{err:#}").contains("hello.Nope not found"),
            "{err:#}"
        );
    }

    #[tokio::test]
    async fn says_what_went_wrong() {
        let url = Url::parse(&serve().await).unwrap();
        let dir = proto_dir("wrong");
        let wrong = |method: &str, messages: &[&str]| {
            let plan = plan(Some(&dir), method, messages);
            let url = url.clone();
            async move {
                let err = call(&url, &HeaderMap::new(), &plan).await.unwrap_err();
                format!("{err:#}")
            }
        };
        let err = wrong("hello.Greeter/SayHello", &[r#"{"nme": "Ada"}"#]).await;
        assert!(
            err.contains("message 1 doesn't fit hello.HelloRequest") && err.contains("nme"),
            "{err}"
        );
        let err = wrong("hello.Greeter/Wave", &["{}"]).await;
        assert!(
            err.contains("has no method Wave (it has: SayHello, LotsOfReplies, LotsOfGreetings)"),
            "{err}"
        );
        let err = wrong("hello.Greeting/SayHello", &["{}"]).await;
        assert!(err.contains("(there is: hello.Greeter)"), "{err}");
        let err = wrong("SayHello", &["{}"]).await;
        assert!(err.contains("isn't a method"), "{err}");
        let err = wrong("hello.Greeter/SayHello", &["{}", "{}"]).await;
        assert!(err.contains("takes one message, not 2"), "{err}");

        // A .proto file with a mistake, and one that isn't there.
        std::fs::write(
            dir.join("protos/bad.proto"),
            "syntax = \"proto3\";\nmessage {",
        )
        .unwrap();
        let mut bad = plan(Some(&dir), "a.B/C", &["{}"]);
        bad.proto = Some(dir.join("protos/bad.proto"));
        let err = format!(
            "{:#}",
            call(&url, &HeaderMap::new(), &bad).await.unwrap_err()
        );
        assert!(
            err.contains("could not read") && err.contains("bad.proto"),
            "{err}"
        );
        bad.proto = Some(dir.join("protos/gone.proto"));
        let err = format!(
            "{:#}",
            call(&url, &HeaderMap::new(), &bad).await.unwrap_err()
        );
        assert!(err.contains("there is no .proto file"), "{err}");

        // Nobody listening, and a server that isn't gRPC.
        let closed = Url::parse("grpc://127.0.0.1:1").unwrap();
        let say = plan(Some(&dir), "hello.Greeter/SayHello", &["{}"]);
        let err = format!(
            "{:#}",
            call(&closed, &HeaderMap::new(), &say).await.unwrap_err()
        );
        assert!(err.contains("could not reach grpc://127.0.0.1:1"), "{err}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn not_a_grpc_server() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = axum::Router::new().fallback(|| async { "hello" });
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let dir = proto_dir("nogrpc");
        let say = plan(Some(&dir), "hello.Greeter/SayHello", &["{}"]);
        let url = Url::parse(&format!("grpc://{addr}")).unwrap();
        let err = format!(
            "{:#}",
            call(&url, &HeaderMap::new(), &say).await.unwrap_err()
        );
        assert!(
            err.contains("answered HTTP 200 without a gRPC response"),
            "{err}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn imports_from_a_folder_further_up() {
        let dir = std::env::temp_dir().join(format!("hermetic-grpc-up-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("protos/shop/orders")).unwrap();
        std::fs::create_dir_all(dir.join("protos/shop/types")).unwrap();
        std::fs::write(
            dir.join("protos/shop/orders/orders.proto"),
            "syntax = \"proto3\";\npackage shop.orders;\nimport \"shop/types/money.proto\";\nimport \"google/protobuf/timestamp.proto\";\nmessage Order { shop.types.Money total = 1; google.protobuf.Timestamp at = 2; }\nservice Orders { rpc Get (Order) returns (Order); }\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("protos/shop/types/money.proto"),
            "syntax = \"proto3\";\npackage shop.types;\nmessage Money { int64 pence = 1; }\n",
        )
        .unwrap();
        let proto = dir.join("protos/shop/orders/orders.proto");
        let pool = from_proto(&proto, std::slice::from_ref(&dir)).unwrap();
        let method = find_method(&pool, "shop.orders.Orders", "Get").unwrap();
        // The message as JSON, protobuf's way: a 64-bit number is text,
        // a timestamp is text, and a field that is 0 is still shown.
        let mut json = serde_json::Deserializer::from_str(
            r#"{"total": {"pence": "9007199254740993"}, "at": "2027-01-02T10:00:00Z"}"#,
        );
        let order = DynamicMessage::deserialize(method.input(), &mut json).unwrap();
        assert_eq!(
            to_json(&order).unwrap().to_string(),
            r#"{"total":{"pence":"9007199254740993"},"at":"2027-01-02T10:00:00Z"}"#
        );
        // An import that is nowhere: the error names it.
        std::fs::remove_file(dir.join("protos/shop/types/money.proto")).unwrap();
        std::fs::write(&proto, std::fs::read_to_string(&proto).unwrap() + "\n").unwrap();
        // (A new key: the file's time may not have moved on.)
        let err = from_proto(&proto, &[dir.join("protos")]).unwrap_err();
        assert!(
            format!("{err:#}").contains("shop/types/money.proto"),
            "{err:#}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn addresses_and_methods() {
        assert_eq!(address("localhost:50051"), "grpc://localhost:50051");
        assert_eq!(address("https://api.test"), "grpcs://api.test");
        assert_eq!(address("http://api.test:8080"), "grpc://api.test:8080");
        assert_eq!(address("grpcs://api.test"), "grpcs://api.test");
        assert!(is_grpc("grpc://x") && is_grpc("GRPCS://x") && !is_grpc("http://x"));
        assert_eq!(split_method("/a.B/C").unwrap(), ("a.B", "C"));
        assert_eq!(split_method("a.B/C").unwrap(), ("a.B", "C"));
        assert!(split_method("a.B").is_err());
        let url = call_url("api.test:9000", "/a.B/C").unwrap();
        assert_eq!(url.as_str(), "grpc://api.test:9000/a.B/C");
        assert_eq!(
            http_url(&url, url.path()).unwrap().as_str(),
            "http://api.test:9000/a.B/C"
        );
        assert!(call_url("ws://api.test", "a.B/C").is_err());
    }
}
