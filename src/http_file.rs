//! `.http` and `.rest` files, as VS Code's REST Client and JetBrains' HTTP
//! Client write them: requests separated by `###`, each a request line,
//! headers, a blank line and a body.
//!
//! ```text
//! @base = {{host}}/api
//!
//! ### Log in
//! # @name login
//! # @assert res.status eq 200
//! POST {{base}}/login
//! Content-Type: application/json
//!
//! {"user": "ada"}
//!
//! ###
//! GET {{base}}/me
//! Authorization: Bearer {{login.response.body.$.token}}
//! ```
//!
//! What's read, following REST Client's parser and JetBrains' published
//! format (see THIRD_PARTY.md):
//!
//! - Requests: the method (GET if left out), the URL (with query lines
//!   starting `?` or `&`, or indented, added to it), `HTTP/1.1` dropped,
//!   headers, the body (from a file with `< path`), GraphQL bodies
//!   (`X-Request-Type: GraphQL`), and `curl` commands.
//! - Names: `# @name`, else the text after `###`, else the method and URL.
//! - File variables (`@name = value`), filled in where they're used.
//! - `{{name.response.body.$.path}}` and `.response.headers.Name`: a value
//!   from the response of the request named `name`.
//! - Generated values like `{{$guid}}` (see [`crate::dynamic`]).
//! - Environments from `http-client.env.json` (and
//!   `http-client.private.env.json`) and from VS Code's
//!   `rest-client.environmentVariables` setting, with `$shared`.
//! - JetBrains' `WEBSOCKET ws://...` requests (messages separated by
//!   `===` lines) and `GRAPHQL url` requests; a GraphQL request to a
//!   `ws://` URL is a subscription.
//! - Auth: `Authorization: Basic user password`, `Digest user password`
//!   and `AWS id secret region:.. service:..` (REST Client), and
//!   `{{$auth.token("id")}}` with OAuth 2 settings in an environment
//!   (JetBrains).
//! - Hermetic's own: `# @assert expression operator value`, Bruno's
//!   assertions, which the other tools read as comments.
//!
//! JetBrains' scripts run too: `< {% ... %}` before the request and
//! `> {% ... %}` (or `> handler.js`) after the response, with `client`,
//! `request` and `response` as the IDE gives them (see `script.rs`).

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::assert::{Assertion, Expr};
use crate::script::Script;
use crate::testfile::{TestCase, TestFile};
use crate::vars::{self, Vars};

/// True for a `.http` or `.rest` file.
pub fn is_http(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("http") || e.eq_ignore_ascii_case("rest"))
}

/// The methods a request line may start with (REST Client's and JetBrains').
const METHODS: &[&str] = &[
    "GET",
    "POST",
    "PUT",
    "DELETE",
    "PATCH",
    "HEAD",
    "OPTIONS",
    "CONNECT",
    "TRACE",
    "LOCK",
    "UNLOCK",
    "PROPFIND",
    "PROPPATCH",
    "COPY",
    "MOVE",
    "MKCOL",
    "MKCALENDAR",
    "ACL",
    "SEARCH",
    // JetBrains': a WebSocket, and a GraphQL query or subscription.
    "WEBSOCKET",
    "GRAPHQL",
    "GRPC",
];

/// The line between two messages of a `WEBSOCKET` request (JetBrains):
/// `===`, or `=== wait-for-server` to wait for a message first.
fn message_break(line: &str) -> Option<bool> {
    let rest = line.trim().strip_prefix("===")?;
    match rest.trim() {
        "" => Some(false),
        "wait-for-server" => Some(true),
        _ => None,
    }
}

/// A whole file: its requests and file variables.
#[derive(Debug, Default)]
pub struct HttpFile {
    /// `@name = value` lines, in order, with `\n`-style escapes read.
    pub vars: Vec<(String, String)>,
    pub requests: Vec<Request>,
}

/// One request, as written.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Request {
    /// The text after the `###` above it, if any.
    pub title: String,
    /// `# @name` (REST Client and JetBrains).
    pub name: Option<String>,
    /// Other `# @key value` lines above the request line.
    pub meta: Vec<(String, String)>,
    /// Upper case; GET if the request line has none.
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// The body's lines, without comment lines or blank lines around it.
    pub body: Vec<String>,
    /// A `curl` command instead of a request line.
    pub curl: Option<String>,
    /// Response handlers (`> {% %}`, `> file.js`), response references
    /// (`<> file`) and output files (`>> file`): what Hermetic doesn't do.
    pub extras: Vec<String>,
    /// The lines this request's part of the file covers (after its `###`).
    pub lines: Range<usize>,
    /// The request line's number, from 1.
    pub line: usize,
    /// Headers in order, with commented-out ones (`# Name: value`) off.
    pub header_rows: Vec<(String, String, bool)>,
    /// The plain comment lines just above the request line, without `#`.
    pub docs: Vec<String>,
    /// JetBrains' script before the request (`< {% ... %}`), its code.
    pub pre_script: Option<String>,
    /// JetBrains' response handler (`> {% ... %}`), its code.
    pub handler: Option<String>,
    /// `HTTP/1.1` or the like at the end of the request line.
    pub version: Option<String>,
    /// The request line names its method.
    pub has_method: bool,
    /// Where each part is in the file, to save one part alone.
    pub layout: Layout,
}

/// Which lines of the file hold each part of a request (counted from 0).
/// An empty range marks where a missing part would go.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Layout {
    /// The comment lines (and `# @` lines) just above the request line.
    pub comments: Range<usize>,
    pub pre_script: Option<Range<usize>>,
    /// The request line and its query lines.
    pub url: Range<usize>,
    pub headers: Range<usize>,
    /// The blank line before the body.
    pub blank: Option<usize>,
    pub body: Range<usize>,
    pub handler: Option<Range<usize>>,
}

impl Request {
    /// The name shown and used in results.
    pub fn display_name(&self) -> String {
        if let Some(name) = &self.name {
            return name.clone();
        }
        if !self.title.is_empty() {
            return self.title.clone();
        }
        let url = self.url.split('?').next().unwrap_or_default();
        format!("{} {url}", self.method)
    }

