//! Recorded webhooks ("fixtures"): one request per TOML file. `catch --record`
//! saves them; `replay` and a test's `replay = "..."` send them again, so a
//! webhook handler can be tested offline with real payloads.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Method, RequestBuilder};
use serde::{Deserialize, Serialize};

use crate::catcher::Captured;
use crate::signature::{self, Scheme};

/// Headers about one connection rather than the webhook. They are recorded
/// (so the file shows what arrived) but not sent again: the HTTP client sets
/// its own.
const NOT_REPLAYED: &[&str] = &[
    "host",
    "content-length",
    "connection",
    "keep-alive",
    "transfer-encoding",
    "te",
    "trailer",
    "upgrade",
    "expect",
    "proxy-connection",
];

const HEADER_COMMENT: &str = "\
# A webhook recorded by `api-tester catch --record`.
# Send it again with `api-tester replay FILE --to URL`, or `replay = \"FILE\"`
# in a test. `body` is exactly what arrived: signatures are computed over it.

";

/// One recorded request. Field order matters: TOML wants plain values
/// before tables, so `headers` comes last.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fixture {
    pub method: String,
    /// Path and query it was sent to, like "/hooks/stripe?attempt=1".
    pub path: String,
    /// The body exactly as received, when it is text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    body: Option<String>,
    /// The body as base64, when it is not text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    body_base64: Option<String>,
    /// Repeated headers are joined with ", ", as HTTP allows.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
}

impl Fixture {
    pub fn from_captured(c: &Captured) -> Self {
        let mut headers: BTreeMap<String, String> = BTreeMap::new();
        for (name, value) in &c.headers {
            let value = String::from_utf8_lossy(value.as_bytes());
            headers
                .entry(name.to_string())
                .and_modify(|v| {
                    v.push_str(", ");
                    v.push_str(&value);
                })
                .or_insert_with(|| value.into_owned());
        }
        let mut fixture = Fixture {
            method: c.method.to_string(),
            path: c.uri.to_string(),
            body: None,
            body_base64: None,
            headers,
        };
        fixture.set_body(&c.body);
        fixture
    }

    /// Stores the body as text when it is UTF-8 and comes back from a TOML
    /// file byte for byte; otherwise as base64. Checking by writing and
    /// reading it back is simpler, and surer, than predicting what TOML
    /// keeps (like "\r\n" inside multi-line strings).
    fn set_body(&mut self, bytes: &[u8]) {
        self.body = None;
        self.body_base64 = None;
        if bytes.is_empty() {
            return;
        }
        if let Ok(text) = std::str::from_utf8(bytes) {
            self.body = Some(text.to_string());
            let survives = self
                .to_toml()
                .ok()
                .and_then(|toml| Fixture::parse(&toml).ok())
                .is_some_and(|back| back.body_bytes().is_ok_and(|b| b == bytes));
            if survives {
                return;
            }
            self.body = None;
        }
        self.body_base64 = Some(BASE64.encode(bytes));
    }

    pub fn body_bytes(&self) -> Result<Vec<u8>> {
        match (&self.body, &self.body_base64) {
            (Some(_), Some(_)) => bail!("set `body` or `body_base64`, not both"),
            (Some(text), None) => Ok(text.as_bytes().to_vec()),
            (None, Some(b64)) => BASE64
                .decode(b64.trim())
                .context("body_base64 is not valid base64"),
            (None, None) => Ok(Vec::new()),
        }
    }

    pub fn method(&self) -> Result<Method> {
        Method::from_bytes(self.method.to_uppercase().as_bytes())
            .with_context(|| format!("bad method {:?}", self.method))
    }

    /// The headers to send again, as a HeaderMap.
    pub fn replay_headers(&self) -> Result<HeaderMap> {
        let mut map = HeaderMap::new();
        for (name, value) in &self.headers {
            if NOT_REPLAYED.iter().any(|h| h.eq_ignore_ascii_case(name)) {
                continue;
            }
            let name =
                HeaderName::try_from(name).with_context(|| format!("bad header name {name:?}"))?;
            let value = HeaderValue::try_from(value)
                .with_context(|| format!("bad value for header {name}"))?;
            map.append(name, value);
        }
        Ok(map)
    }

