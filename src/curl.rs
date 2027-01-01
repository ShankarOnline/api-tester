//! curl commands: reading one (as copied from a browser's dev tools or API
//! docs) into a request, and writing a request out as one.

use anyhow::{Context, Result, bail};
use base64::Engine;
use serde::Serialize;
use url::Url;

use crate::runner::Prepared;

/// The request a curl command makes.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct CurlRequest {
    pub method: String,
    /// Without its query string: that is in `query`.
    pub url: String,
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

/// Options that take a value but make no difference to the request.
const IGNORED_WITH_VALUE: &[&str] = &[
    "-o",
    "--output",
    "-m",
    "--max-time",
    "--connect-timeout",
    "--retry",
    "--retry-delay",
    "--retry-max-time",
    "-w",
    "--write-out",
    "--cacert",
    "--capath",
    "-E",
    "--cert",
    "--key",
    "--cert-type",
    "--key-type",
    "-x",
    "--proxy",
    "-U",
    "--proxy-user",
    "--resolve",
    "--connect-to",
    "--limit-rate",
    "--max-redirs",
    "-c",
    "--cookie-jar",
    "-D",
    "--dump-header",
    "--interface",
    "--dns-servers",
    "-r",
    "--range",
    "-Y",
    "--speed-limit",
    "-y",
    "--speed-time",
    "--trace",
    "--trace-ascii",
    "--stderr",
];

/// Reads a curl command (bash quoting: single quotes, double quotes,
/// backslashes, `$'...'`, and backslash line continuations).
pub fn parse(command: &str) -> Result<CurlRequest> {
    let words = split_words(command)?;
    let mut words = words.into_iter();
    match words.next() {
        Some(first)
            if first == "curl" || first.ends_with("/curl") || first.ends_with("curl.exe") => {}
        _ => bail!("this doesn't start with curl"),
    }

    let mut method: Option<String> = None;
    let mut url: Option<String> = None;
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut data: Vec<String> = Vec::new();
    let mut json = false;
    let mut get = false;
    let mut head = false;

    // Options may be written "--name value", "--name=value", "-Xvalue", or
    // short flags run together ("-sSL").
    let mut pending: Vec<String> = Vec::new();
    loop {
        let word = match pending.pop() {
            Some(w) => w,
            None => match words.next() {
                Some(w) => w,
                None => break,
            },
        };
        if !word.starts_with('-') || word == "-" {
            if url.replace(word.clone()).is_some() {
                bail!("more than one URL ({word:?}): Hermetic takes one request at a time");
            }
            continue;
        }
        let (name, inline) = if let Some(long) = word.strip_prefix("--") {
            match long.split_once('=') {
                Some((n, v)) => (format!("--{n}"), Some(v.to_string())),
                None => (word.clone(), None),
            }
        } else if word.len() > 2 {
            let flag = &word[..2];
            if takes_value(flag) {
                (flag.to_string(), Some(word[2..].to_string()))
            } else {
                // "-sSL": treat as "-s" then "-SL".
                pending.push(format!("-{}", &word[2..]));
                (flag.to_string(), None)
            }
        } else {
            (word.clone(), None)
        };
        let mut value = |what: &str| -> Result<String> {
            match inline.clone() {
                Some(v) => Ok(v),
                None => words
                    .next()
                    .with_context(|| format!("{what} needs a value")),
            }
        };
        match name.as_str() {
            "-X" | "--request" => method = Some(value(&name)?.to_uppercase()),
            "-H" | "--header" => {
                let header = value(&name)?;
                match header.split_once(':') {
                    Some((n, v)) => headers.push((n.trim().to_string(), v.trim().to_string())),
                    None => bail!("header {header:?} has no ':'"),
                }
            }
            "-d" | "--data" | "--data-raw" | "--data-binary" | "--data-ascii" => {
                let d = value(&name)?;
                if d.starts_with('@') && name != "--data-raw" {
                    bail!("{name} {d} reads the body from a file: paste the body itself instead");
                }
                data.push(d);
            }
            "--data-urlencode" => data.push(urlencode_data(&value(&name)?)),
            "--json" => {
                data.push(value(&name)?);
                json = true;
            }
            "-u" | "--user" => {
                let credentials = value(&name)?;
                let encoded = base64::engine::general_purpose::STANDARD.encode(credentials);
                headers.push(("Authorization".into(), format!("Basic {encoded}")));
            }
            "-A" | "--user-agent" => headers.push(("User-Agent".into(), value(&name)?)),
            "-b" | "--cookie" => headers.push(("Cookie".into(), value(&name)?)),
            "-e" | "--referer" => headers.push(("Referer".into(), value(&name)?)),
            "--url" => {
                let u = value(&name)?;
                if url.replace(u.clone()).is_some() {
                    bail!("more than one URL ({u:?}): Hermetic takes one request at a time");
                }
            }
            "-G" | "--get" => get = true,
            "-I" | "--head" => head = true,
            "-F" | "--form" | "--form-string" => {
                bail!("form uploads ({name}) aren't supported yet")
            }
            "-T" | "--upload-file" => bail!("uploading a file ({name}) isn't supported"),
            other if IGNORED_WITH_VALUE.contains(&other) => {
                value(other)?;
            }
            // Everything else is a switch that doesn't change the request:
            // -s, -S, -L, -k, -i, -v, --compressed, --location, ...
            _ => {}
        }
    }

    let url = url.context("no URL in the command")?;
    let url = if url.contains("://") {
        url
    } else {
        format!("http://{url}")
    };
    let mut parsed = Url::parse(&url).with_context(|| format!("bad URL {url:?}"))?;
    let mut query: Vec<(String, String)> = parsed
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    parsed.set_query(None);
    parsed.set_fragment(None);

    let mut body = (!data.is_empty()).then(|| data.join("&"));
    if get && let Some(b) = body.take() {
        query.extend(
            url::form_urlencoded::parse(b.as_bytes())
                .map(|(k, v)| (k.into_owned(), v.into_owned())),
        );
    }
    if json {
        for (name, value) in [
            ("Content-Type", "application/json"),
            ("Accept", "application/json"),
        ] {
            if !headers.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
                headers.push((name.into(), value.into()));
            }
        }
    }
    let method = method.unwrap_or_else(|| {
        if head {
            "HEAD"
        } else if body.is_some() {
            "POST"
        } else {
            "GET"
        }
        .to_string()
    });
    Ok(CurlRequest {
        method,
        url: parsed.to_string(),
        query,
        headers,
        body,
    })
}