    /// The value of a `# @key` line.
    pub fn meta(&self, key: &str) -> Option<&str> {
        self.meta
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

fn is_comment(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with('#') || t.starts_with("//")
}

fn is_separator(line: &str) -> bool {
    line.starts_with("###")
}

/// `# @key value`, for the editor.
pub fn metadata_line(line: &str) -> Option<(String, String)> {
    metadata(line)
}

/// `# @key value` or `// @key value`.
fn metadata(line: &str) -> Option<(String, String)> {
    let t = line.trim_start();
    let t = t.strip_prefix('#').or_else(|| t.strip_prefix("//"))?;
    let t = t.trim_start_matches(['#', '/']).trim_start();
    let t = t.strip_prefix('@')?;
    let end = t
        .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-'))
        .unwrap_or(t.len());
    if end == 0 {
        return None;
    }
    let value = t[end..].trim();
    // JetBrains also writes `# @name = value`.
    let value = value.strip_prefix('=').map_or(value, str::trim);
    Some((t[..end].to_string(), value.to_string()))
}

/// `@name = value`: a file variable.
fn file_variable(line: &str) -> Option<(String, String)> {
    let t = line.trim_start().strip_prefix('@')?;
    let (name, value) = t.split_once('=')?;
    let name = name.trim();
    if name.is_empty() || name.contains(char::is_whitespace) {
        return None;
    }
    Some((name.to_string(), unescape(value.trim())))
}

/// REST Client's escapes in file variables: `\n`, `\r`, `\t`, and `\x` for x.
fn unescape(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// A line that ends the body: a response handler, reference or output file.
fn is_extra(line: &str) -> bool {
    line.starts_with("> ") || line.starts_with(">>") || line.starts_with("<> ") || line == ">"
}

/// The method and URL in a request line.
#[cfg(test)]
fn request_line(line: &str) -> (String, String) {
    let (method, url, _, _) = parse_request_line(line);
    (method, url)
}

/// The method, the URL, whether the method was written, and the version.
fn parse_request_line(line: &str) -> (String, String, bool, Option<String>) {
    let line = line.trim();
    let (method, rest, has_method) = match line.split_once(char::is_whitespace) {
        Some((first, rest)) if METHODS.iter().any(|m| m.eq_ignore_ascii_case(first)) => {
            (first.to_ascii_uppercase(), rest.trim(), true)
        }
        _ => ("GET".to_string(), line, false),
    };
    // `HTTP/1.1` at the end isn't part of the URL.
    let (url, version) = match rest.rsplit_once(char::is_whitespace) {
        Some((url, version)) if version.to_ascii_uppercase().starts_with("HTTP/") => {
            (url.trim_end(), Some(version.to_string()))
        }
        _ => (rest, None),
    };
    (method, url.to_string(), has_method, version)
}

impl HttpFile {
    pub fn parse(text: &str) -> HttpFile {
        // Editors on Windows may start the file with a byte order mark.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let lines: Vec<&str> = text.lines().collect();
        let mut file = HttpFile::default();
        let mut start = 0;
        let mut title = String::new();
        for i in 0..=lines.len() {
            if i < lines.len() && !is_separator(lines[i]) {
                continue;
            }
            if let Some(request) = file.segment(&lines, start..i, &title) {
                file.requests.push(request);
            }
            if i < lines.len() {
                title = lines[i].trim_start_matches('#').trim().to_string();
                start = i + 1;
            }
        }
        file
    }

    /// Reads the lines between two `###`; None if there's no request in them.
    fn segment(&mut self, lines: &[&str], range: Range<usize>, title: &str) -> Option<Request> {
        #[derive(PartialEq, Clone, Copy)]
        enum State {
            Before,
            Url,
            Headers,
            Body,
            Extras,
            Curl,
        }
        let mut state = State::Before;
        let mut request = Request {
            title: title.to_string(),
            lines: range.clone(),
            ..Request::default()
        };
        let mut curl = Vec::new();
        // An open `{% ... %}` script: where it started, and if it's the
        // pre-request one.
        let mut script: Option<(usize, bool)> = None;
        let mut run_start: Option<usize> = None;
        let mut run_docs: Vec<String> = Vec::new();
        let mut comments: Option<Range<usize>> = None;
        let mut headers_start: Option<usize> = None;
        let mut headers_end = 0;
        let mut body: Option<Range<usize>> = None;
        for i in range.clone() {
            let line = lines[i];
            if let Some((from, pre)) = script {
                request.extras.last_mut()?.push_str(&format!("\n{line}"));
                if line.contains("%}") {
                    script = None;
                    finish_script(&mut request, from..i + 1, pre);
                }
                continue;
            }
            let mut open_script = |request: &mut Request, pre: bool| {
                request.extras.push(line.to_string());
                if line.contains("{%") {
                    if line.contains("%}") {
                        finish_script(request, i..i + 1, pre);
                    } else {
                        script = Some((i, pre));
                    }
                }
            };
            match state {
                State::Before => {
                    if line.trim().is_empty() {
                        run_start = None;
                        run_docs.clear();
                    } else if is_comment(line) {
                        run_start.get_or_insert(i);
                        match metadata(line) {
                            Some((key, value)) if key == "name" => request.name = Some(value),
                            Some(pair) => request.meta.push(pair),
                            None => run_docs.push(comment_text(line)),
                        }
                    } else if let Some(var) = file_variable(line) {
                        self.vars.push(var);
                        run_start = None;
                        run_docs.clear();
                    } else if line.trim_start().starts_with('<') {
                        // JetBrains' pre-request script.
                        if comments.is_none() {
                            comments = Some(run_start.unwrap_or(i)..i);
                            request.docs = std::mem::take(&mut run_docs);
                        }
                        open_script(&mut request, true);
                    } else {
                        if comments.is_none() {
                            comments = Some(run_start.unwrap_or(i)..i);
                            request.docs = std::mem::take(&mut run_docs);
                        }
                        request.line = i + 1;
                        request.layout.url = i..i + 1;
                        if line.trim_start().starts_with("curl ") || line.trim() == "curl" {
                            curl.push(line);
                            state = State::Curl;
                        } else {
                            let parsed = parse_request_line(line);
                            (request.method, request.url) = (parsed.0, parsed.1);
                            request.has_method = parsed.2;
                            request.version = parsed.3;
                            state = State::Url;
                        }
                    }
                }
                State::Curl => {
                    if is_extra(line) {
                        open_script(&mut request, false);
                        state = State::Extras;
                    } else if !is_comment(line) {
                        curl.push(line);
                        request.layout.url.end = i + 1;
                    }
                }
                State::Url => {
                    if is_comment(line) {
                        // `# Name: value`: a header switched off, which
                        // starts the headers.
                        if let Some((name, value)) = commented_header(line) {
                            state = State::Headers;
                            headers_start = Some(i);
                            headers_end = i + 1;
                            request.header_rows.push((name, value, false));
                        }
                    } else if line.trim().is_empty() {
                        request.layout.blank = Some(i);
                        state = State::Body;
                    } else if line.trim_start().starts_with(['?', '&'])
                        || line.starts_with([' ', '\t'])
                    {
                        request.url.push_str(line.trim());
                        request.layout.url.end = i + 1;
                    } else {
                        state = State::Headers;
                        headers_start = Some(i);
                        headers_end = i + 1;
                        header(&mut request, line);
                    }
                }
                State::Headers => {
                    if line.trim().is_empty() {
                        request.layout.blank = Some(i);
                        state = State::Body;
                    } else {
                        headers_end = i + 1;
                        if !is_comment(line) {
                            header(&mut request, line);
                        } else if let Some((name, value)) = commented_header(line) {
                            request.header_rows.push((name, value, false));
                        }
                    }
                }
                State::Body => {
                    if is_extra(line) {
                        open_script(&mut request, false);
                        state = State::Extras;
                    } else {
                        if !line.trim().is_empty() {
                            let from = body.as_ref().map_or(i, |b| b.start);
                            body = Some(from..i + 1);
                        }
                        if !is_comment(line) {
                            request.body.push(line.to_string());
                        }
                    }
                }
                State::Extras => {
                    if is_extra(line) {
                        open_script(&mut request, false);
                    }
                }
            }
        }
        if state == State::Before {
            return None;
        }
        let layout = &mut request.layout;
        layout.comments = comments.unwrap_or(layout.url.start..layout.url.start);
        layout.headers = match headers_start {
            Some(from) => from..headers_end,
            None => layout.url.end..layout.url.end,
        };
        let body_at = layout.blank.map_or(layout.headers.end, |b| b + 1);
        layout.body = body.unwrap_or(body_at..body_at);
        if !curl.is_empty() {
            request.curl = Some(curl.join("\n"));
            request.method = "CURL".into();
        }
        while request.body.last().is_some_and(|l| l.trim().is_empty()) {
            request.body.pop();
        }
        while request.body.first().is_some_and(|l| l.trim().is_empty()) {
            request.body.remove(0);
        }
        Some(request)
    }
}

/// A `{% ... %}` script has ended: its code and where it is.
fn finish_script(request: &mut Request, lines: Range<usize>, pre: bool) {
    let text = request.extras.last().cloned().unwrap_or_default();
    let code = text
        .split_once("{%")
        .and_then(|(_, rest)| rest.rsplit_once("%}"))
        .map(|(code, _)| code.trim_matches(['\n', '\r']).to_string());
    let code = code.map(|c| {
        if c.trim().is_empty() {
            String::new()
        } else {
            c
        }
    });
    if pre {
        if request.pre_script.is_none() {
            request.pre_script = code;
            request.layout.pre_script = Some(lines);
        }
    } else if request.handler.is_none() {
        request.handler = code;
        request.layout.handler = Some(lines);
    }
}

/// A comment line's text, without `#` or `//` and one space.
fn comment_text(line: &str) -> String {
    let t = line.trim_start();
    let t = t
        .strip_prefix("//")
        .or_else(|| t.strip_prefix('#'))
        .unwrap_or(t);
    t.strip_prefix(' ').unwrap_or(t).trim_end().to_string()
}

/// `# Name: value` in the headers: a header switched off.
fn commented_header(line: &str) -> Option<(String, String)> {
    let text = comment_text(line);
    let (name, value) = text.split_once(':')?;
    let token = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c));
    token.then(|| (name.to_string(), value.trim().to_string()))
}

fn header(request: &mut Request, line: &str) {
    let (name, value) = line.split_once(':').unwrap_or((line, ""));
    let (name, value) = (name.trim().to_string(), value.trim().to_string());
    request
        .header_rows
        .push((name.clone(), value.clone(), true));
    request.headers.push((name, value));
}

/// Replaces `{{name}}` and `{{%name}}` for every file variable, as REST
/// Client does: the value is put in as text, and may hold other variables.
fn fill_file_vars(text: &str, vars: &BTreeMap<String, String>) -> String {
    if vars.is_empty() || !text.contains("{{") {
        return text.to_string();
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(len) = after.find("}}") else { break };
        let inner = after[..len].trim();
        let (encode, name) = match inner.strip_prefix('%') {
            Some(name) => (true, name),
            None => (false, inner),
        };
        out.push_str(&rest[..start]);
        match vars.get(name) {
            Some(value) if encode && !value.contains("{{") => {
                out.push_str(&crate::dynamic::encode_component(value));
            }
            Some(value) => out.push_str(value),
            None => out.push_str(&rest[start..start + 2 + len + 2]),
        }
        rest = &after[len + 2..];
    }
    out.push_str(rest);
    out
}

/// File variables with the ones they use filled in.
fn resolved_file_vars(vars: &[(String, String)]) -> BTreeMap<String, String> {
    let mut map: BTreeMap<String, String> = vars.iter().cloned().collect();
    // Enough rounds for chains of variables; a loop stays as it is.
    for _ in 0..map.len().min(16) {
        let before = map.clone();
        for value in map.values_mut() {
            *value = fill_file_vars(value, &before);
        }
        if map == before {
            break;
        }
    }
    map
}

/// The text of a body, read as REST Client does: `< path` lines are the
/// file's text, form bodies are joined, multipart uses CRLF.
fn body_text(request: &Request, dir: &Path, content_type: &str) -> Result<Option<String>> {
    if request.body.is_empty() {
        return Ok(None);
    }
    let multipart = content_type.starts_with("multipart/form-data");
    if content_type.starts_with("application/x-www-form-urlencoded")
        && !request.body.iter().any(|l| l.starts_with('<'))
    {
        let mut out = String::new();
        for (i, line) in request.body.iter().enumerate() {
            if i > 0 && !line.starts_with('&') {
                out.push('\n');
            }
            out.push_str(line);
        }
        return Ok(Some(out));
    }
    let newline = if multipart { "\r\n" } else { "\n" };
    let mut out = String::new();
    for (i, line) in request.body.iter().enumerate() {
        match input_file(line) {
            Some(path) => {
                let full = if Path::new(path).is_absolute() {
                    PathBuf::from(path)
                } else {
                    dir.join(path)
                };
                let bytes = std::fs::read(&full)
                    .with_context(|| format!("could not read the body file {}", full.display()))?;
                let text = String::from_utf8(bytes).map_err(|_| {
                    anyhow::anyhow!(
                        "{} isn't text: binary files in a body can't be sent from a .http file yet",
                        full.display()
                    )
                })?;
                out.push_str(&text);
            }
            None => out.push_str(line),
        }
        if i + 1 < request.body.len() || multipart {
            out.push_str(newline);
        }
    }
    Ok(Some(out))
}

/// `< ./file.json` or `<@ ./file.json` (REST Client's "fill in variables").
fn input_file(line: &str) -> Option<&str> {
    let rest = line.strip_prefix('<')?;
    let rest = match rest.strip_prefix('@') {
        Some(r) => r.trim_start_matches(|c: char| c.is_alphanumeric()),
        None => rest,
    };
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let path = rest.trim();
    (!path.is_empty()).then_some(path)
}

/// A GraphQL body: the query, then (after a blank line) the variables.
fn graphql_body(text: &str) -> String {
    let (query, variables) = match text.find("\n\n") {
        Some(at) => (&text[..at], text[at + 2..].trim()),
        None => (text, ""),
    };
    let operation = query
        .trim_start()
        .strip_prefix("query")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .and_then(|rest| {
            let name: String = rest
                .trim_start()
                .chars()
                .take_while(|c| !matches!(c, '@' | '{' | '(') && !c.is_whitespace())
                .collect();
            (!name.is_empty()).then_some(name)
        });
    let variables = if variables.is_empty() {
        "{}"
    } else {
        variables
    };
    let operation = operation.map_or("null".to_string(), |o| Value::from(o).to_string());
    // The variables go in as written, so `{{placeholders}}` in them work.
    format!(
        "{{\"query\":{},\"operationName\":{operation},\"variables\":{variables}}}",
        Value::from(query)
    )
}

/// The parts of a URL to put a query string after.
fn with_query(url: &str, query: &[(String, String)]) -> String {
    if query.is_empty() {
        return url.to_string();
    }
    let mut out = url.to_string();
    out.push(if url.contains('?') { '&' } else { '?' });
    let pairs: Vec<String> = query
        .iter()
        .map(|(k, v)| {
            format!(
                "{}={}",
                crate::dynamic::encode_component(k),
                crate::dynamic::encode_component(v)
            )
        })
        .collect();
    out.push_str(&pairs.join("&"));
    out
}

/// A body as the messages in it, which have `===` lines between them,
/// and how many of those lines say to wait for the server first.
fn split_messages(body: &str) -> (Vec<String>, usize) {
    let mut messages = vec![String::new()];
    let mut waits = 0;
    for line in body.lines() {
        match message_break(line) {
            Some(wait) => {
                waits += usize::from(wait);
                messages.push(String::new());
            }
            None => {
                let message = messages.last_mut().expect("never empty");
                if !message.is_empty() {
                    message.push('\n');
                }
                message.push_str(line);
            }
        }
    }
    let messages = messages
        .iter()
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty())
        .collect();
    (messages, waits)
}

