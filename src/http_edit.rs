//! Editing one request of a `.http` file in the app's editor, which shows
//! Bruno's tabs: [`read`] gives the request as a [`BruRequest`], and
//! [`apply`] puts an edited one back, rewriting only the parts that changed
//! (the request line, the headers, the body, the comments above it, a
//! JetBrains script), so the rest of the file stays as it was.
//!
//! How the tabs map onto the file:
//!
//! - **Params**: the URL's query string.
//! - **Headers**: header lines; a header switched off is commented out
//!   (`# Name: value`), the way people switch one off by hand.
//! - **Auth**: an `Authorization: Bearer ...` or `Basic user password`
//!   header.
//! - **Body**: the body, its mode from `Content-Type` (and
//!   `X-Request-Type: GraphQL`); changing the mode sets that header.
//! - **Assert**: `# @assert` lines (`# @assert-off` for one switched off).
//! - **Script**: JetBrains' `< {% %}` and `> {% %}` scripts.
//! - **Docs**: the plain comment lines just above the request.
//! - The name: `# @name` if there is one, else the text after `###`.

use std::ops::Range;

use anyhow::{Result, bail};

use crate::bruno_edit::{BruRequest, Kv, has_descriptions};
use crate::http_file::{self, HttpFile, Request};

fn kv(name: &str, value: &str, enabled: bool) -> Kv {
    Kv {
        name: name.to_string(),
        value: value.to_string(),
        enabled,
        description: String::new(),
    }
}

/// The body mode Bruno's editor shows for these headers.
fn body_mode(request: &Request) -> &'static str {
    let header = |name: &str| {
        request
            .header_rows
            .iter()
            .find(|(k, _, on)| *on && k.eq_ignore_ascii_case(name))
            .map(|(_, v, _)| v.to_ascii_lowercase())
            .unwrap_or_default()
    };
    if request.body.is_empty() {
        return "none";
    }
    if header("x-request-type") == "graphql" || request.method == "GRAPHQL" {
        return "graphql";
    }
    let ct = header("content-type");
    if ct.contains("json") {
        "json"
    } else if ct.contains("xml") {
        "xml"
    } else if ct.starts_with("application/x-www-form-urlencoded") {
        "formUrlEncoded"
    } else if ct.starts_with("multipart/") {
        "multipartForm"
    } else {
        "text"
    }
}

/// The URL's query string as rows.
fn query_rows(url: &str) -> Vec<Kv> {
    let Some((_, query)) = url.split_once('?') else {
        return Vec::new();
    };
    let query = query.split('#').next().unwrap_or_default();
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            kv(k, v, true)
        })
        .collect()
}

