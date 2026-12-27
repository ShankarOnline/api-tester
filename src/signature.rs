//! Webhook signatures: HMAC-SHA256 over the body, the way Stripe, GitHub and
//! Shopify sign theirs. Used to check webhooks an app sends, and to sign
//! requests (like a replayed recording) so a handler's own check passes.

use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use hmac::{Hmac, KeyInit, Mac};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde::Deserialize;
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

/// How long Stripe's own libraries accept a signature for.
const STRIPE_TOLERANCE_SECS: u64 = 300;

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Scheme {
    /// `Stripe-Signature: t=<time>,v1=<hex>` over "<time>.<body>".
    Stripe,
    /// `X-Hub-Signature-256: sha256=<hex>` over the body.
    Github,
    /// `X-Shopify-Hmac-Sha256: <base64>` over the body.
    Shopify,
}

/// A signature setting in a test file: a scheme and where its secret is.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signature {
    pub scheme: Scheme,
    /// The secret itself. May use `{{name}}` placeholders.
    pub secret: Option<String>,
    /// Or the name of an environment variable holding it, so it need not
    /// be written in the file.
    secret_env: Option<String>,
}

impl Signature {
    pub fn validate(&self) -> Result<()> {
        match (&self.secret, &self.secret_env) {
            (Some(_), None) | (None, Some(_)) => Ok(()),
            _ => bail!("set one of `secret` or `secret_env`"),
        }
    }

    pub fn secret(&self) -> Result<String> {
        match (&self.secret, &self.secret_env) {
            (Some(secret), None) => Ok(secret.clone()),
            (None, Some(name)) => secret_from_env(name),
            _ => bail!("set one of `secret` or `secret_env`"),
        }
    }
}

pub fn secret_from_env(name: &str) -> Result<String> {
    std::env::var(name).with_context(|| format!("environment variable {name} is not set"))
}

/// Seconds since 1970, as signature timestamps use.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Scheme {
    /// The header the signature travels in.
    pub fn header(self) -> &'static str {
        match self {
            Scheme::Stripe => "stripe-signature",
            Scheme::Github => "x-hub-signature-256",
            Scheme::Shopify => "x-shopify-hmac-sha256",
        }
    }

    /// The header value that signs `body`; `now` is used by Stripe only.
    pub fn sign(self, secret: &str, body: &[u8], now: u64) -> String {
        match self {
            Scheme::Stripe => {
                let mac = hmac(secret, &[now.to_string().as_bytes(), b".", body]);
                format!("t={now},v1={}", hex::encode(mac.finalize().into_bytes()))
            }
            Scheme::Github => {
                let mac = hmac(secret, &[body]);
                format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
            }
            Scheme::Shopify => BASE64.encode(hmac(secret, &[body]).finalize().into_bytes()),
        }
    }

    /// Checks a header value against `body`. Err says what is wrong.
    pub fn verify(
        self,
        secret: &str,
        body: &[u8],
        header: Option<&str>,
        now: u64,
    ) -> Result<(), String> {
        let name = self.header();
        let value = header.ok_or_else(|| format!("no {name} header"))?.trim();
        let mismatch = || format!("{name} does not match the body signed with this secret");
        match self {
            Scheme::Stripe => {
                // "t=1767225600,v1=abc...,v1=def..." (two v1 while a secret is
                // being rolled over): any v1 that matches will do.
                let mut time = None;
                let mut candidates = Vec::new();
                for part in value.split(',') {
                    match part.trim().split_once('=') {
                        Some(("t", t)) => time = Some(t),
                        Some(("v1", sig)) => candidates.push(sig),
                        _ => {}
                    }
                }
                let time = time.ok_or_else(|| format!("{name} has no t= timestamp"))?;
                if candidates.is_empty() {
                    return Err(format!("{name} has no v1= signature"));
                }
                let matches = candidates.iter().any(|sig| {
                    hex::decode(sig).is_ok_and(|bytes| {
                        // verify_slice compares in constant time, so the
                        // check does not leak how much of a guess was right.
                        hmac(secret, &[time.as_bytes(), b".", body])
                            .verify_slice(&bytes)
                            .is_ok()
                    })
                });
                if !matches {
                    return Err(mismatch());
                }
                let time: u64 = time
                    .parse()
                    .map_err(|_| format!("{name} timestamp {time:?} is not a number"))?;
                if now.abs_diff(time) > STRIPE_TOLERANCE_SECS {
                    return Err(format!(
                        "{name} timestamp is {}s from now (Stripe allows {STRIPE_TOLERANCE_SECS}s)",
                        now.abs_diff(time)
                    ));
                }
                Ok(())
            }
            Scheme::Github => {
                let hex_sig = value
                    .strip_prefix("sha256=")
                    .ok_or_else(|| format!("{name} should start with sha256="))?;
                let bytes = hex::decode(hex_sig).map_err(|_| format!("{name} is not hex"))?;
                hmac(secret, &[body])
                    .verify_slice(&bytes)
                    .map_err(|_| mismatch())
            }
            Scheme::Shopify => {
                let bytes = BASE64
                    .decode(value)
                    .map_err(|_| format!("{name} is not base64"))?;
                hmac(secret, &[body])
                    .verify_slice(&bytes)
                    .map_err(|_| mismatch())
            }
        }
    }
}