/// One request as a test.
fn to_test(
    request: &Request,
    dir: &Path,
    file_vars: &BTreeMap<String, String>,
    oauth: &OAuthConfigs,
) -> Result<TestCase> {
    let fill = |s: &str| fill_file_vars(s, file_vars);
    let name = request.display_name();
    if let Some(command) = &request.curl {
        let parsed = crate::curl::parse(&fill(command)).context("in its curl command")?;
        let mut case = TestCase::new(name, &parsed.method, with_query(&parsed.url, &parsed.query));
        for (k, v) in parsed.headers {
            add_header(&mut case.headers, &k, &v);
        }
        case.body = parsed.body;
        return Ok(case);
    }
    let mut url = fill(&request.url);
    let mut headers: BTreeMap<String, String> = BTreeMap::new();
    let mut graphql = false;
    let mut basic = None;
    let mut sent = None;
    let mut notes = Vec::new();
    for (k, v) in &request.headers {
        // A file variable may hold a whole header line, as REST Client fills
        // variables in before reading headers.
        let filled = fill(k);
        let (k, v) = if filled != *k && v.is_empty() && filled.contains(':') {
            let (k, v) = filled.split_once(':').unwrap_or_default();
            (k.trim().to_string(), v.trim().to_string())
        } else {
            (filled, v.clone())
        };
        let (k, v) = (&k, &v);
        if reqwest::header::HeaderName::try_from(k.as_str()).is_err() {
            let line = if v.is_empty() {
                k.clone()
            } else {
                format!("{k}: {v}")
            };
            bail!("{line:?} isn't a header: put a blank line between the headers and the body");
        }
        if let Some(pair) = basic_pair(k, v) {
            basic = Some(pair);
            continue;
        }
        if let Some(auth) = sent_auth(k, &fill(v)) {
            sent = Some(auth);
            continue;
        }
        if let Some((prefix, id)) = auth_token(k, v) {
            match oauth.get(&id) {
                Some(fields) => {
                    sent = Some(oauth_auth(&id, fields, &prefix));
                    continue;
                }
                None => notes.push(format!(
                    "{{{{$auth.token(\"{id}\")}}}}: no OAuth 2 settings called {id:?} were found \
                     (under Security, Auth in an environment of http-client.env.json)"
                )),
            }
        }
        if k.eq_ignore_ascii_case("content-length") {
            continue;
        }
        if k.eq_ignore_ascii_case("x-request-type") && v.eq_ignore_ascii_case("graphql") {
            graphql = true;
            continue;
        }
        add_header(&mut headers, k, &fill(v));
    }
    // A path with a Host header: the URL is put together from them.
    if url.starts_with('/')
        && let Some(host) = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("host"))
            .map(|(_, v)| v.clone())
    {
        let port = host.rsplit_once(':').map(|(_, p)| p);
        let scheme = if matches!(port, Some("443" | "8443")) {
            "https"
        } else {
            "http"
        };
        url = format!("{scheme}://{host}{url}");
    }
    let content_type = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        .map(|(_, v)| v.to_ascii_lowercase())
        .unwrap_or_default();
    let mut body = body_text(request, dir, &content_type)?.map(|b| fill(&b));
    // JetBrains' `GRAPHQL url` is a GraphQL request too; to a ws:// URL
    // it's a subscription.
    let graphql = graphql || request.method == "GRAPHQL";
    if graphql {
        body = body.map(|b| graphql_body(&b));
        if !headers
            .keys()
            .any(|k| k.eq_ignore_ascii_case("content-type"))
        {
            headers.insert("Content-Type".into(), "application/json".into());
        }
    }
    let socket = request.method == "WEBSOCKET" || crate::websocket::is_websocket(&url);
    let method = match request.method.as_str() {
        "WEBSOCKET" => "GET",
        "GRAPHQL" | "GRPC" => "POST",
        other => other,
    };
    // JetBrains' `GRPC host:port/package.Service/Method`: the last two
    // parts of the URL are the method to call.
    let mut grpc = None;
    if request.method == "GRPC" {
        let parts = url
            .trim_end_matches('/')
            .rsplit_once('/')
            .and_then(|(rest, method)| Some((rest.rsplit_once('/')?, method)));
        let Some(((address, service), method)) = parts.filter(|((address, _), _)| {
            !address.is_empty() && !address.ends_with('/') && !address.ends_with(':')
        }) else {
            bail!(
                "GRPC {url}: write the server, the service and the method, like GRPC localhost:50051/helloworld.Greeter/SayHello"
            );
        };
        grpc = Some(format!("{service}/{method}"));
        url = address.to_string();
    }
    let mut case = TestCase::new(name, method, url);
    if grpc.is_some() {
        // `# @proto file.proto` names the service's .proto file; with
        // none, the server is asked (reflection).
        case.proto_file = request
            .meta
            .iter()
            .find(|(k, _)| k == "proto")
            .map(|(_, path)| dir.join(fill(path.trim())));
        case.proto_paths = vec![dir.to_path_buf()];
        // Several messages (for a method that takes a stream) have
        // `===` lines between them.
        let text = body.take().unwrap_or_default();
        if text.lines().any(|line| message_break(line).is_some()) {
            case.send = split_messages(&text)
                .0
                .into_iter()
                .map(Value::from)
                .collect();
        } else if !text.trim().is_empty() {
            body = Some(text);
        }
    }
    case.grpc = grpc;
    case.is_graphql = graphql;
    let number = |key: &str| -> Result<Option<u64>> {
        let Some((_, value)) = request.meta.iter().find(|(k, _)| k == key) else {
            return Ok(None);
        };
        let n = value
            .trim()
            .parse()
            .map_err(|_| anyhow::anyhow!("# @{key} takes a whole number, not {value:?}"))?;
        Ok(Some(n))
    };
    case.wait_ms = number("wait_ms")?;
    case.receive = number("receive")?.map(|n| n as usize);
    if socket && !graphql {
        // The body is the messages to send, with `===` lines between
        // them; `=== wait-for-server` waits for an answer first.
        let (messages, waits) = split_messages(&body.take().unwrap_or_default());
        let messages: Vec<Value> = messages.into_iter().map(Value::from).collect();
        // An answer to each message (or each wait-for-server), unless
        // `# @receive` says how many.
        case.receive = case.receive.or(Some(waits.max(messages.len()).max(1)));
        case.send = messages;
    }
    case.headers = headers;
    case.body = body;
    case.basic_auth = basic;
    case.auth = sent;
    case.notes = notes;
    for (key, value) in &request.meta {
        match key.as_str() {
            "assert" => {
                let (lhs, rhs) = value.split_once(char::is_whitespace).unwrap_or((value, ""));
                let lhs = lhs.trim_end_matches(':');
                let assertion = Assertion::parse(lhs, rhs.trim())
                    .map_err(|e| anyhow::anyhow!("in @assert {value}: {e}"))?;
                case.asserts.push(assertion);
            }
            "prompt" => {
                let var = value.split_whitespace().next().unwrap_or_default();
                case.notes.push(format!(
                    "asks for {{{{{var}}}}} when sent from an editor: give it with --var {var}=..."
                ));
            }
            "no-redirect" => case
                .notes
                .push("@no-redirect: Hermetic follows redirects anyway, for now".into()),
            _ => {}
        }
    }
    // JetBrains' scripts: `< {% %}` before the request, `> {% %}` (or
    // `> handler.js`) after the response.
    if let Some(code) = request.pre_script.as_ref().filter(|c| !c.trim().is_empty()) {
        case.scripts.pre.push(Script::new(code.clone(), ""));
    }
    if let Some(code) = request.handler.as_ref().filter(|c| !c.trim().is_empty()) {
        case.scripts.post.push(Script::new(code.clone(), ""));
    }
    for extra in &request.extras {
        let Some(file) = extra.strip_prefix("> ").map(str::trim) else {
            continue;
        };
        if file.starts_with("{%") {
            continue;
        }
        let path = dir.join(file);
        match std::fs::read_to_string(&path) {
            Ok(code) => case.scripts.post.push(Script::new(code, file)),
            Err(e) => case
                .notes
                .push(format!("its response handler {file} can't be read: {e}")),
        }
    }
    Ok(case)
}