/// One request of the file as the editor shows it.
pub fn read(request: &Request) -> BruRequest {
    let mode = body_mode(request);
    let mut headers = Vec::new();
    let (mut auth_mode, mut auth) = ("none".to_string(), Vec::new());
    for (name, value, on) in &request.header_rows {
        if *on && auth_mode == "none" && name.eq_ignore_ascii_case("authorization") {
            if let Some((user, password)) = http_file::basic_pair(name, value) {
                auth_mode = "basic".into();
                auth = vec![kv("username", &user, true), kv("password", &password, true)];
                continue;
            }
            match http_file::sent_auth(name, value) {
                Some(crate::auth::Auth::Digest { username, password }) => {
                    auth_mode = "digest".into();
                    auth = vec![
                        kv("username", &username, true),
                        kv("password", &password, true),
                    ];
                    continue;
                }
                Some(crate::auth::Auth::AwsV4(aws)) => {
                    auth_mode = "awsv4".into();
                    auth = vec![
                        kv("accessKeyId", &aws.access_key_id, true),
                        kv("secretAccessKey", &aws.secret_access_key, true),
                        kv("sessionToken", &aws.session_token, true),
                        kv("service", &aws.service, true),
                        kv("region", &aws.region, true),
                    ];
                    continue;
                }
                _ => {}
            }
            if let Some(token) = value
                .trim()
                .strip_prefix("Bearer ")
                .or_else(|| value.trim().strip_prefix("bearer "))
            {
                auth_mode = "bearer".into();
                auth = vec![kv("token", token.trim(), true)];
                continue;
            }
        }
        headers.push(kv(name, value, *on));
    }
    let text = request.body.join("\n");
    let (body, graphql_vars, form) = match mode {
        "graphql" => match text.split_once("\n\n") {
            Some((query, vars)) => (query.to_string(), vars.trim().to_string(), Vec::new()),
            None => (text, String::new(), Vec::new()),
        },
        "formUrlEncoded" => {
            let joined: String = request
                .body
                .iter()
                .map(|l| l.trim())
                .collect::<Vec<_>>()
                .join("&");
            let rows = joined
                .split('&')
                .filter(|p| !p.is_empty())
                .map(|p| {
                    let (k, v) = p.split_once('=').unwrap_or((p, ""));
                    kv(k, v, true)
                })
                .collect();
            (String::new(), String::new(), rows)
        }
        _ => (text, String::new(), Vec::new()),
    };
    let asserts = request
        .meta
        .iter()
        .filter(|(k, _)| k == "assert" || k == "assert-off")
        .map(|(k, v)| {
            let (expr, rest) = v.split_once(char::is_whitespace).unwrap_or((v, ""));
            kv(expr.trim_end_matches(':'), rest.trim(), k == "assert")
        })
        .collect();
    BruRequest {
        name: request.display_name(),
        method: request.method.to_ascii_lowercase(),
        url: request.url.clone(),
        params: query_rows(&request.url),
        path_params: Vec::new(),
        headers,
        body_mode: mode.to_string(),
        body,
        graphql_vars,
        form,
        auth_mode,
        auth,
        vars_pre: Vec::new(),
        vars_post: Vec::new(),
        asserts,
        script_pre: request.pre_script.clone().unwrap_or_default(),
        script_post: request.handler.clone().unwrap_or_default(),
        tests: String::new(),
        docs: request.docs.join("\n"),
    }
}

/// The `Content-Type` a body mode means.
fn content_type(mode: &str) -> Option<&'static str> {
    Some(match mode {
        "json" | "graphql" => "application/json",
        "xml" => "application/xml",
        "text" => "text/plain",
        "formUrlEncoded" => "application/x-www-form-urlencoded",
        _ => return None,
    })
}

/// Sets a header's value, or adds it (at `at`, if given).
fn set_header_at(rows: &mut Vec<Kv>, name: &str, value: &str, at: Option<usize>) {
    match rows
        .iter_mut()
        .find(|r| r.enabled && r.name.eq_ignore_ascii_case(name))
    {
        Some(row) => row.value = value.to_string(),
        None => rows.insert(
            at.unwrap_or(rows.len()).min(rows.len()),
            kv(name, value, true),
        ),
    }
}

fn set_header(rows: &mut Vec<Kv>, name: &str, value: &str) {
    set_header_at(rows, name, value, None);
}