    /// A request that sends this webhook to `url` (its recorded path is not
    /// used: the URL says exactly where it goes). With `sign`, a fresh
    /// signature replaces the recorded one.
    pub fn request(
        &self,
        client: &Client,
        url: &str,
        sign: Option<(Scheme, &str)>,
    ) -> Result<RequestBuilder> {
        let mut headers = self.replay_headers()?;
        let body = self.body_bytes()?;
        if let Some((scheme, secret)) = sign {
            signature::sign_into(&mut headers, scheme, secret, &body)?;
        }
        Ok(client
            .request(self.method()?, url)
            .headers(headers)
            .body(body))
    }

    pub fn parse(text: &str) -> Result<Self> {
        let fixture: Fixture = toml::from_str(text)?;
        fixture.method()?;
        fixture.body_bytes()?;
        fixture.replay_headers()?;
        Ok(fixture)
    }

    pub fn load(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path)
            .with_context(|| format!("could not read {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("invalid fixture {}", path.display()))
    }

    pub fn to_toml(&self) -> Result<String> {
        Ok(format!("{HEADER_COMMENT}{}", toml::to_string(self)?))
    }

    /// Saves it in `dir` as the next free "NNN-method-path.toml", like
    /// "003-post-hooks-stripe.toml", and returns the file's path.
    pub fn save_in(&self, dir: &Path) -> Result<PathBuf> {
        fs::create_dir_all(dir).with_context(|| format!("could not create {}", dir.display()))?;
        let text = self.to_toml()?;
        let mut n = next_number(dir)?;
        loop {
            let path = dir.join(format!("{n:03}-{}.toml", self.slug()));
            // create_new never overwrites: if the name was taken meanwhile
            // (two catchers, one folder), try the next number.
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    file.write_all(text.as_bytes())
                        .with_context(|| format!("could not write {}", path.display()))?;
                    return Ok(path);
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists => n += 1,
                Err(e) => {
                    return Err(e).with_context(|| format!("could not create {}", path.display()));
                }
            }
        }
    }

    /// "POST /hooks/stripe?x=1" -> "post-hooks-stripe".
    fn slug(&self) -> String {
        let path = self.path.split('?').next().unwrap_or("");
        let words: Vec<String> = std::iter::once(self.method.as_str())
            .chain(path.split(|c: char| !c.is_ascii_alphanumeric()))
            .filter(|w| !w.is_empty())
            .map(str::to_ascii_lowercase)
            .collect();
        let mut slug = words.join("-");
        slug.truncate(50);
        slug.trim_end_matches('-').to_string()
    }
}

