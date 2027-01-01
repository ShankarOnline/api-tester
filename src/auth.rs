//! Auth that takes more than a header: HTTP Digest (answering the server's
//! challenge), OAuth 2 (fetching a token first: client credentials,
//! password, and authorization code with PKCE, signing in in the browser)
//! and AWS Signature Version 4 (signing the request).
//!
//! Bearer, Basic and API keys are plain headers or query parameters, set
//! where a test is loaded. These three are done as the request is sent:
//! [`before_send`] fetches an OAuth 2 token or signs for AWS, and
//! [`digest_answer`] answers a Digest challenge. Field names follow
//! Bruno's `auth:digest`, `auth:oauth2` and `auth:awsv4` blocks.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use hmac::{Hmac, KeyInit, Mac};
use md5::Md5;
use reqwest::Client;
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderName, HeaderValue};
use sha2::{Digest, Sha256};

use crate::runner::Prepared;

#[derive(Debug, Clone, PartialEq)]
pub enum Auth {
    Digest { username: String, password: String },
    OAuth2(Box<OAuth2>),
    AwsV4(AwsV4),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct OAuth2 {
    /// client_credentials, password or authorization_code.
    pub grant_type: String,
    /// authorization_code: where the browser signs in.
    pub authorization_url: String,
    /// authorization_code: where the browser comes back to, on this
    /// machine (`http://127.0.0.1:PORT/...`); Hermetic listens there.
    pub callback_url: String,
    /// authorization_code: a fixed state; a random one if empty.
    pub state: String,
    /// authorization_code: "true" to use PKCE (S256).
    pub pkce: String,
    pub access_token_url: String,
    pub client_id: String,
    pub client_secret: String,
    pub username: String,
    pub password: String,
    pub scope: String,
    /// "body" (the default) or "basic_auth_header": how the client id
    /// and secret reach the token URL.
    pub credentials_placement: String,
    /// "header" (the default) or "url": where the token goes.
    pub token_placement: String,
    /// Before the token in the header; "Bearer" if empty.
    pub token_header_prefix: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct AwsV4 {
    pub access_key_id: String,
    pub secret_access_key: String,
    pub session_token: String,
    pub service: String,
    pub region: String,
}

impl Auth {
    /// Reads Bruno's `auth:MODE` fields. None for a mode this module
    /// doesn't do.
    pub fn from_fields(mode: &str, get: impl Fn(&str) -> String) -> Option<Auth> {
        Some(match mode {
            "digest" => Auth::Digest {
                username: get("username"),
                password: get("password"),
            },
            "oauth2" => Auth::OAuth2(Box::new(OAuth2 {
                grant_type: get("grant_type"),
                authorization_url: get("authorization_url"),
                callback_url: get("callback_url"),
                state: get("state"),
                pkce: get("pkce"),
                access_token_url: get("access_token_url"),
                client_id: get("client_id"),
                client_secret: get("client_secret"),
                username: get("username"),
                password: get("password"),
                scope: get("scope"),
                credentials_placement: get("credentials_placement"),
                token_placement: get("token_placement"),
                token_header_prefix: get("token_header_prefix"),
            })),
            "awsv4" => Auth::AwsV4(AwsV4 {
                access_key_id: get("accessKeyId"),
                secret_access_key: get("secretAccessKey"),
                session_token: get("sessionToken"),
                service: get("service"),
                region: get("region"),
            }),
            _ => return None,
        })
    }

    /// Every text field, for filling in `{{placeholders}}`.
    pub fn texts_mut(&mut self) -> Vec<&mut String> {
        match self {
            Auth::Digest { username, password } => vec![username, password],
            Auth::OAuth2(o) => vec![
                &mut o.grant_type,
                &mut o.authorization_url,
                &mut o.callback_url,
                &mut o.state,
                &mut o.pkce,
                &mut o.credentials_placement,
                &mut o.token_placement,
                &mut o.access_token_url,
                &mut o.client_id,
                &mut o.client_secret,
                &mut o.username,
                &mut o.password,
                &mut o.scope,
                &mut o.token_header_prefix,
            ],
            Auth::AwsV4(a) => vec![
                &mut a.access_key_id,
                &mut a.secret_access_key,
                &mut a.session_token,
                &mut a.service,
                &mut a.region,
            ],
        }
    }
}

/// Gets the request ready for its auth: an OAuth 2 token added, or an AWS
/// signature. Digest waits for the server's challenge.
pub async fn before_send(
    client: &Client,
    auth: Option<&Auth>,
    prepared: &mut Prepared,
) -> Result<()> {
    match auth {
        Some(Auth::OAuth2(o)) => {
            // A cassette playing answers without a server: no token needed.
            let token = if crate::cassette::playing() {
                "(cassette)".to_string()
            } else {
                token(client, o).await?
            };
            if o.token_placement == "url" {
                prepared
                    .url
                    .query_pairs_mut()
                    .append_pair("access_token", &token);
            } else {
                let prefix = if o.token_header_prefix.is_empty() {
                    "Bearer"
                } else {
                    o.token_header_prefix.as_str()
                };
                prepared.headers.insert(
                    AUTHORIZATION,
                    HeaderValue::try_from(format!("{prefix} {token}"))?,
                );
            }
        }
        Some(Auth::AwsV4(aws)) => sign_aws(aws, prepared, &amz_now())?,
        Some(Auth::Digest { .. }) | None => {}
    }
    Ok(())
}

// ---------------------------------------------------------------- OAuth 2

/// Tokens already fetched, so a run asks once: by what was asked for.
/// A token, and when it runs out (if the server said).
type Cached = (String, Option<Instant>);

static TOKENS: LazyLock<Mutex<HashMap<String, Cached>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

async fn token(client: &Client, o: &OAuth2) -> Result<String> {
    let grant = if o.grant_type.is_empty() {
        "client_credentials"
    } else {
        o.grant_type.as_str()
    };
    if !matches!(
        grant,
        "client_credentials" | "password" | "authorization_code"
    ) {
        anyhow::bail!(
            "oauth2: the {grant} grant isn't supported: use authorization_code, client_credentials or password"
        );
    }
    if o.access_token_url.is_empty() {
        anyhow::bail!("oauth2: no access_token_url");
    }
    // Secrets count too (hashed): a changed secret must fetch a new token.
    let secrets = sha256_hex(&format!("{}\n{}", o.client_secret, o.password));
    let key = format!(
        "{}\n{grant}\n{}\n{}\n{}\n{}\n{secrets}",
        o.access_token_url, o.authorization_url, o.client_id, o.username, o.scope
    );
    if let Some((token, until)) = TOKENS.lock().expect("token cache").get(&key)
        && until.is_none_or(|u| Instant::now() < u)
    {
        return Ok(token.clone());
    }
    let answer = if grant == "authorization_code" {
        signed_in(client, o, &key).await?
    } else {
        let mut form = vec![("grant_type", grant.to_string())];
        if grant == "password" {
            form.push(("username", o.username.clone()));
            form.push(("password", o.password.clone()));
        }
        if !o.scope.is_empty() {
            form.push(("scope", o.scope.clone()));
        }
        post_token(client, o, form).await?
    };
    let token = answer.access_token.clone();
    // A little early, so a token doesn't run out mid-request.
    let until = answer
        .expires_at
        .map(|at| Instant::now() + Duration::from_secs(at.saturating_sub(unix_now() + 10)));
    TOKENS
        .lock()
        .expect("token cache")
        .insert(key, (token.clone(), until));
    Ok(token)
}

/// What a token URL answered.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Answer {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    /// Seconds since 1970 when it runs out, if the server said.
    #[serde(default)]
    expires_at: Option<u64>,
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The service and region in an AWS host name, like
/// `abc.execute-api.eu-west-2.amazonaws.com` or `s3.amazonaws.com` (whose
/// region is us-east-1).
fn aws_host(host: &str) -> Option<(String, String)> {
    let host = host.to_ascii_lowercase();
    let labels: Vec<&str> = host.strip_suffix(".amazonaws.com")?.split('.').collect();
    let last = *labels.last()?;
    // A region looks like eu-west-2 or us-gov-east-1.
    let is_region = last.ends_with(|c: char| c.is_ascii_digit())
        && last.matches('-').count() >= 2
        && last.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if is_region {
        let service = labels.len().checked_sub(2).map(|i| labels[i])?;
        Some((service.to_string(), last.to_string()))
    } else {
        Some((last.to_string(), "us-east-1".to_string()))
    }
}

/// Forgets the tokens fetched in this process (saved ones stay).
pub fn forget_tokens() {
    TOKENS.lock().expect("token cache").clear();
}

/// Asks the token URL, with the client's id and secret as `o` says.
async fn post_token(client: &Client, o: &OAuth2, mut form: Vec<(&str, String)>) -> Result<Answer> {
    let mut request = client.post(&o.access_token_url);
    if o.credentials_placement == "basic_auth_header" {
        request = request.basic_auth(&o.client_id, Some(&o.client_secret));
    } else {
        form.push(("client_id", o.client_id.clone()));
        if !o.client_secret.is_empty() {
            form.push(("client_secret", o.client_secret.clone()));
        }
    }
    // Built here, so the serializer (not Send) is gone before the await.
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(&form)
        .finish();
    let response = request
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("Accept", "application/json")
        .body(body)
        .send()
        .await
        .with_context(|| format!("oauth2: the token request to {} failed", o.access_token_url))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        let text: String = text.chars().take(200).collect();
        anyhow::bail!(
            "oauth2: the token request to {} got {}: {text}",
            o.access_token_url,
            status.as_u16()
        );
    }
    let json: serde_json::Value = serde_json::from_str(&text)
        .with_context(|| format!("oauth2: {} didn't answer with JSON", o.access_token_url))?;
    let access_token = json["access_token"]
        .as_str()
        .with_context(|| format!("oauth2: {} gave no access_token", o.access_token_url))?
        .to_string();
    Ok(Answer {
        access_token,
        refresh_token: json["refresh_token"].as_str().map(str::to_string),
        expires_at: json["expires_in"].as_u64().map(|s| unix_now() + s),
    })
}

// -------------------------------------------- OAuth 2: signing in (browser)

/// The authorization code grant: a token saved from an earlier run, or
/// refreshed, or else signing in in the browser. Tokens from it are kept
/// in [`token_file`] (the user's cache folder, never the collection), so a
/// run doesn't ask to sign in each time.
async fn signed_in(client: &Client, o: &OAuth2, key: &str) -> Result<Answer> {
    let id = sha256_hex(key);
    let saved = saved_tokens().remove(&id);
    if let Some(s) = &saved
        && s.expires_at.is_none_or(|at| unix_now() + 10 < at)
    {
        return Ok(s.clone());
    }
    if let Some(refresh) = saved.and_then(|s| s.refresh_token) {
        let form = vec![
            ("grant_type", "refresh_token".to_string()),
            ("refresh_token", refresh.clone()),
        ];
        if let Ok(mut answer) = post_token(client, o, form).await {
            // A server may keep the same refresh token.
            answer.refresh_token = answer.refresh_token.or(Some(refresh));
            save_token(&id, &answer);
            return Ok(answer);
        }
    }
    let answer = sign_in(client, o).await?;
    save_token(&id, &answer);
    Ok(answer)
}

/// Opens the browser at the sign-in page, waits for it to come back to the
/// callback URL, and trades the code for a token.
async fn sign_in(client: &Client, o: &OAuth2) -> Result<Answer> {
    let opener = *OPEN_BROWSER.lock().expect("browser");
    if opener.is_none() && std::env::var_os("CI").is_some() {
        anyhow::bail!(
            "oauth2: the authorization_code grant signs in in a browser, which CI doesn't have: use client_credentials or password there"
        );
    }
    if o.authorization_url.is_empty() {
        anyhow::bail!("oauth2: no authorization_url to sign in at");
    }
    let callback = url::Url::parse(&o.callback_url).with_context(|| {
        format!(
            "oauth2: callback_url {:?} isn't a URL (use one on this machine, like http://127.0.0.1:7777/callback)",
            o.callback_url
        )
    })?;
    let local = matches!(
        callback.host_str(),
        Some("localhost" | "127.0.0.1" | "[::1]")
    );
    if callback.scheme() != "http" || !local {
        anyhow::bail!(
            "oauth2: callback_url must be on this machine, like http://127.0.0.1:7777/callback, for Hermetic to catch the sign-in (got {})",
            o.callback_url
        );
    }
    let port = callback.port_or_known_default().unwrap_or(80);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .with_context(|| format!("oauth2: couldn't listen on port {port} for the sign-in"))?;
    let state = if o.state.is_empty() {
        hex::encode(rand::random::<[u8; 16]>())
    } else {
        o.state.clone()
    };
    let verifier = pkce_verifier();
    let pkce = o.pkce == "true";
    let mut at = url::Url::parse(&o.authorization_url).with_context(|| {
        format!(
            "oauth2: authorization_url {:?} isn't a URL",
            o.authorization_url
        )
    })?;
    {
        let mut q = at.query_pairs_mut();
        q.append_pair("response_type", "code")
            .append_pair("client_id", &o.client_id)
            .append_pair("redirect_uri", &o.callback_url)
            .append_pair("state", &state);
        if !o.scope.is_empty() {
            q.append_pair("scope", &o.scope);
        }
        if pkce {
            q.append_pair("code_challenge", &pkce_challenge(&verifier))
                .append_pair("code_challenge_method", "S256");
        }
    }
    eprintln!("oauth2: sign in in the browser (if it doesn't open, go to {at})");
    if let Err(e) = opener.unwrap_or(open_browser)(at.as_str()) {
        eprintln!("oauth2: couldn't open the browser: {e}");
    }
    let params = tokio::time::timeout(
        Duration::from_secs(300),
        wait_for_callback(&listener, callback.path()),
    )
    .await
    .context("oauth2: no sign-in after 5 minutes")??;
    let get = |k: &str| params.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    if let Some(error) = get("error") {
        let why = get("error_description").unwrap_or_default();
        anyhow::bail!("oauth2: signing in failed: {error} {why}");
    }
    if get("state").as_deref() != Some(state.as_str()) {
        anyhow::bail!("oauth2: the sign-in came back with the wrong state: try again");
    }
    let code = get("code").context("oauth2: the sign-in came back with no code")?;
    let mut form = vec![
        ("grant_type", "authorization_code".to_string()),
        ("code", code),
        ("redirect_uri", o.callback_url.clone()),
    ];
    if pkce {
        form.push(("code_verifier", verifier));
    }
    post_token(client, o, form).await
}

/// Answers requests on the callback port until one comes to `path`, and
/// gives its query.
async fn wait_for_callback(
    listener: &tokio::net::TcpListener,
    path: &str,
) -> Result<Vec<(String, String)>> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    loop {
        let (mut stream, _) = listener.accept().await?;
        let mut head = Vec::new();
        let mut buf = [0u8; 2048];
        while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < 16 * 1024 {
            let n = stream.read(&mut buf).await.unwrap_or(0);
            if n == 0 {
                break;
            }
            head.extend_from_slice(&buf[..n]);
        }
        let head = String::from_utf8_lossy(&head);
        let target = head.split_whitespace().nth(1).unwrap_or("/");
        let Ok(url) = url::Url::parse(&format!("http://localhost{target}")) else {
            continue;
        };
        if url.path() != path {
            let _ = stream
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                )
                .await;
            continue;
        }
        let params: Vec<(String, String)> = url
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        let ok = params.iter().any(|(k, _)| k == "code");
        let page = format!(
            "<!doctype html><meta charset=utf-8><title>Hermetic</title><body style=\"font:16px system-ui;margin:3em\"><h1>{}</h1><p>You can close this tab and go back to Hermetic.</p>",
            if ok {
                "Signed in"
            } else {
                "Signing in didn't work"
            }
        );
        let _ = stream
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{page}",
                    page.len()
                )
                .as_bytes(),
            )
            .await;
        return Ok(params);
    }
}