/// The header lines for the new request. `auth_at` is where the
/// Authorization header was among the others, to put it back there.
fn header_lines(old: &BruRequest, new: &BruRequest, auth_at: Option<usize>) -> Vec<String> {
    let mut rows = new.headers.clone();
    let field = |name: &str| {
        new.auth
            .iter()
            .find(|r| r.name == name)
            .map(|r| r.value.clone())
            .unwrap_or_default()
    };
    match new.auth_mode.as_str() {
        "bearer" => set_header_at(
            &mut rows,
            "Authorization",
            &format!("Bearer {}", field("token")),
            auth_at,
        ),
        "basic" => set_header_at(
            &mut rows,
            "Authorization",
            &format!("Basic {} {}", field("username"), field("password")),
            auth_at,
        ),
        "digest" => set_header_at(
            &mut rows,
            "Authorization",
            &format!("Digest {} {}", field("username"), field("password")),
            auth_at,
        ),
        "awsv4" => {
            let mut value = format!("AWS {} {}", field("accessKeyId"), field("secretAccessKey"));
            for (key, name) in [
                ("token", "sessionToken"),
                ("region", "region"),
                ("service", "service"),
            ] {
                if !field(name).is_empty() {
                    value.push_str(&format!(" {key}:{}", field(name)));
                }
            }
            set_header_at(&mut rows, "Authorization", &value, auth_at);
        }
        "apikey" if field("placement") != "queryparams" && !field("key").is_empty() => {
            set_header(&mut rows, &field("key"), &field("value"));
        }
        _ => {}
    }
    if old.body_mode != new.body_mode {
        if let Some(ct) = content_type(&new.body_mode) {
            set_header(&mut rows, "Content-Type", ct);
        }
        if new.body_mode == "graphql" {
            set_header(&mut rows, "X-Request-Type", "GraphQL");
        } else {
            rows.retain(|r| !r.name.eq_ignore_ascii_case("x-request-type"));
        }
    }
    rows.iter()
        .filter(|r| !(r.name.is_empty() && r.value.is_empty()))
        .map(|r| {
            let line = format!("{}: {}", r.name, r.value);
            if r.enabled { line } else { format!("# {line}") }
        })
        .collect()
}

/// The body's lines; an error for a line the file would read as something
/// else.
fn body_lines(new: &BruRequest) -> Result<Vec<String>> {
    let text = match new.body_mode.as_str() {
        "none" => String::new(),
        "formUrlEncoded" => new
            .form
            .iter()
            .filter(|r| r.enabled && !(r.name.is_empty() && r.value.is_empty()))
            .map(|r| format!("{}={}", r.name, r.value))
            .collect::<Vec<_>>()
            .join("&"),
        "graphql" if !new.graphql_vars.trim().is_empty() => {
            format!("{}\n\n{}", new.body.trim_end(), new.graphql_vars.trim())
        }
        _ => new.body.clone(),
    };
    let text = text.trim_matches('\n');
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    for line in &lines {
        let t = line.trim_start();
        if line.starts_with("###") {
            bail!("a body line can't start with ### in a .http file: it starts the next request");
        }
        if t.starts_with('#') || t.starts_with("//") {
            bail!("the body line {line:?} would be read as a comment in a .http file");
        }
        if line.starts_with("> ") || line.starts_with(">>") || line.starts_with("<> ") {
            bail!("the body line {line:?} would be read as a response handler in a .http file");
        }
    }
    Ok(lines)
}

fn script_lines(code: &str, mark: char) -> Vec<String> {
    let mut lines = vec![format!("{mark} {{%")];
    lines.extend(code.trim_matches('\n').lines().map(str::to_string));
    lines.push("%}".into());
    lines
}