/// One more than the highest "NNN-" number in `dir`.
fn next_number(dir: &Path) -> Result<u32> {
    let mut highest = 0;
    for entry in fs::read_dir(dir).with_context(|| format!("could not read {}", dir.display()))? {
        let name = entry?.file_name();
        let number = name
            .to_str()
            .and_then(|n| n.split_once('-'))
            .and_then(|(digits, _)| digits.parse::<u32>().ok());
        if let Some(number) = number {
            highest = highest.max(number);
        }
    }
    Ok(highest + 1)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use axum::http::StatusCode;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A new empty folder for one test. (No tempfile crate: a few lines do.)
    pub fn temp_dir() -> PathBuf {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "api-tester-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fixture(body: &[u8]) -> Fixture {
        let mut f = Fixture {
            method: "POST".into(),
            path: "/hooks/stripe?attempt=1".into(),
            body: None,
            body_base64: None,
            headers: BTreeMap::from([("content-type".into(), "application/json".into())]),
        };
        f.set_body(body);
        f
    }

    /// Writes and reads back; the body must come back byte for byte.
    fn round_trip(body: &[u8]) -> Fixture {
        let f = fixture(body);
        let back = Fixture::parse(&f.to_toml().unwrap()).unwrap();
        assert_eq!(back, f);
        assert_eq!(back.body_bytes().unwrap(), body);
        back
    }

    #[test]
    fn text_bodies_stay_readable() {
        let f = round_trip(br#"{"type":"payment.succeeded","note":"it's \"quoted\""}"#);
        assert!(f.body.is_some() && f.body_base64.is_none());
        let f = round_trip(b"line one\nline two\n\n  indented, trailing space \n");
        assert!(f.body.is_some());
    }

    #[test]
    fn awkward_bodies_still_come_back_exactly() {
        // Whether these end up as text or base64 is TOML's business; they
        // must come back exactly either way.
        round_trip(b"windows\r\nline endings\r\n");
        round_trip(b"tab\there, nul\0, bell\x07");
        round_trip(b"\"\"\"triple quotes\"\"\" and '''these'''");
        round_trip(b"");
    }

    #[test]
    fn binary_bodies_use_base64() {
        let f = round_trip(&[0xff, 0xfe, 0x00, 0x80]);
        assert_eq!(f.body_base64.as_deref(), Some("//4AgA=="));
    }

    #[test]
    fn rejects_both_bodies_and_bad_base64() {
        let both = "method = \"POST\"\npath = \"/\"\nbody = \"a\"\nbody_base64 = \"YQ==\"";
        assert!(format!("{:#}", Fixture::parse(both).unwrap_err()).contains("not both"));
        let bad = "method = \"POST\"\npath = \"/\"\nbody_base64 = \"***\"";
        assert!(format!("{:#}", Fixture::parse(bad).unwrap_err()).contains("base64"));
    }

    #[test]
    fn connection_headers_are_not_replayed() {
        let mut f = fixture(b"{}");
        f.headers.insert("Host".into(), "127.0.0.1:7878".into());
        f.headers.insert("content-length".into(), "2".into());
        f.headers
            .insert("stripe-signature".into(), "t=1,v1=abc".into());
        let sent = f.replay_headers().unwrap();
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert_eq!(sent["stripe-signature"], "t=1,v1=abc");
    }

    #[test]
    fn slugs() {
        let mut f = fixture(b"");
        assert_eq!(f.slug(), "post-hooks-stripe");
        f.path = "/".into();
        assert_eq!(f.slug(), "post");
        f.path = format!("/{}", "very-long-".repeat(10));
        assert!(
            f.slug().len() <= 50 && !f.slug().ends_with('-'),
            "{}",
            f.slug()
        );
    }

    #[test]
    fn saves_numbered_files_without_overwriting() {
        let dir = temp_dir();
        fs::write(dir.join("007-hand-made.toml"), "").unwrap();
        fs::write(dir.join("notes.txt"), "").unwrap();
        let f = fixture(b"{}");
        let first = f.save_in(&dir).unwrap();
        let second = f.save_in(&dir).unwrap();
        assert_eq!(first.file_name().unwrap(), "008-post-hooks-stripe.toml");
        assert_eq!(second.file_name().unwrap(), "009-post-hooks-stripe.toml");
        assert_eq!(Fixture::load(&second).unwrap(), f);
        fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn records_and_replays_a_webhook_exactly() {
        let body = "{\"type\":\"payment.succeeded\",\n \"amount\": 2500}\r\n";
        let mut catcher = crate::catcher::start("127.0.0.1:0".parse().unwrap(), StatusCode::OK)
            .await
            .unwrap();
        let client = Client::new();
        client
            .post(format!("{}/hooks/stripe?attempt=1", catcher.url()))
            .header("stripe-signature", "t=1,v1=abc")
            .header("x-multi", "a")
            .header("x-multi", "b")
            .body(body)
            .send()
            .await
            .unwrap();
        let recorded = Fixture::from_captured(&catcher.requests.recv().await.unwrap());
        assert_eq!(recorded.path, "/hooks/stripe?attempt=1");
        assert_eq!(recorded.headers["x-multi"], "a, b");

        // Save, load and send it again: the replay arrives the same.
        let dir = temp_dir();
        let loaded = Fixture::load(&recorded.save_in(&dir).unwrap()).unwrap();
        let url = format!("{}/elsewhere", catcher.url());
        loaded
            .request(&client, &url, None)
            .unwrap()
            .send()
            .await
            .unwrap();
        let replayed = catcher.requests.recv().await.unwrap();
        assert_eq!(replayed.method, Method::POST);
        assert_eq!(replayed.uri, "/elsewhere");
        assert_eq!(&replayed.body[..], body.as_bytes());
        assert_eq!(replayed.headers["stripe-signature"], "t=1,v1=abc");
        assert_eq!(replayed.headers["x-multi"], "a, b");
        fs::remove_dir_all(dir).unwrap();
    }
}