/// A PKCE code verifier: 43 characters, from RFC 7636's alphabet.
fn pkce_verifier() -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

/// The S256 challenge for a verifier.
fn pkce_challenge(verifier: &str) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

type Opener = fn(&str) -> std::io::Result<()>;

/// Set by tests, which answer the sign-in themselves; otherwise the
/// browser opens.
pub(crate) static OPEN_BROWSER: Mutex<Option<Opener>> = Mutex::new(None);

fn open_browser(url: &str) -> std::io::Result<()> {
    let mut command = if cfg!(windows) {
        let mut c = std::process::Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else {
        std::process::Command::new("xdg-open")
    };
    command
        .arg(url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
}

/// Where signed-in tokens are kept: the user's cache folder
/// (`~/.cache/hermetic/oauth2-tokens.json` on Linux, the Caches folder on
/// macOS, `%LOCALAPPDATA%\hermetic` on Windows). Delete it to sign out.
pub fn token_file() -> Option<std::path::PathBuf> {
    if let Some(p) = TOKEN_FILE.lock().expect("token file").clone() {
        return Some(p);
    }
    let home = || std::env::var_os("HOME").map(std::path::PathBuf::from);
    let dir = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home().map(|h| h.join("Library/Caches"))
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| home().map(|h| h.join(".cache")))
    };
    dir.map(|d| d.join("hermetic").join("oauth2-tokens.json"))
}