/// Puts the editor's request in as request `index` (from 0) of the file.
/// None when nothing changed.
pub fn apply(text: &str, index: usize, new: &BruRequest) -> Result<Option<String>> {
    // A byte order mark stays where it is, whatever line is rewritten.
    if let Some(rest) = text.strip_prefix('\u{feff}') {
        return Ok(apply(rest, index, new)?.map(|out| format!("\u{feff}{out}")));
    }
    let file = HttpFile::parse(text);
    let Some(request) = file.requests.get(index) else {
        bail!(
            "the file has no request {} any more: open it again",
            index + 1
        );
    };
    if request.curl.is_some() {
        bail!("this request is a curl command: edit it in a text editor for now");
    }
    let old = read(request);
    if old == *new {
        return Ok(None);
    }
    for (what, changed) in [
        (
            "variables before the request (use @name = value file variables)",
            old.vars_pre != new.vars_pre,
        ),
        (
            "variables from the response (use # @name and {{name.response.body.$.path}})",
            old.vars_post != new.vars_post,
        ),
        ("tests (use # @assert lines)", old.tests != new.tests),
        ("path parameters", old.path_params != new.path_params),
        ("descriptions of rows", has_descriptions(new)),
    ] {
        if changed {
            bail!("a .http file can't hold {what}");
        }
    }

    // Each edit replaces a range of lines; they don't overlap, and they're
    // made from the bottom up so the line numbers above stay right.
    let layout = &request.layout;
    let lines: Vec<&str> = text.lines().collect();
    let mut edits: Vec<(Range<usize>, Vec<String>)> = Vec::new();

    if old.script_post != new.script_post {
        let script = if new.script_post.trim().is_empty() {
            Vec::new()
        } else {
            script_lines(&new.script_post, '>')
        };
        match &layout.handler {
            // Removed: with the blank line above it.
            Some(range)
                if script.is_empty()
                    && range.start > layout.body.end.max(layout.headers.end)
                    && lines[range.start - 1].trim().is_empty() =>
            {
                edits.push((range.start - 1..range.end, script));
            }
            Some(range) => edits.push((range.clone(), script)),
            None if !script.is_empty() => {
                let at = if layout.body.is_empty() {
                    layout.headers.end
                } else {
                    layout.body.end
                };
                let mut with_blank = vec![String::new()];
                with_blank.extend(script);
                edits.push((at..at, with_blank));
            }
            None => {}
        }
    }

    let body_changed = old.body_mode != new.body_mode
        || old.body != new.body
        || old.graphql_vars != new.graphql_vars
        || old.form != new.form;
    if body_changed && new.body_mode != "multipartForm" {
        let lines = body_lines(new)?;
        if !layout.body.is_empty() {
            edits.push((layout.body.clone(), lines));
        } else if !lines.is_empty() {
            match layout.blank {
                Some(blank) => edits.push((blank + 1..blank + 1, lines)),
                None => {
                    let mut with_blank = vec![String::new()];
                    with_blank.extend(lines);
                    let at = layout.headers.end;
                    edits.push((at..at, with_blank));
                }
            }
        }
    }

    if old.headers != new.headers
        || old.auth_mode != new.auth_mode
        || old.auth != new.auth
        || old.body_mode != new.body_mode
    {
        if new.auth_mode == "oauth2" {
            bail!(
                "a .http file keeps OAuth 2 settings in http-client.env.json: add them there, \
                 and send the token as Bearer {{{{$auth.token(\"id\")}}}} (see Auth in the handbook)"
            );
        }
        if matches!(new.auth_mode.as_str(), "digest" | "awsv4")
            && new.auth.iter().any(|r| {
                matches!(
                    r.name.as_str(),
                    "username" | "password" | "accessKeyId" | "secretAccessKey"
                ) && (r.value.trim().is_empty() || r.value.contains(char::is_whitespace))
            })
        {
            bail!(
                "the user name and password (or the AWS keys) can't be empty or have spaces in them in a .http file"
            );
        }
        let auth_at = request
            .header_rows
            .iter()
            .position(|(k, _, on)| *on && k.eq_ignore_ascii_case("authorization"));
        edits.push((layout.headers.clone(), header_lines(&old, new, auth_at)));
    }

    if old.method != new.method || old.url != new.url {
        let method = new.method.to_ascii_uppercase();
        let mut line = if request.has_method || method != "GET" {
            format!("{method} {}", new.url)
        } else {
            new.url.clone()
        };
        if let Some(version) = &request.version {
            line.push(' ');
            line.push_str(version);
        }
        edits.push((layout.url.clone(), vec![line]));
    }

    if old.script_pre != new.script_pre {
        let lines = if new.script_pre.trim().is_empty() {
            Vec::new()
        } else {
            script_lines(&new.script_pre, '<')
        };
        match &layout.pre_script {
            Some(range) => edits.push((range.clone(), lines)),
            None => edits.push((layout.url.start..layout.url.start, lines)),
        }
    }

    let renamed = old.name != new.name;
    let by_title = renamed && request.name.is_none();
    if renamed && new.name.trim().is_empty() {
        bail!("give the request a name");
    }
    if old.docs != new.docs || old.asserts != new.asserts || (renamed && !by_title) {
        let mut out: Vec<String> = new
            .docs
            .lines()
            .map(|l| {
                if l.is_empty() {
                    "#".to_string()
                } else {
                    format!("# {l}")
                }
            })
            .collect();
        let mut asserts_written = false;
        for line in &lines[layout.comments.clone()] {
            match http_file_metadata(line) {
                Some((key, _)) if key == "assert" || key == "assert-off" => {
                    if !asserts_written {
                        out.extend(assert_lines(new));
                        asserts_written = true;
                    }
                }
                Some((key, _)) if key == "name" && renamed => {
                    out.push(format!("# @name {}", new.name.trim()));
                }
                Some(_) => out.push(line.to_string()),
                None => {} // a docs line: written above
            }
        }
        if !asserts_written {
            out.extend(assert_lines(new));
        }
        edits.push((layout.comments.clone(), out));
    }
    if by_title {
        let name = new.name.trim();
        if request.lines.start > 0 {
            // The `###` line just above this request's part of the file.
            let at = request.lines.start - 1;
            edits.push((at..at + 1, vec![format!("### {name}")]));
        } else {
            let at = layout.comments.start;
            edits.push((at..at, vec![format!("### {name}")]));
        }
    }

    edits.sort_by_key(|a| std::cmp::Reverse((a.0.start, a.0.end)));
    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    for (range, replacement) in edits {
        out.splice(range, replacement);
    }
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut joined = out.join(newline);
    if text.ends_with('\n') || text.is_empty() {
        joined.push_str(newline);
    }
    Ok((joined != text).then_some(joined))
}