fn takes_value(flag: &str) -> bool {
    matches!(
        flag,
        "-X" | "-H" | "-d" | "-u" | "-A" | "-b" | "-e" | "-F" | "-T"
    ) || IGNORED_WITH_VALUE.contains(&flag)
}

/// `--data-urlencode name=value` sends `name=` and the value encoded.
fn urlencode_data(d: &str) -> String {
    let encode = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
    match d.split_once('=') {
        Some((name, value)) => format!("{name}={}", encode(value)),
        None => encode(d),
    }
}

/// Splits a command line into words the way bash would (without expanding
/// variables or globs).
fn split_words(s: &str) -> Result<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\n' | '\r' => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            '\\' => match chars.next() {
                // A line continuation.
                Some('\n') => {}
                Some('\r') => {
                    chars.next_if_eq(&'\n');
                }
                Some(next) => {
                    word.push(next);
                    in_word = true;
                }
                None => {}
            },
            '\'' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(ch) => word.push(ch),
                        None => bail!("a ' quote is never closed"),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(ch @ ('"' | '\\' | '$' | '`')) => word.push(ch),
                            Some('\n') => {}
                            Some(ch) => {
                                word.push('\\');
                                word.push(ch);
                            }
                            None => bail!("a \" quote is never closed"),
                        },
                        Some(ch) => word.push(ch),
                        None => bail!("a \" quote is never closed"),
                    }
                }
            }
            '$' if chars.peek() == Some(&'\'') => {
                // $'...': backslash escapes like \n and \'.
                chars.next();
                in_word = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some('\\') => match chars.next() {
                            Some('n') => word.push('\n'),
                            Some('t') => word.push('\t'),
                            Some('r') => word.push('\r'),
                            Some(ch) => word.push(ch),
                            None => bail!("a $' quote is never closed"),
                        },
                        Some(ch) => word.push(ch),
                        None => bail!("a $' quote is never closed"),
                    }
                }
            }
            other => {
                word.push(other);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(word);
    }
    Ok(words)
}