/// Set by tests, to keep out of the real cache folder.
pub(crate) static TOKEN_FILE: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);

fn saved_tokens() -> HashMap<String, Answer> {
    token_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Keeps a token for later runs: readable by this user only.
fn save_token(id: &str, answer: &Answer) {
    let Some(path) = token_file() else { return };
    let mut all = saved_tokens();
    all.insert(id.to_string(), answer.clone());
    let Some(dir) = path.parent() else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let tmp = path.with_extension("json.tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(&tmp).and_then(|mut f| {
        use std::io::Write;
        f.write_all(
            serde_json::to_string_pretty(&all)
                .unwrap_or_default()
                .as_bytes(),
        )
    });
    if written.is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

// ---------------------------------------------------------------- Digest

/// The Authorization header that answers a Digest challenge
/// (`WWW-Authenticate: Digest realm=..., nonce=..., qop=auth`), per RFC
/// 7616 (MD5 and SHA-256, and their -sess forms).
pub fn digest_answer(
    username: &str,
    password: &str,
    challenge: &str,
    method: &str,
    uri: &str,
    cnonce: &str,
) -> Option<String> {
    let rest = challenge.trim().strip_prefix("Digest")?.trim();
    let params = parse_challenge(rest);
    let get = |k: &str| {
        params
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(k))
            .map(|(_, v)| v.as_str())
    };
    let realm = get("realm")?;
    let nonce = get("nonce")?;
    let algorithm = get("algorithm").unwrap_or("MD5");
    let (hash, sess): (fn(&str) -> String, bool) = match algorithm.to_ascii_uppercase().as_str() {
        "MD5" => (md5_hex, false),
        "MD5-SESS" => (md5_hex, true),
        "SHA-256" => (sha256_hex, false),
        "SHA-256-SESS" => (sha256_hex, true),
        _ => return None,
    };
    let qop = get("qop").map(|q| {
        // The server may offer several; auth is the one Hermetic does.
        if q.split(',').any(|o| o.trim() == "auth") {
            "auth"
        } else {
            ""
        }
    });
    let nc = "00000001";
    let mut ha1 = hash(&format!("{username}:{realm}:{password}"));
    if sess {
        ha1 = hash(&format!("{ha1}:{nonce}:{cnonce}"));
    }
    let ha2 = hash(&format!("{method}:{uri}"));
    let response = match qop {
        Some("auth") => hash(&format!("{ha1}:{nonce}:{nc}:{cnonce}:auth:{ha2}")),
        _ => hash(&format!("{ha1}:{nonce}:{ha2}")),
    };
    let mut header = format!(
        "Digest username=\"{username}\", realm=\"{realm}\", nonce=\"{nonce}\", uri=\"{uri}\", algorithm={algorithm}, response=\"{response}\""
    );
    if qop == Some("auth") {
        header.push_str(&format!(", qop=auth, nc={nc}, cnonce=\"{cnonce}\""));
    }
    if let Some(opaque) = get("opaque") {
        header.push_str(&format!(", opaque=\"{opaque}\""));
    }
    Some(header)
}