fn assert_lines(new: &BruRequest) -> Vec<String> {
    new.asserts
        .iter()
        .filter(|a| !(a.name.is_empty() && a.value.is_empty()))
        .map(|a| {
            let key = if a.enabled { "assert" } else { "assert-off" };
            format!("# @{key} {} {}", a.name.trim(), a.value.trim())
                .trim_end()
                .to_string()
        })
        .collect()
}

fn http_file_metadata(line: &str) -> Option<(String, String)> {
    http_file::metadata_line(line)
}

/// A request added at the end of a file, named after `###`.
pub fn append_request(text: &str, name: &str) -> String {
    let mut out = text.to_string();
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(newline);
    }
    if !out.trim().is_empty() {
        out.push_str(newline);
    }
    out.push_str(&format!(
        "### {}{newline}GET https://example.com{newline}",
        name.trim()
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "@host = http://localhost:3000

### Create user
# Makes a user.
# @name create
# @assert res.status eq 201
POST {{host}}/users?team=core HTTP/1.1
Content-Type: application/json
Authorization: Bearer {{token}}
# X-Debug: 1

{
  \"name\": \"Ada\"
}

> {%
client.global.set(\"id\", response.body.id);
%}

###
{{host}}/health
";

    fn first(text: &str, i: usize) -> BruRequest {
        read(&HttpFile::parse(text).requests[i])
    }

    #[test]
    fn reads_as_bruno_tabs() {
        let r = first(FILE, 0);
        assert_eq!(r.name, "create");
        assert_eq!(r.method, "post");
        assert_eq!(r.params, vec![kv("team", "core", true)]);
        assert_eq!(
            r.headers,
            vec![
                kv("Content-Type", "application/json", true),
                kv("X-Debug", "1", false)
            ]
        );
        assert_eq!(
            (r.auth_mode.as_str(), r.auth[0].value.as_str()),
            ("bearer", "{{token}}")
        );
        assert_eq!(r.body_mode, "json");
        assert_eq!(r.body, "{\n  \"name\": \"Ada\"\n}");
        assert_eq!(r.asserts, vec![kv("res.status", "eq 201", true)]);
        assert_eq!(
            r.script_post,
            "client.global.set(\"id\", response.body.id);"
        );
        assert_eq!(r.docs, "Makes a user.");
        let health = first(FILE, 1);
        assert_eq!(
            (health.method.as_str(), health.body_mode.as_str()),
            ("get", "none")
        );
    }

    #[test]
    fn digest_and_aws_auth() {
        let mut r = first(FILE, 0);
        r.auth_mode = "digest".into();
        r.auth = vec![kv("username", "ada", true), kv("password", "{{pw}}", true)];
        let text = apply(FILE, 0, &r).unwrap().unwrap();
        assert!(
            text.contains(
                "Content-Type: application/json\nAuthorization: Digest ada {{pw}}\n# X-Debug: 1"
            ),
            "{text}"
        );
        let back = first(&text, 0);
        assert_eq!((back.auth_mode.as_str(), &back.auth), ("digest", &r.auth));

        r.auth_mode = "awsv4".into();
        r.auth = vec![
            kv("accessKeyId", "AKID", true),
            kv("secretAccessKey", "{{key}}", true),
            kv("sessionToken", "", true),
            kv("service", "s3", true),
            kv("region", "eu-west-2", true),
        ];
        let text = apply(&text, 0, &r).unwrap().unwrap();
        assert!(
            text.contains("Authorization: AWS AKID {{key}} region:eu-west-2 service:s3\n"),
            "{text}"
        );
        let back = first(&text, 0);
        assert_eq!((back.auth_mode.as_str(), &back.auth), ("awsv4", &r.auth));

        // OAuth 2 lives in the environment file; a password with a space
        // wouldn't read back.
        r.auth_mode = "oauth2".into();
        let err = apply(&text, 0, &r).unwrap_err().to_string();
        assert!(err.contains("http-client.env.json"), "{err}");
        r.auth_mode = "digest".into();
        r.auth = vec![kv("username", "ada", true), kv("password", "a b", true)];
        assert!(apply(&text, 0, &r).is_err());
    }

    #[test]
    fn grpc_requests_stay_grpc() {
        let text = "# @proto protos/hello.proto\nGRPC localhost:50051/hello.Greeter/SayHello\nx-token: t0k\n\n{\"name\": \"Ada\"}\n===\n{\"name\": \"Grace\"}\n";
        let mut r = first(text, 0);
        assert_eq!(r.method, "grpc");
        assert_eq!(apply(text, 0, &r).unwrap(), None);
        r.headers.push(kv("x-more", "1", true));
        let saved = apply(text, 0, &r).unwrap().unwrap();
        assert_eq!(saved, text.replace("t0k\n", "t0k\nx-more: 1\n"));
    }

    #[test]
    fn unchanged_saves_nothing() {
        for i in 0..2 {
            assert_eq!(apply(FILE, i, &first(FILE, i)).unwrap(), None);
        }
    }

    #[test]
    fn changes_only_what_changed() {
        let mut r = first(FILE, 0);
        r.url = "{{host}}/users?team=core&page=2".into();
        r.params.push(kv("page", "2", true));
        r.headers[1].enabled = true;
        let out = apply(FILE, 0, &r).unwrap().unwrap();
        let expected = FILE
            .replace(
                "/users?team=core HTTP/1.1",
                "/users?team=core&page=2 HTTP/1.1",
            )
            .replace("# X-Debug: 1", "X-Debug: 1");
        assert_eq!(out, expected);
        assert_eq!(first(&out, 0), r);

        let mut r = first(FILE, 0);
        r.asserts.push(kv("res.body.id", "isNumber", false));
        r.docs = "Makes a user.\nNeeds a token.".into();
        r.body = "{\"name\": \"Grace\"}".into();
        r.script_post.clear();
        let out = apply(FILE, 0, &r).unwrap().unwrap();
        assert!(out.contains("# Makes a user.\n# Needs a token.\n# @name create\n# @assert res.status eq 201\n# @assert-off res.body.id isNumber\nPOST"), "{out}");
        assert!(out.contains("\n\n{\"name\": \"Grace\"}\n\n###\n"), "{out}");
        assert!(!out.contains("{%"), "{out}");
        assert_eq!(first(&out, 0), r);
    }

    #[test]
    fn renames_and_switches_modes() {
        let mut r = first(FILE, 1);
        r.name = "Health".into();
        r.method = "post".into();
        r.body_mode = "formUrlEncoded".into();
        r.form = vec![kv("a", "1", true), kv("b", "{{x}}", true)];
        r.auth_mode = "basic".into();
        r.auth = vec![kv("username", "ada", true), kv("password", "pw", true)];
        r.script_post = "client.log(1);".into();
        let out = apply(FILE, 1, &r).unwrap().unwrap();
        assert!(
            out.ends_with("### Health\nPOST {{host}}/health\nAuthorization: Basic ada pw\nContent-Type: application/x-www-form-urlencoded\n\na=1&b={{x}}\n\n> {%\nclient.log(1);\n%}\n"),
            "{out}"
        );
        let mut back = first(&out, 1);
        // The new Content-Type header shows up as a header.
        back.headers.retain(|h| h.name != "Content-Type");
        assert_eq!(back, r);
        // The first request, with no ### above it, gets one.
        let mut r = first(FILE, 0);
        r.name = "Make a user".into();
        let out = apply(FILE, 0, &r).unwrap().unwrap();
        assert!(out.contains("# @name Make a user\n"), "{out}");
    }

    #[test]
    fn refuses_what_the_file_cant_hold() {
        let mut r = first(FILE, 1);
        r.body_mode = "text".into();
        r.body = "# not a heading".into();
        assert!(apply(FILE, 1, &r).is_err());
        let mut r = first(FILE, 1);
        r.vars_pre.push(kv("a", "1", true));
        assert!(
            apply(FILE, 1, &r)
                .unwrap_err()
                .to_string()
                .contains("file variables")
        );
    }

    #[test]
    fn appends_requests() {
        let out = append_request("GET https://a.test", "Second");
        assert_eq!(
            out,
            "GET https://a.test\n\n### Second\nGET https://example.com\n"
        );
        let file = HttpFile::parse(&out);
        assert_eq!(file.requests[1].display_name(), "Second");
    }

    /// Every request in the corpus (HTTP_CORPUS): saving it unchanged writes
    /// nothing, and saving a change reads back as what was saved.
    #[test]
    fn corpus_saves() {
        let Ok(dir) = std::env::var("HTTP_CORPUS") else {
            return;
        };
        let (mut saved, mut refused) = (0, 0);
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            let file = HttpFile::parse(&text);
            for (i, request) in file.requests.iter().enumerate() {
                if request.curl.is_some() {
                    continue;
                }
                let r = read(request);
                assert_eq!(
                    apply(&text, i, &r).unwrap(),
                    None,
                    "{} #{i}",
                    path.display()
                );
                let mut changed = r.clone();
                changed.url.push_str("/more");
                changed.params = query_rows(&changed.url);
                changed.headers.push(kv("X-Hermetic", "1", true));
                changed.asserts.push(kv("res.status", "eq 200", true));
                match apply(&text, i, &changed) {
                    Ok(out) => {
                        let out = out.unwrap();
                        let mut back = read(&HttpFile::parse(&out).requests[i]);
                        // A request with no name is named after its URL.
                        if request.name.is_none() && request.title.is_empty() {
                            back.name = changed.name.clone();
                        }
                        assert_eq!(back, changed, "{} #{i}\n{out}", path.display());
                        assert_eq!(HttpFile::parse(&out).requests.len(), file.requests.len());
                        saved += 1;
                    }
                    Err(e) => {
                        refused += 1;
                        eprintln!("{} #{i}: {e}", path.display());
                    }
                }
            }
        }
        eprintln!("{saved} requests saved, {refused} refused");
        assert!(saved > 500);
    }
}
