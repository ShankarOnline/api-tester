//! Auth that takes more than a header: HTTP Digest (answering the server's
//! challenge), OAuth 2 (fetching a token first: client credentials and
//! password grants) and AWS Signature Version 4 (signing the request).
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
    OAuth2(OAuth2),
    AwsV4(AwsV4),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct OAuth2 {
    /// client_credentials or password.
    pub grant_type: String,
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
            "oauth2" => Auth::OAuth2(OAuth2 {
                grant_type: get("grant_type"),
                access_token_url: get("access_token_url"),
                client_id: get("client_id"),
                client_secret: get("client_secret"),
                username: get("username"),
                password: get("password"),
                scope: get("scope"),
                credentials_placement: get("credentials_placement"),
                token_placement: get("token_placement"),
                token_header_prefix: get("token_header_prefix"),
            }),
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
    if !matches!(grant, "client_credentials" | "password") {
        anyhow::bail!(
            "oauth2: the {grant} grant needs a browser, which Hermetic doesn't run yet: use client_credentials or password"
        );
    }
    if o.access_token_url.is_empty() {
        anyhow::bail!("oauth2: no access_token_url");
    }
    // Secrets count too (hashed): a changed secret must fetch a new token.
    let secrets = sha256_hex(&format!("{}\n{}", o.client_secret, o.password));
    let key = format!(
        "{}\n{grant}\n{}\n{}\n{}\n{secrets}",
        o.access_token_url, o.client_id, o.username, o.scope
    );
    if let Some((token, until)) = TOKENS.lock().expect("token cache").get(&key)
        && until.is_none_or(|u| Instant::now() < u)
    {
        return Ok(token.clone());
    }
    let mut form: Vec<(&str, &str)> = vec![("grant_type", grant)];
    if grant == "password" {
        form.push(("username", &o.username));
        form.push(("password", &o.password));
    }
    if !o.scope.is_empty() {
        form.push(("scope", &o.scope));
    }
    let mut request = client.post(&o.access_token_url);
    if o.credentials_placement == "basic_auth_header" {
        request = request.basic_auth(&o.client_id, Some(&o.client_secret));
    } else {
        form.push(("client_id", &o.client_id));
        if !o.client_secret.is_empty() {
            form.push(("client_secret", &o.client_secret));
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
    let token = json["access_token"]
        .as_str()
        .with_context(|| format!("oauth2: {} gave no access_token", o.access_token_url))?
        .to_string();
    // A little early, so a token doesn't run out mid-request.
    let until = json["expires_in"]
        .as_u64()
        .map(|s| Instant::now() + Duration::from_secs(s.saturating_sub(10)));
    TOKENS
        .lock()
        .expect("token cache")
        .insert(key, (token.clone(), until));
    Ok(token)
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
    if aws.region.is_empty() || aws.service.is_empty() {
        anyhow::bail!("awsv4: region and service are needed");
    }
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
        }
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