/// `Authorization: Basic user password` or `Basic user:password`, which
/// REST Client and JetBrains encode before sending. (Base64 has neither a
/// space nor a colon, so an encoded value is left as it is.)
pub fn basic_pair(name: &str, value: &str) -> Option<(String, String)> {
    if !name.eq_ignore_ascii_case("authorization") {
        return None;
    }
    let (scheme, rest) = value.trim().split_once(char::is_whitespace)?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let rest = rest.trim();
    let (user, password) = rest
        .split_once(char::is_whitespace)
        .or_else(|| rest.split_once(':'))?;
    Some((user.to_string(), password.trim().to_string()))
}

/// `Authorization: Digest user password` (REST Client, JetBrains) or
/// `Authorization: AWS id secret [token:..] [region:..] [service:..]`
/// (REST Client): auth done as the request is sent. A header that is
/// already the finished thing (`Digest username="ada", ...`) is not one.
pub fn sent_auth(name: &str, value: &str) -> Option<crate::auth::Auth> {
    if !name.eq_ignore_ascii_case("authorization") {
        return None;
    }
    let (scheme, rest) = value.trim().split_once(char::is_whitespace)?;
    let mut parts = rest.split_whitespace();
    let (first, second) = (parts.next()?, parts.next()?);
    if scheme.eq_ignore_ascii_case("digest") {
        if first.contains('=') || parts.next().is_some() {
            return None;
        }
        return Some(crate::auth::Auth::Digest {
            username: first.to_string(),
            password: second.to_string(),
        });
    }
    if scheme.eq_ignore_ascii_case("aws") {
        let mut aws = crate::auth::AwsV4 {
            access_key_id: first.to_string(),
            secret_access_key: second.to_string(),
            ..Default::default()
        };
        for part in parts {
            match part.split_once(':')? {
                ("token", v) => aws.session_token = v.to_string(),
                ("region", v) => aws.region = v.to_string(),
                ("service", v) => aws.service = v.to_string(),
                _ => return None,
            }
        }
        return Some(crate::auth::Auth::AwsV4(aws));
    }
    None
}