/// `realm="a b", nonce="x", qop="auth,auth-int"` as pairs.
fn parse_challenge(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        rest = rest.trim_start_matches([',', ' ']);
        let Some(eq) = rest.find('=') else { break };
        let name = rest[..eq].trim().to_string();
        rest = &rest[eq + 1..];
        let value;
        if let Some(quoted) = rest.strip_prefix('"') {
            let end = quoted.find('"').unwrap_or(quoted.len());
            value = quoted[..end].to_string();
            rest = quoted.get(end + 1..).unwrap_or("");
        } else {
            let end = rest.find(',').unwrap_or(rest.len());
            value = rest[..end].trim().to_string();
            rest = &rest[end..];
        }
        out.push((name, value));
    }
    out
}

fn md5_hex(text: &str) -> String {
    hex::encode(Md5::digest(text.as_bytes()))
}

fn sha256_hex(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// A fresh client nonce.
pub fn cnonce() -> String {
    hex::encode(rand::random::<[u8; 8]>())
}

// ---------------------------------------------------------------- AWS

/// Now, as AWS writes it: `20150830T123600Z`.
fn amz_now() -> String {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    crate::dynamic::iso_utc(ms).replace(['-', ':'], "")
}

/// AWS's URI encoding: everything but unreserved characters, and `/` too
/// unless it separates a path.
fn aws_encode(text: &str, path: bool) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b'/' if path => out.push('/'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn hmac(key: &[u8], data: &str) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes any key");
    mac.update(data.as_bytes());
    mac.finalize().into_bytes().to_vec()
}

/// Signs the request with AWS Signature Version 4, at `amz_date`.
fn sign_aws(aws: &AwsV4, prepared: &mut Prepared, amz_date: &str) -> Result<()> {
    if aws.access_key_id.is_empty() || aws.secret_access_key.is_empty() {
        anyhow::bail!("awsv4: accessKeyId and secretAccessKey are needed");
    }
    // Left out, the service and region are the host's, when it is AWS's.
    let from_host = aws_host(prepared.url.host_str().unwrap_or_default());
    let pick = |given: &str, found: Option<&String>| match (given.is_empty(), found) {
        (false, _) => Some(given.to_string()),
        (true, found) => found.cloned(),
    };
    let (Some(service), Some(region)) = (
        pick(&aws.service, from_host.as_ref().map(|(s, _)| s)),
        pick(&aws.region, from_host.as_ref().map(|(_, r)| r)),
    ) else {
        anyhow::bail!(
            "awsv4: region and service are needed (they can only be left out for an amazonaws.com host)"
        );
    };
    let aws = &AwsV4 {
        service,
        region,
        ..aws.clone()
    };
    let date = &amz_date[..8];
    let body = prepared.body.as_deref().unwrap_or_default();
    let payload = hex::encode(Sha256::digest(body));
    let host = match prepared.url.port() {
        Some(port) => format!("{}:{port}", prepared.url.host_str().unwrap_or("")),
        None => prepared.url.host_str().unwrap_or("").to_string(),
    };
    let headers = &mut prepared.headers;
    let set = |headers: &mut HeaderMap, name: &'static str, value: &str| -> Result<()> {
        headers.insert(HeaderName::from_static(name), HeaderValue::try_from(value)?);
        Ok(())
    };
    set(headers, "x-amz-date", amz_date)?;
    if !aws.session_token.is_empty() {
        set(headers, "x-amz-security-token", &aws.session_token)?;
    }
    let s3 = aws.service == "s3";
    if s3 {
        set(headers, "x-amz-content-sha256", &payload)?;
    }
    // Headers that are signed: host, and every x-amz-* and content-type.
    let mut signed: Vec<(String, String)> = vec![("host".into(), host)];
    for (name, value) in headers.iter() {
        let name = name.as_str().to_ascii_lowercase();
        if name.starts_with("x-amz-") || name == "content-type" {
            let value = value.to_str().unwrap_or("");
            let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
            signed.push((name, value));
        }
    }
    signed.sort();
    let canonical_headers: String = signed.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
    let signed_names = signed
        .iter()
        .map(|(k, _)| k.as_str())
        .collect::<Vec<_>>()
        .join(";");

    // The path as sent is encoded once; AWS wants each part encoded again,
    // except for S3.
    let path = prepared.url.path();
    let path = if path.is_empty() { "/" } else { path };
    let canonical_uri = if s3 {
        path.to_string()
    } else {
        aws_encode(path, true)
    };
    let mut query: Vec<(String, String)> = prepared
        .url
        .query_pairs()
        .map(|(k, v)| (aws_encode(&k, false), aws_encode(&v, false)))
        .collect();
    query.sort();
    let canonical_query = query
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");
    let canonical = format!(
        "{}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_names}\n{payload}",
        prepared.method.as_str()
    );
    let scope = format!("{date}/{}/{}/aws4_request", aws.region, aws.service);
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        hex::encode(Sha256::digest(canonical.as_bytes()))
    );
    let k_date = hmac(format!("AWS4{}", aws.secret_access_key).as_bytes(), date);
    let k_region = hmac(&k_date, &aws.region);
    let k_service = hmac(&k_region, &aws.service);
    let k_signing = hmac(&k_service, "aws4_request");
    let signature = hex::encode(hmac(&k_signing, &to_sign));
    let value = format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_names}, Signature={signature}",
        aws.access_key_id
    );
    headers.insert(AUTHORIZATION, HeaderValue::try_from(value)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::Method;
    use url::Url;

    fn prepared(method: Method, url: &str) -> Prepared {
        Prepared {
            method,
            url: Url::parse(url).unwrap(),
            headers: HeaderMap::new(),
            body: None,
            websocket: None,
            grpc: None,
        }
    }

    #[test]
    fn aws_service_and_region_from_the_host() {
        let of = |host: &str| aws_host(host).map(|(s, r)| format!("{s} {r}"));
        assert_eq!(
            of("abc123.execute-api.eu-west-2.amazonaws.com").as_deref(),
            Some("execute-api eu-west-2")
        );
        assert_eq!(
            of("lambda.us-gov-east-1.amazonaws.com").as_deref(),
            Some("lambda us-gov-east-1")
        );
        assert_eq!(of("s3.amazonaws.com").as_deref(), Some("s3 us-east-1"));
        assert_eq!(of("api.example.com"), None);
        assert_eq!(of("eu-west-2.amazonaws.com"), None);
    }

    #[test]
    fn aws_matches_the_test_suite() {
        // AWS's Signature Version 4 test suite, "get-vanilla" and
        // "get-vanilla-query-order-key-case".
        let aws = AwsV4 {
            access_key_id: "AKIDEXAMPLE".into(),
            secret_access_key: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY".into(),
            service: "service".into(),
            region: "us-east-1".into(),
            ..Default::default()
        };
        let mut p = prepared(Method::GET, "https://example.amazonaws.com/");
        sign_aws(&aws, &mut p, "20150830T123600Z").unwrap();
        assert_eq!(
            p.headers["authorization"],
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, SignedHeaders=host;x-amz-date, Signature=5fa00fa31553b73ebf1942676e86291e8372ff2a2260956d9b8aae1d763fbf31"
        );
        assert_eq!(p.headers["x-amz-date"], "20150830T123600Z");
        let mut p = prepared(
            Method::GET,
            "https://example.amazonaws.com/?Param2=value2&Param1=value1",
        );
        sign_aws(&aws, &mut p, "20150830T123600Z").unwrap();
        let auth = p.headers["authorization"].to_str().unwrap();
        assert!(
            auth.ends_with(
                "Signature=b97d918cfa904a5beff61c982a1b6f458b799221646efd99d3219ec94cdf2500"
            ),
            "{auth}"
        );
    }

    #[test]
    fn digest_answers_the_challenge() {
        // RFC 7616 section 3.9.1, with MD5.
        let challenge = r#"Digest realm="http-auth@example.org", qop="auth, auth-int", algorithm=MD5, nonce="7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v", opaque="FQhe/qaU925kfnzjCev0ciny7QMkPqMAFRtzCUYo5tdS""#;
        let header = digest_answer(
            "Mufasa",
            "Circle of Life",
            challenge,
            "GET",
            "/dir/index.html",
            "f2/wE4q74E6zIJEtWaHKaf5wv/H5QzzpXusqGemxURZJ",
        )
        .unwrap();
        assert!(
            header.contains(r#"response="8ca523f5e9506fed4657c9700eebdbec""#),
            "{header}"
        );
        assert!(header.contains("qop=auth, nc=00000001"), "{header}");
        assert!(header.contains(r#"opaque="FQhe/qaU925kfnzjCev0ciny7QMkPqMAFRtzCUYo5tdS""#));
        // The same with SHA-256.
        let sha = challenge.replace("algorithm=MD5", "algorithm=SHA-256");
        let header = digest_answer(
            "Mufasa",
            "Circle of Life",
            &sha,
            "GET",
            "/dir/index.html",
            "f2/wE4q74E6zIJEtWaHKaf5wv/H5QzzpXusqGemxURZJ",
        )
        .unwrap();
        assert!(
            header.contains(
                r#"response="753927fa0e85d155564e2e272a28d1802ca10daf4496794697cf8db5856cb6c1""#
            ),
            "{header}"
        );
        assert!(digest_answer("a", "b", "Basic realm=x", "GET", "/", "c").is_none());
    }

    #[test]
    fn reads_bruno_fields() {
        let fields = |k: &str| match k {
            "accessKeyId" => "AK".to_string(),
            "region" => "eu-west-1".to_string(),
            _ => String::new(),
        };
        let Some(Auth::AwsV4(a)) = Auth::from_fields("awsv4", fields) else {
            panic!()
        };
        assert_eq!(
            (a.access_key_id.as_str(), a.region.as_str()),
            ("AK", "eu-west-1")
        );
        assert!(Auth::from_fields("ntlm", |_| String::new()).is_none());
    }
}