/// Signs `body` and puts the signature header in `headers`, replacing any
/// already there (like one recorded with a webhook, made with another
/// secret).
pub fn sign_into(headers: &mut HeaderMap, scheme: Scheme, secret: &str, body: &[u8]) -> Result<()> {
    let value = HeaderValue::try_from(scheme.sign(secret, body, now()))?;
    headers.insert(HeaderName::from_static(scheme.header()), value);
    Ok(())
}

/// An HMAC-SHA256 that has been fed `parts` in order.
fn hmac(secret: &str, parts: &[&[u8]]) -> HmacSha256 {
    // Stripe's "whsec_..." secrets are used as they are, prefix and all.
    let mut mac =
        HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    for part in parts {
        mac.update(part);
    }
    mac
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected values made with openssl, not with this code:
    //   printf 'BODY' | openssl dgst -sha256 -hmac 'SECRET'
    const T: u64 = 1_767_225_600;

    #[test]
    fn github_matches_its_documented_example() {
        // From GitHub's "Validating webhook deliveries" docs.
        let sig = Scheme::Github.sign("It's a Secret to Everybody", b"Hello, World!", 0);
        assert_eq!(
            sig,
            "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17"
        );
    }

    #[test]
    fn stripe_matches_openssl() {
        let sig = Scheme::Stripe.sign("whsec_test_secret", br#"{"id":"evt_1"}"#, T);
        assert_eq!(
            sig,
            "t=1767225600,v1=f6ef300ec2c3f1ea8e4bc6d2a62975f58477d6fcd4bd03529a148873f625b1ca"
        );
    }

    #[test]
    fn shopify_matches_openssl() {
        let sig = Scheme::Shopify.sign("shpss_test", br#"{"id":1}"#, 0);
        assert_eq!(sig, "1GxccvotnkOedTjSm8S0m/VA3yAUKshyqT52ccNYHj4=");
    }

    #[test]
    fn what_is_signed_verifies() {
        for scheme in [Scheme::Stripe, Scheme::Github, Scheme::Shopify] {
            let sig = scheme.sign("s3cret", b"body", T);
            assert_eq!(
                scheme.verify("s3cret", b"body", Some(&sig), T + 10),
                Ok(()),
                "{scheme:?}"
            );
        }
    }

    #[test]
    fn tampered_body_or_wrong_secret_fails() {
        for scheme in [Scheme::Stripe, Scheme::Github, Scheme::Shopify] {
            let sig = scheme.sign("s3cret", b"body", T);
            for (secret, body) in [("s3cret", &b"bodY"[..]), ("other", b"body")] {
                let err = scheme.verify(secret, body, Some(&sig), T).unwrap_err();
                assert!(err.contains("does not match"), "{scheme:?}: {err}");
            }
        }
    }

    #[test]
    fn missing_or_malformed_headers_say_why() {
        let cases = [
            (Scheme::Github, None, "no x-hub-signature-256 header"),
            (Scheme::Github, Some("abc"), "should start with sha256="),
            (Scheme::Github, Some("sha256=zz"), "is not hex"),
            (Scheme::Shopify, Some("***"), "is not base64"),
            (Scheme::Stripe, Some("v1=abcd"), "no t= timestamp"),
            (Scheme::Stripe, Some("t=1"), "no v1= signature"),
        ];
        for (scheme, header, why) in cases {
            let err = scheme.verify("s", b"b", header, T).unwrap_err();
            assert!(err.contains(why), "{header:?}: {err}");
        }
    }

    #[test]
    fn stripe_accepts_any_matching_v1_and_rejects_old_ones() {
        let good = Scheme::Stripe.sign("new", b"b", T);
        let v1 = good.split_once(",v1=").unwrap().1;
        let rolled = format!("t={T},v1=00ff,v1={v1}");
        assert_eq!(Scheme::Stripe.verify("new", b"b", Some(&rolled), T), Ok(()));

        let err = Scheme::Stripe
            .verify("new", b"b", Some(&good), T + 301)
            .unwrap_err();
        assert!(err.contains("301s from now"), "{err}");
    }

    #[test]
    fn secret_comes_from_exactly_one_place() {
        let parse = |s: &str| toml::from_str::<Signature>(s).unwrap();
        assert!(parse(r#"scheme = "github""#).validate().is_err());
        assert!(
            parse(
                r#"scheme = "github"
            secret = "a"
            secret_env = "B""#
            )
            .validate()
            .is_err()
        );
        let from_env = parse(
            r#"scheme = "github"
            secret_env = "API_TESTER_SURELY_UNSET""#,
        );
        from_env.validate().unwrap();
        let err = format!("{:#}", from_env.secret().unwrap_err());
        assert!(err.contains("API_TESTER_SURELY_UNSET is not set"), "{err}");
        assert!(toml::from_str::<Signature>(r#"scheme = "paypal""#).is_err());
    }

    #[test]
    fn sign_into_replaces_an_old_signature() {
        let mut headers = HeaderMap::new();
        headers.insert("stripe-signature", HeaderValue::from_static("t=1,v1=old"));
        sign_into(&mut headers, Scheme::Stripe, "s", b"b").unwrap();
        assert_eq!(headers.get_all("stripe-signature").iter().count(), 1);
        let value = headers["stripe-signature"].to_str().unwrap();
        assert_eq!(Scheme::Stripe.verify("s", b"b", Some(value), now()), Ok(()));
    }
}