/// `Authorization: Bearer {{$auth.token("id")}}` (JetBrains): the words
/// before the token and the id of the OAuth 2 settings.
fn auth_token(name: &str, value: &str) -> Option<(String, String)> {
    if !name.eq_ignore_ascii_case("authorization") {
        return None;
    }
    let (prefix, rest) = value.trim().split_once("{{")?;
    let inner = rest.strip_suffix("}}")?.trim();
    let id = inner
        .strip_prefix("$auth.token(")?
        .strip_suffix(')')?
        .trim()
        .trim_matches(['"', '\'']);
    (!id.is_empty()).then(|| (prefix.trim().to_string(), id.to_string()))
}

/// OAuth 2 settings by id, as JetBrains keeps them in an environment:
/// the fields any environment sets for that id.
type OAuthConfigs = BTreeMap<String, std::collections::BTreeSet<&'static str>>;

/// JetBrains' names for OAuth 2 settings, and Hermetic's (Bruno's).
const OAUTH_KEYS: [(&str, &str); 11] = [
    ("Grant Type", "grant_type"),
    ("Auth URL", "authorization_url"),
    ("Token URL", "access_token_url"),
    ("Redirect URL", "callback_url"),
    ("Client ID", "client_id"),
    ("Client Secret", "client_secret"),
    ("Scope", "scope"),
    ("Username", "username"),
    ("Password", "password"),
    ("State", "state"),
    ("PKCE", "pkce"),
];

/// The variable holding one field of the OAuth 2 settings called `id`.
fn oauth_var(id: &str, field: &str) -> String {
    let id: String = id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    format!("auth.{id}.{field}")
}

/// The auth for `{{$auth.token("id")}}`: each field is the environment's.
fn oauth_auth(
    id: &str,
    fields: &std::collections::BTreeSet<&'static str>,
    prefix: &str,
) -> crate::auth::Auth {
    let get = |field: &str| {
        if fields.contains(field) {
            format!("{{{{{}}}}}", oauth_var(id, field))
        } else {
            String::new()
        }
    };
    crate::auth::Auth::OAuth2(Box::new(crate::auth::OAuth2 {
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
        token_placement: String::new(),
        token_header_prefix: prefix.to_string(),
    }))
}

/// One environment's OAuth 2 settings (`Security` > `Auth` > id), as
/// variables: `auth.ID.client_id` and so on. Values may use the
/// environment's own variables.
fn oauth_vars(
    values: &serde_json::Map<String, Value>,
    known: &Vars,
    configs: &mut OAuthConfigs,
) -> Vars {
    let mut out = Vars::new();
    let Some(Value::Object(all)) = values.get("Security").and_then(|s| s.get("Auth")) else {
        return out;
    };
    for (id, config) in all {
        let kind = config.get("Type").and_then(Value::as_str);
        if !config.is_object() || kind.is_some_and(|t| !t.eq_ignore_ascii_case("oauth2")) {
            continue;
        }
        let fields = configs.entry(id.clone()).or_default();
        let text = |key: &str| -> Option<String> {
            let text = match config.get(key)? {
                Value::String(s) => s.clone(),
                Value::Null => return None,
                other => other.to_string(),
            };
            Some(vars::render(&text, known).unwrap_or(text))
        };
        let mut set = |field: &'static str, value: String| {
            fields.insert(field);
            out.insert(oauth_var(id, field), Value::from(value));
        };
        for (theirs, ours) in OAUTH_KEYS {
            let Some(value) = text(theirs) else { continue };
            let value = match ours {
                "grant_type" => value.trim().to_ascii_lowercase().replace([' ', '-'], "_"),
                // `true`, or a table of PKCE settings: on either way.
                "pkce" => (value != "false").to_string(),
                _ => value,
            };
            set(ours, value);
        }
        // How the client's id and secret reach the token URL: as Basic
        // auth unless it says otherwise (or there is no secret).
        let placement = match text("Client Credentials").as_deref() {
            Some("in body" | "none") => "body",
            Some(_) => "basic_auth_header",
            None if text("Client Secret").is_some_and(|s| !s.is_empty()) => "basic_auth_header",
            None => "body",
        };
        set("credentials_placement", placement.to_string());
    }
    out
}

/// Headers given twice are joined, with `;` for cookies and `,` otherwise.
fn add_header(headers: &mut BTreeMap<String, String>, name: &str, value: &str) {
    if let Some((key, old)) = headers
        .iter_mut()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
    {
        let joiner = if key.eq_ignore_ascii_case("cookie") {
            ";"
        } else {
            ","
        };
        old.push_str(joiner);
        old.push_str(value);
    } else {
        headers.insert(name.to_string(), value.to_string());
    }
}

/// Loads a `.http` or `.rest` file to run.
pub fn load(path: &Path) -> Result<TestFile> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("could not read {}", path.display()))?;
    load_text(path, &text)
}

/// Loads requests from `text`, standing in for what's at `path` (whose
/// folder is where body files, `.env` and environments are found).
pub fn load_text(path: &Path, text: &str) -> Result<TestFile> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let file = HttpFile::parse(text);
    if file.requests.is_empty() {
        bail!("no requests found in {}", path.display());
    }
    let mut notes = Vec::new();
    let mut vars = match nearest(dir, ".env") {
        Some(path) => crate::bruno::dot_env(&path)?,
        None => Vars::new(),
    };
    let (shared, env, oauth) = environments(dir, &vars, &mut notes)?;
    let file_vars = resolved_file_vars(&file.vars);
    let mut tests = Vec::new();
    for request in &file.requests {
        let case = to_test(request, dir, &file_vars, &oauth)
            .with_context(|| format!("in the request on line {}", request.line))?;
        tests.push(case);
    }
    link_references(&file, &mut tests, &mut notes);
    for case in &tests {
        for note in &case.notes {
            notes.push(format!("{}: {note}", case.name));
        }
    }
    vars.extend(shared);
    let mut out = TestFile::from_parts(vars, env, tests)?;
    out.notes = notes;
    Ok(out)
}

/// `api.http#2`: the second request in `api.http`, as the app names one.
/// Gives the file and the request's index (from 0).
pub fn split_request_path(path: &str) -> Option<(PathBuf, usize)> {
    let (file, n) = path.rsplit_once('#')?;
    let n: usize = n.parse().ok()?;
    let file = PathBuf::from(file);
    (is_http(&file) && n >= 1).then_some((file, n - 1))
}

/// The app's name for request `index` (from 0) of `file`.
pub fn request_path(file: &Path, index: usize) -> String {
    format!("{}#{}", file.display(), index + 1)
}

/// Folders not to look in for `.http` files.
fn skipped(dir: &Path) -> bool {
    let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    name.starts_with('.')
        || matches!(
            name,
            "node_modules" | "target" | "dist" | "build" | "bin" | "obj"
        )
}

/// The `.http` files in `dir` and the folders below it, in order.
pub fn files_in(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();
    let (dirs, files): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| p.is_dir());
    out.extend(files.into_iter().filter(|p| is_http(p)));
    for sub in dirs {
        if !skipped(&sub) {
            out.extend(files_in(&sub));
        }
    }
    out
}

/// The folders and `.http` files under `root`, each file a folder of its
/// requests, for the app's sidebar.
pub fn tree(root: &Path) -> Result<crate::bruno::Node> {
    let name = root
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    Ok(dir_node(root, name).unwrap_or(crate::bruno::Node {
        name: String::new(),
        path: root.to_path_buf(),
        kind: "folder",
        method: None,
        children: Vec::new(),
    }))
}