/// The request as a curl command that sends exactly the same thing.
pub fn to_curl(request: &Prepared) -> String {
    let mut parts = vec![format!("curl {}", quote(request.url.as_str()))];
    let method = request.method.as_str();
    if method == "HEAD" {
        parts[0] = format!("curl --head {}", quote(request.url.as_str()));
    } else if method != "GET" || request.body.is_some() {
        let implied = request.body.is_some() && method == "POST";
        if !implied {
            parts[0] = format!("curl -X {method} {}", quote(request.url.as_str()));
        }
    }
    for (name, value) in &request.headers {
        let value = String::from_utf8_lossy(value.as_bytes());
        parts.push(format!("-H {}", quote(&format!("{name}: {value}"))));
    }
    if let Some(body) = &request.body {
        parts.push(format!(
            "--data-raw {}",
            quote(&String::from_utf8_lossy(body))
        ));
    }
    parts.join(" \\\n  ")
}

/// Quotes a word for bash, only when it needs it.
fn quote(s: &str) -> String {
    let safe = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c));
    if safe {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{HeaderMap, HeaderValue};

    #[test]
    fn reads_a_dev_tools_command() {
        let req = parse(
            r#"curl 'https://api.example.com/v1/users?page=2&q=a%20b' \
  -H 'accept: application/json' \
  -H "Authorization: Bearer abc" \
  --data-raw '{"name":"Ada"}' \
  --compressed"#,
        )
        .unwrap();
        assert_eq!(req.method, "POST");
        assert_eq!(req.url, "https://api.example.com/v1/users");
        assert_eq!(
            req.query,
            [("page".into(), "2".into()), ("q".into(), "a b".into())]
        );
        assert_eq!(
            req.headers,
            [
                ("accept".into(), "application/json".into()),
                ("Authorization".into(), "Bearer abc".into())
            ]
        );
        assert_eq!(req.body.as_deref(), Some(r#"{"name":"Ada"}"#));
    }

    #[test]
    fn reads_short_options_together_and_equals_forms() {
        let req = parse("curl -sSL -XPUT --header=X-A:1 -d a=1 -d b=2 example.com/x").unwrap();
        assert_eq!(req.method, "PUT");
        assert_eq!(req.url, "http://example.com/x");
        assert_eq!(req.headers, [("X-A".into(), "1".into())]);
        assert_eq!(req.body.as_deref(), Some("a=1&b=2"));
    }

    #[test]
    fn get_moves_data_into_the_query_and_user_becomes_basic_auth() {
        let req = parse("curl -G -d q=rust -u ada:secret https://e.com/search").unwrap();
        assert_eq!(req.method, "GET");
        assert_eq!(req.query, [("q".into(), "rust".into())]);
        assert_eq!(req.body, None);
        assert_eq!(
            req.headers,
            [("Authorization".into(), "Basic YWRhOnNlY3JldA==".into())]
        );
    }

    #[test]
    fn json_option_sets_the_headers() {
        let req = parse(r#"curl --json '{"a":1}' https://e.com"#).unwrap();
        assert_eq!(req.method, "POST");
        assert!(
            req.headers
                .contains(&("Content-Type".into(), "application/json".into()))
        );
    }

    #[test]
    fn says_what_it_cannot_do() {
        assert!(
            format!("{:#}", parse("curl -F f=@a.png https://e.com").unwrap_err()).contains("form")
        );
        assert!(
            format!(
                "{:#}",
                parse("curl -d @body.json https://e.com").unwrap_err()
            )
            .contains("file")
        );
        assert!(format!("{:#}", parse("wget https://e.com").unwrap_err()).contains("curl"));
        assert!(format!("{:#}", parse("curl 'https://e.com").unwrap_err()).contains("quote"));
    }

    #[test]
    fn writes_a_command_that_reads_back_the_same() {
        let mut headers = HeaderMap::new();
        headers.insert("content-type", HeaderValue::from_static("application/json"));
        let prepared = Prepared {
            method: reqwest::Method::PATCH,
            url: Url::parse("https://e.com/users/1?x=a b").unwrap(),
            headers,
            body: Some(br#"{"name":"O'Brien"}"#.to_vec()),
            websocket: None,
            grpc: None,
        };
        let command = to_curl(&prepared);
        let back = parse(&command).unwrap();
        assert_eq!(back.method, "PATCH");
        assert_eq!(back.url, "https://e.com/users/1");
        assert_eq!(back.query, [("x".into(), "a b".into())]);
        assert_eq!(
            back.headers,
            [("content-type".into(), "application/json".into())]
        );
        assert_eq!(back.body.as_deref(), Some(r#"{"name":"O'Brien"}"#));
    }
}