fn dir_node(dir: &Path, name: String) -> Option<crate::bruno::Node> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    paths.sort();
    let mut children = Vec::new();
    for path in paths.iter().filter(|p| p.is_dir() && !skipped(p)) {
        let sub = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if let Some(node) = dir_node(path, sub) {
            children.push(node);
        }
    }
    for path in paths.iter().filter(|p| p.is_file() && is_http(p)) {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let requests = HttpFile::parse(&text)
            .requests
            .iter()
            .enumerate()
            .map(|(i, r)| crate::bruno::Node {
                name: r.display_name(),
                path: PathBuf::from(request_path(path, i)),
                kind: "request",
                method: Some(r.method.clone()),
                children: Vec::new(),
            })
            .collect();
        children.push(crate::bruno::Node {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            path: path.clone(),
            kind: "folder",
            method: None,
            children: requests,
        });
    }
    (!children.is_empty()).then(|| crate::bruno::Node {
        name,
        path: dir.to_path_buf(),
        kind: "folder",
        method: None,
        children,
    })
}

/// Every `.http` file in a folder (and the folders below it), as one run:
/// test names start with the file's name.
pub fn load_dir(dir: &Path) -> Result<TestFile> {
    let files = files_in(dir);
    if files.is_empty() {
        bail!("no .http files in {}", dir.display());
    }
    let mut tests = Vec::new();
    let mut vars = Vars::new();
    let mut env: BTreeMap<String, Vars> = BTreeMap::new();
    let mut notes = Vec::new();
    for path in &files {
        let file = load(path).with_context(|| format!("in {}", path.display()))?;
        let label = crate::toml_collection::label(path, dir);
        for (k, v) in file.vars {
            vars.entry(k).or_insert(v);
        }
        for (name, values) in file.env {
            let slot = env.entry(name).or_default();
            for (k, v) in values {
                slot.entry(k).or_insert(v);
            }
        }
        notes.extend(file.notes.into_iter().map(|n| format!("{label}: {n}")));
        for mut case in file.tests {
            case.name = format!("{label} / {}", case.name);
            tests.push(case);
        }
    }
    let mut out = TestFile::from_parts(vars, env, tests)?;
    out.notes = notes;
    Ok(out)
}

/// True for a folder with `.http` files in it or below it.
pub fn is_http_folder(path: &Path) -> bool {
    path.is_dir() && !files_in(path).is_empty()
}

/// `{{login.response.body.$.token}}`: the request named `login` saves that
/// value for the requests after it.
fn link_references(file: &HttpFile, tests: &mut [TestCase], notes: &mut Vec<String>) {
    let mut wanted = Vec::new();
    for case in tests.iter() {
        let mut texts: Vec<&str> = vec![&case.url];
        texts.extend(case.headers.values().map(String::as_str));
        texts.extend(case.body.as_deref());
        for text in texts {
            for name in vars::placeholders(text) {
                if let Some((request, rest)) = vars::response_reference(name) {
                    wanted.push((name.to_string(), request.to_string(), rest.to_string()));
                }
            }
        }
    }
    for (full, request, rest) in wanted {
        let Some(at) = file
            .requests
            .iter()
            .position(|r| r.name.as_deref() == Some(request.as_str()))
        else {
            continue; // "not set", when it's checked
        };
        match Expr::parse_reference(&rest) {
            Some(expr) => {
                tests[at].save_from.insert(full, expr);
            }
            None => {
                let note = format!(
                    "{{{{{full}}}}} can't be read yet (Hermetic reads response.body.$.path with \
                     JSONPath keys and indexes, response.body.* and response.headers.Name)"
                );
                if !notes.contains(&note) {
                    notes.push(note);
                }
            }
        }
    }
}

/// Environments: `http-client.env.json` with `http-client.private.env.json`
/// (JetBrains), and `rest-client.environmentVariables` in
/// `.vscode/settings.json` (REST Client), the nearest of each in this folder
/// or one above it. Gives the shared variables (`$shared`) and the rest.
fn environments(
    dir: &Path,
    dot_env: &Vars,
    notes: &mut Vec<String>,
) -> Result<(Vars, BTreeMap<String, Vars>, OAuthConfigs)> {
    let mut found: BTreeMap<String, serde_json::Map<String, Value>> = BTreeMap::new();
    let mut add = |all: &serde_json::Map<String, Value>| {
        for (env, values) in all {
            if let Value::Object(values) = values {
                found.entry(env.clone()).or_default().extend(values.clone());
            }
        }
    };
    for name in ["http-client.env.json", "http-client.private.env.json"] {
        if let Some(path) = nearest(dir, name) {
            let text = std::fs::read_to_string(&path)?;
            let value: Value = serde_json::from_str(&strip_jsonc(&text))
                .with_context(|| format!("could not read {}", path.display()))?;
            if let Value::Object(all) = value {
                add(&all);
            }
        }
    }
    if let Some(path) = nearest(dir, ".vscode/settings.json") {
        let text = std::fs::read_to_string(&path)?;
        let value: Value = serde_json::from_str(&strip_jsonc(&text))
            .with_context(|| format!("could not read {}", path.display()))?;
        if let Some(Value::Object(all)) = value.get("rest-client.environmentVariables") {
            add(all);
        }
    }

    let as_vars = |values: &serde_json::Map<String, Value>| -> Vars {
        values
            .iter()
            // Settings like JetBrains' SSLConfiguration aren't variables.
            .filter(|(_, v)| !v.is_object() && !v.is_array())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    };
    let shared = found
        .remove("$shared")
        .map(|v| as_vars(&v))
        .unwrap_or_default();
    let mut envs = BTreeMap::new();
    let mut oauth = OAuthConfigs::new();
    for (name, values) in &found {
        let mut vars = as_vars(values);
        for value in vars.values_mut() {
            *value = env_value(value, name, &shared, dot_env, notes);
        }
        // JetBrains' OAuth 2 settings, for `{{$auth.token("id")}}`.
        let mut known = shared.clone();
        known.extend(dot_env.clone());
        known.extend(vars.clone());
        vars.extend(oauth_vars(values, &known, &mut oauth));
        envs.insert(name.clone(), vars);
    }
    // An environment that has the settings has every field of them.
    for vars in envs.values_mut() {
        for (id, fields) in &oauth {
            if fields.iter().any(|f| vars.contains_key(&oauth_var(id, f))) {
                for field in fields {
                    vars.entry(oauth_var(id, field)).or_insert(Value::from(""));
                }
            }
        }
    }
    let shared: Vars = shared
        .iter()
        .map(|(k, v)| (k.clone(), env_value(v, "$shared", &shared, dot_env, notes)))
        .collect();
    Ok((shared, envs, oauth))
}

/// An environment's value with `{{$shared name}}`, `{{$processEnv X}}` and
/// `{{$dotenv X}}` filled in once, when the file is loaded.
fn env_value(
    value: &Value,
    env: &str,
    shared: &Vars,
    dot_env: &Vars,
    notes: &mut Vec<String>,
) -> Value {
    let Some(text) = value.as_str().filter(|t| t.contains("{{")) else {
        return value.clone();
    };
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(len) = after.find("}}") else { break };
        let inner = after[..len].trim();
        out.push_str(&rest[..start]);
        let filled = if let Some(name) = inner.strip_prefix("$shared ") {
            shared
                .get(name.trim())
                .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
        } else if inner.starts_with("$processEnv") || inner.starts_with("$dotenv") {
            match crate::dynamic::value(inner, dot_env) {
                Some(Ok(v)) => v.as_str().map(str::to_string),
                Some(Err(e)) => {
                    notes.push(format!("in the {env} environment: {e:#}"));
                    None
                }
                None => None,
            }
        } else {
            None
        };
        match filled {
            Some(text) => out.push_str(&text),
            None => out.push_str(&rest[start..start + 2 + len + 2]),
        }
        rest = &after[len + 2..];
    }
    out.push_str(rest);
    Value::from(out)
}

/// The file at `name` in `dir` or the nearest folder above it, stopping at
/// the top of a git repository.
fn nearest(dir: &Path, name: &str) -> Option<PathBuf> {
    let start = dir.canonicalize().ok()?;
    for folder in start.ancestors() {
        let path = folder.join(name);
        if path.is_file() {
            return Some(path);
        }
        if folder.join(".git").exists() {
            break;
        }
    }
    None
}

/// JSON with comments and trailing commas (as VS Code's settings are) as
/// plain JSON.
fn strip_jsonc(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '"' {
            out.push(c);
            i += 1;
            while i < chars.len() {
                out.push(chars[i]);
                if chars[i] == '\\' && i + 1 < chars.len() {
                    out.push(chars[i + 1]);
                    i += 2;
                    continue;
                }
                i += 1;
                if chars[i - 1] == '"' {
                    break;
                }
            }
        } else if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i += 2;
        } else if c == ',' {
            let next = chars[i + 1..].iter().find(|c| !c.is_whitespace());
            if !matches!(next, Some('}' | ']')) {
                out.push(c);
            }
            i += 1;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"@base = {{host}}/api
@user = ada lovelace
@accept = Accept: text/html

### Log in
# @name login
# @assert res.status eq 200
POST {{base}}/login HTTP/1.1
Content-Type: application/json
# a comment in the headers
Content-Length: 99

{
  "user": "{{user}}"
}

> {% client.global.set("auth", response.body.token);
  client.log("ok"); %}

###
GET {{base}}/search
    ?q={{%user}}
    &page=2
Authorization: Bearer {{login.response.body.$.token}}
Accept: text/plain
{{accept}}

### Upload
POST /upload
Host: example.com:8443
Content-Type: application/x-www-form-urlencoded

a=1
&b=2
"#;

    #[test]
    fn reads_requests() {
        let file = HttpFile::parse(FILE);
        assert_eq!(
            file.vars[..2],
            [
                ("base".into(), "{{host}}/api".into()),
                ("user".into(), "ada lovelace".into())
            ]
        );
        assert_eq!(file.requests.len(), 3);
        let login = &file.requests[0];
        assert_eq!(login.name.as_deref(), Some("login"));
        assert_eq!(login.title, "Log in");
        assert_eq!(login.method, "POST");
        assert_eq!(login.url, "{{base}}/login");
        assert_eq!(login.line, 8);
        assert_eq!(login.headers.len(), 2);
        assert_eq!(login.body, vec!["{", "  \"user\": \"{{user}}\"", "}"]);
        assert_eq!(login.extras.len(), 1);
        assert!(login.extras[0].ends_with("%}"));
        let search = &file.requests[1];
        assert_eq!(search.url, "{{base}}/search?q={{%user}}&page=2");
        assert_eq!(search.display_name(), "GET {{base}}/search");
        assert_eq!(file.requests[2].display_name(), "Upload");
    }

    #[test]
    fn makes_tests() {
        let dir = std::env::temp_dir();
        let file = load_text(&dir.join("x.http"), FILE).unwrap();
        let [login, search, upload] = &file.tests[..] else {
            panic!()
        };
        assert_eq!(login.name, "login");
        assert_eq!(login.url, "{{host}}/api/login");
        assert_eq!(
            login.body.as_deref(),
            Some("{\n  \"user\": \"ada lovelace\"\n}")
        );
        assert!(!login.headers.contains_key("Content-Length"));
        assert_eq!(login.asserts.len(), 1);
        assert!(login.save_from.contains_key("login.response.body.$.token"));
        assert_eq!(search.url, "{{host}}/api/search?q=ada%20lovelace&page=2");
        assert_eq!(search.headers["Accept"], "text/plain,text/html");
        assert_eq!(upload.url, "https://example.com:8443/upload");
        assert_eq!(upload.body.as_deref(), Some("a=1&b=2"));
        assert_eq!(
            login.scripts.post.len(),
            1,
            "the handler runs after the response"
        );
    }

    #[test]
    fn auth_headers() {
        use crate::auth::Auth;
        let auth = |value: &str| sent_auth("Authorization", value);
        assert_eq!(
            auth("Digest ada {{pw}}"),
            Some(Auth::Digest {
                username: "ada".into(),
                password: "{{pw}}".into()
            })
        );
        // A finished Digest header, or AWS's own, is sent as it is.
        assert_eq!(auth("Digest username=\"ada\", realm=\"x\""), None);
        assert_eq!(auth("AWS4-HMAC-SHA256 Credential=a/b, Signature=c"), None);
        assert_eq!(auth("AWS AKID:signature"), None);
        assert_eq!(auth("Bearer abc def"), None);
        let Some(Auth::AwsV4(aws)) = auth("AWS AKID {{key}} token:tok region:eu-west-2 service:s3")
        else {
            panic!()
        };
        assert_eq!(
            (
                aws.access_key_id.as_str(),
                aws.secret_access_key.as_str(),
                aws.session_token.as_str(),
                aws.region.as_str(),
                aws.service.as_str()
            ),
            ("AKID", "{{key}}", "tok", "eu-west-2", "s3")
        );
        assert_eq!(
            auth_token("authorization", "Bearer {{$auth.token(\"my-app\")}}"),
            Some(("Bearer".to_string(), "my-app".to_string()))
        );
        assert_eq!(auth_token("Authorization", "Bearer {{token}}"), None);

        // Settings nobody has: said, and the header is left.
        let file = load_text(
            Path::new("/nowhere/x.http"),
            "GET http://x\nAuthorization: Bearer {{$auth.token(\"gone\")}}\n",
        )
        .unwrap();
        assert!(file.notes[0].contains("no OAuth 2 settings called \"gone\""));
        assert!(file.tests[0].auth.is_none());
    }

    #[test]
    fn grpc_requests() {
        let text = "# @proto api/hello.proto\nGRPC localhost:50051/hello.Greeter/SayHello\nx-token: t0k\n\n{\n  \"name\": \"Ada\"\n}\n\n###\n# @receive 2\nGRPC grpcs://{{host}}/hello.Greeter/Chat\n\n{\"name\": \"Ada\"}\n===\n{\"name\": \"Grace\"}\n\n###\nGRPC {{host}}/hello.Greeter/Empty\n";
        let file = load_text(Path::new("/nowhere/x.http"), text).unwrap();
        let hello = &file.tests[0];
        assert_eq!(hello.url, "localhost:50051");
        assert_eq!(hello.grpc.as_deref(), Some("hello.Greeter/SayHello"));
        assert_eq!(
            hello.proto_file.as_deref(),
            Some(Path::new("/nowhere/api/hello.proto"))
        );
        assert_eq!(hello.headers["x-token"], "t0k");
        assert_eq!(hello.body.as_deref(), Some("{\n  \"name\": \"Ada\"\n}"));
        assert!(hello.send.is_empty());

        let chat = &file.tests[1];
        assert_eq!(chat.url, "grpcs://{{host}}");
        assert_eq!(chat.grpc.as_deref(), Some("hello.Greeter/Chat"));
        assert_eq!(
            chat.send,
            [
                Value::from("{\"name\": \"Ada\"}"),
                Value::from("{\"name\": \"Grace\"}")
            ]
        );
        assert_eq!((chat.receive, chat.proto_file.as_ref()), (Some(2), None));

        let empty = &file.tests[2];
        assert_eq!(empty.url, "{{host}}");
        assert!(empty.body.is_none() && empty.send.is_empty());

        for bad in [
            "GRPC localhost:50051\n",
            "GRPC grpc://localhost:50051/SayHello\n",
        ] {
            let err = load_text(Path::new("/nowhere/x.http"), bad).unwrap_err();
            assert!(
                format!("{err:#}").contains("the service and the method"),
                "{err:#}"
            );
        }
    }

    #[test]
    fn websocket_and_graphql_requests() {
        let text = "# @wait_ms 2000\nWEBSOCKET ws://localhost:3000/chat\nAuthorization: Bearer {{token}}\n\n{\n  \"join\": \"lobby\"\n}\n=== wait-for-server\n=== wait-for-server\nhello\n===\nbye\n\n###\nGRAPHQL http://localhost:3000/graphql\n\nquery Me { me { id } }\n\n###\n# @receive 3\nGRAPHQL ws://localhost:3000/graphql\n\nsubscription { ticks }\n";
        let file = load_text(Path::new("/nowhere/x.http"), text).unwrap();
        let chat = &file.tests[0];
        assert_eq!(chat.method().unwrap(), "GET");
        assert_eq!(
            chat.send,
            vec![
                Value::from("{\n  \"join\": \"lobby\"\n}"),
                Value::from("hello"),
                Value::from("bye")
            ]
        );
        // An answer to each of the three messages, within 2 seconds.
        assert_eq!((chat.receive, chat.wait_ms), (Some(3), Some(2000)));
        assert!(chat.body.is_none() && !chat.is_graphql);

        let query = &file.tests[1];
        assert_eq!(query.method().unwrap(), "POST");
        assert!(query.is_graphql && query.send.is_empty());
        assert_eq!(query.headers["Content-Type"], "application/json");
        assert!(
            query
                .body
                .as_deref()
                .unwrap()
                .contains("\"operationName\":\"Me\"")
        );

        let ticks = &file.tests[2];
        assert!(ticks.is_graphql && ticks.send.is_empty());
        assert_eq!(ticks.receive, Some(3));

        let err = load_text(
            Path::new("/nowhere/x.http"),
            "# @receive two\nWEBSOCKET ws://x\n",
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("whole number"), "{err:#}");
    }

    #[test]
    fn graphql_and_curl() {
        let text = "POST https://api.test/graphql\nX-Request-Type: GraphQL\nContent-Type: application/json\n\nquery Users($n: Int) {\n  users(first: $n) { id }\n}\n\n{\"n\": {{count}}}\n\n###\ncurl -X PUT 'https://api.test/x?a=1' \\\n  -H 'X-A: b' --data '{\"k\":1}'\n";
        let file = load_text(Path::new("x.http"), text).unwrap();
        let body = file.tests[0].body.clone().unwrap();
        assert!(
            !file.tests[0]
                .headers
                .keys()
                .any(|k| k.eq_ignore_ascii_case("x-request-type"))
        );
        assert_eq!(
            body,
            "{\"query\":\"query Users($n: Int) {\\n  users(first: $n) { id }\\n}\",\"operationName\":\"Users\",\"variables\":{\"n\": {{count}}}}"
        );
        let curl = &file.tests[1];
        assert_eq!(curl.method().unwrap(), "PUT");
        assert_eq!(curl.url, "https://api.test/x?a=1");
        assert_eq!(curl.headers["X-A"], "b");
        assert_eq!(curl.body.as_deref(), Some("{\"k\":1}"));
    }

    #[test]
    fn a_missing_blank_line_is_explained() {
        let err = load_text(
            Path::new("x.http"),
            "PUT /x\nHost: a.test\n{\n  \"a\": 1\n}\n",
        )
        .unwrap_err();
        assert!(
            format!("{err:#}").contains("put a blank line between the headers and the body"),
            "{err:#}"
        );
    }

    #[test]
    fn basic_auth_is_encoded() {
        let file = load_text(Path::new("x.http"), "GET https://a.test\nAuthorization: Basic ada {{pw}}\n###\nGET https://a.test\nAuthorization: Basic YWRhOnB3\n").unwrap();
        assert_eq!(
            file.tests[0].basic_auth,
            Some(("ada".into(), "{{pw}}".into()))
        );
        assert!(file.tests[0].headers.is_empty());
        assert_eq!(file.tests[1].headers["Authorization"], "Basic YWRhOnB3");
    }

    #[test]
    fn plain_request_lines() {
        assert_eq!(
            request_line("https://a.test"),
            ("GET".into(), "https://a.test".into())
        );
        assert_eq!(
            request_line("delete /x HTTP/2"),
            ("DELETE".into(), "/x".into())
        );
        let file = HttpFile::parse("###\n\n###\n# only a comment\n###\nhttps://a.test\n###\n");
        assert_eq!(file.requests.len(), 1);
    }

    #[test]
    fn file_variables_chain_and_escape() {
        let vars = resolved_file_vars(&[
            ("a".into(), "{{b}}-x".into()),
            ("b".into(), "{{c}}".into()),
            ("c".into(), "1".into()),
            ("loop".into(), "{{loop}}".into()),
        ]);
        assert_eq!(vars["a"], "1-x");
        assert_eq!(vars["loop"], "{{loop}}");
        assert_eq!(unescape(r"a\nb\\c"), "a\nb\\c");
    }

    #[test]
    fn environments_from_both_tools() {
        let dir = std::env::temp_dir().join(format!("hermetic-http-env-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".vscode")).unwrap();
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(
            dir.join("http-client.env.json"),
            r#"{"dev": {"host": "http://localhost:1", "port": 1, "SSLConfiguration": {}}}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("http-client.private.env.json"),
            r#"{"dev": {"token": "t"}}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join(".vscode/settings.json"),
            "{\n  // REST Client\n  \"rest-client.environmentVariables\": {\n    \"$shared\": {\"v\": \"1\",},\n    \"prod\": {\"host\": \"https://{{$shared v}}.test\", \"key\": \"{{$dotenv KEY}}\"},\n  },\n}",
        )
        .unwrap();
        std::fs::write(dir.join(".env"), "KEY=secret\n").unwrap();
        std::fs::create_dir_all(dir.join("api")).unwrap();
        let file = load_text(&dir.join("api/x.http"), "GET {{host}}/\n").unwrap();
        assert_eq!(file.vars["v"], "1");
        assert_eq!(file.env["dev"]["host"], "http://localhost:1");
        assert_eq!(file.env["dev"]["token"], "t");
        assert!(!file.env["dev"].contains_key("SSLConfiguration"));
        assert_eq!(file.env["prod"]["host"], "https://1.test");
        assert_eq!(file.env["prod"]["key"], "secret");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `.http` files from other projects (HTTP_CORPUS, a folder of them):
    /// each one reads, and loads unless it needs a file that isn't there.
    #[test]
    fn corpus_loads() {
        let Ok(dir) = std::env::var("HTTP_CORPUS") else {
            return;
        };
        let (mut loaded, mut requests, mut total) = (0, 0, 0);
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            total += 1;
            let parsed = HttpFile::parse(&text);
            match load_text(&path, &text) {
                Ok(file) => {
                    loaded += 1;
                    requests += file.tests.len();
                    assert_eq!(file.tests.len(), parsed.requests.len());
                }
                Err(e) => eprintln!("{}: {e:#}", path.display()),
            }
        }
        eprintln!("{loaded} of {total} files load, {requests} requests");
    }

    #[test]
    fn folders_of_files() {
        let dir = std::env::temp_dir().join(format!("hermetic-http-tree-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("users")).unwrap();
        std::fs::create_dir_all(dir.join("node_modules")).unwrap();
        std::fs::write(dir.join("health.http"), "GET https://a.test/health\n").unwrap();
        std::fs::write(
            dir.join("users/users.http"),
            "### List\nGET https://a.test/u\n###\nPOST https://a.test/u\n",
        )
        .unwrap();
        std::fs::write(dir.join("node_modules/x.http"), "GET https://a.test\n").unwrap();
        let tree = tree(&dir).unwrap();
        let names: Vec<&str> = tree.children.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["users", "health.http"]);
        let users = &tree.children[0].children[0];
        assert_eq!(users.children[0].name, "List");
        assert_eq!(
            users.children[1].path,
            PathBuf::from(format!("{}#2", dir.join("users/users.http").display()))
        );
        let (file, index) = split_request_path(&users.children[1].path.to_string_lossy()).unwrap();
        assert_eq!((file, index), (dir.join("users/users.http"), 1));
        let all = load_dir(&dir).unwrap();
        let names: Vec<&str> = all.tests.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "health.http / GET https://a.test/health",
                "users/users.http / List",
                "users/users.http / POST https://a.test/u"
            ]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn jsonc() {
        let text = "{\"a\": \"x // not a comment\", /* c */ \"b\": [1,2,],}";
        let v: Value = serde_json::from_str(&strip_jsonc(text)).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"a": "x // not a comment", "b": [1, 2]})
        );
    }
}
