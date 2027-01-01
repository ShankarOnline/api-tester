//! A `[[test]]` of a `.toml` file in the app's editor, which shows Bruno's
//! tabs: [`read`] gives it as a [`BruRequest`], [`write`] turns an edited
//! one back into the test for [`crate::edit::apply`] to save (which changes
//! only what changed).
//!
//! - **Params**: the URL's query string, or the test's `query` table if it
//!   has one.
//! - **Body**: `json` (JSON) or `body` (text).
//! - **Assert**: the test's `expect`: `res.status eq 200`,
//!   `res.headers.name eq value`, `res.body contains text` and
//!   `res.body.path eq value` (a JSON check).
//! - **Vars** after the response: `save`, as `name: res.body.path`.
//! - **Auth**: a Bearer or Basic `Authorization` header.

use anyhow::{Result, bail};
use serde_json::Value;

use crate::assert::Expr;
use crate::bruno_edit::{BruRequest, Kv};
use crate::edit::{BodyKind, EditTest, Row};

fn kv(name: &str, value: &str) -> Kv {
    Kv {
        name: name.to_string(),
        value: value.to_string(),
        enabled: true,
        description: String::new(),
    }
}

/// `/items/0/id` as `res.body.items[0].id`.
fn pointer_to_expr(pointer: &str) -> String {
    // A JSONPath is shown (and kept) as it is.
    if pointer.starts_with('$') {
        return pointer.to_string();
    }
    let mut out = String::from("res.body");
    for part in pointer.split('/').skip(1) {
        let key = part.replace("~1", "/").replace("~0", "~");
        if !key.is_empty() && key.chars().all(|c| c.is_ascii_digit()) {
            out.push_str(&format!("[{key}]"));
        } else if !key.is_empty()
            && key
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
        {
            out.push('.');
            out.push_str(&key);
        } else {
            out.push_str(&format!("[{}]", Value::from(key)));
        }
    }
    out
}

/// `res.body.items[0].id` as `/items/0/id`; None for anything else.
fn expr_to_pointer(expr: &str) -> Option<String> {
    if expr.starts_with('$') {
        return crate::query::check_key(expr)
            .is_ok()
            .then(|| expr.to_string());
    }
    match Expr::parse(expr)? {
        Expr::Body(keys) => Some(
            keys.iter()
                .map(|k| format!("/{}", k.replace('~', "~0").replace('/', "~1")))
                .collect(),
        ),
        _ => None,
    }
}

/// A check's value as written after the operator: JSON values as JSON, and
/// text as it is unless it would read as something else.
fn value_text(row: &Row) -> String {
    if row.json {
        row.value.clone()
    } else if serde_json::from_str::<Value>(&row.value).is_ok() {
        // Text that would read as a number, true, null or JSON: quoted.
        Value::from(row.value.as_str()).to_string()
    } else {
        row.value.clone()
    }
}

/// A value written after `eq` back into a row.
fn value_row(name: &str, text: &str) -> Row {
    let text = text.trim();
    match serde_json::from_str::<Value>(text) {
        Ok(Value::String(s)) => Row {
            name: name.into(),
            value: s,
            json: false,
        },
        Ok(_) => Row {
            name: name.into(),
            value: text.into(),
            json: true,
        },
        Err(_) => Row {
            name: name.into(),
            value: text.into(),
            json: false,
        },
    }
}

fn with_query(url: &str, query: &[Row]) -> String {
    if query.is_empty() {
        return url.to_string();
    }
    let pairs: Vec<String> = query
        .iter()
        .map(|r| format!("{}={}", r.name, r.value))
        .collect();
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}{}", pairs.join("&"))
}

fn query_rows(url: &str) -> Vec<Kv> {
    let Some((_, query)) = url.split_once('?') else {
        return Vec::new();
    };
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            kv(k, v)
        })
        .collect()
}

/// One test as the editor shows it.
pub fn read(test: &EditTest) -> BruRequest {
    let url = with_query(&test.url, &test.query);
    let mut headers = Vec::new();
    let (mut auth_mode, mut auth) = ("none".to_string(), Vec::new());
    for row in &test.headers {
        if auth_mode == "none" && row.name.eq_ignore_ascii_case("authorization") {
            if let Some((user, password)) = crate::http_file::basic_pair(&row.name, &row.value) {
                auth_mode = "basic".into();
                auth = vec![kv("username", &user), kv("password", &password)];
                continue;
            }
            if let Some(token) = row.value.trim().strip_prefix("Bearer ") {
                auth_mode = "bearer".into();
                auth = vec![kv("token", token.trim())];
                continue;
            }
        }
        headers.push(kv(&row.name, &row.value));
    }
    let mut asserts = Vec::new();
    if !test.status.is_empty() {
        asserts.push(kv("res.status", &format!("eq {}", test.status)));
    }
    for row in &test.expect_headers {
        asserts.push(kv(
            &format!("res.headers.{}", row.name),
            &format!("eq {}", row.value),
        ));
    }
    if !test.body_contains.is_empty() {
        asserts.push(kv("res.body", &format!("contains {}", test.body_contains)));
    }
    for row in &test.expect_json {
        asserts.push(kv(
            &pointer_to_expr(&row.name),
            &format!("eq {}", value_text(row)),
        ));
    }
    BruRequest {
        name: test.name.clone(),
        method: if test.method.is_empty() {
            "get".into()
        } else {
            test.method.to_ascii_lowercase()
        },
        params: query_rows(&url),
        url,
        path_params: Vec::new(),
        headers,
        body_mode: match test.body_kind {
            BodyKind::None => "none",
            BodyKind::Json => "json",
            BodyKind::Text => "text",
            BodyKind::Graphql => "graphql",
        }
        .into(),
        body: test.body.clone(),
        graphql_vars: test.graphql_vars.clone(),
        form: Vec::new(),
        auth_mode,
        auth,
        vars_pre: Vec::new(),
        vars_post: test
            .save
            .iter()
            .map(|r| kv(&r.name, &pointer_to_expr(&r.value)))
            .collect(),
        asserts,
        script_pre: test.script_pre.trim_end().to_string(),
        script_post: test.script_post.trim_end().to_string(),
        tests: String::new(),
        docs: String::new(),
    }
}

/// The test with the editor's changes, for [`crate::edit::apply`].
pub fn write(old: &EditTest, new: &BruRequest) -> Result<EditTest> {
    let was = read(old);
    let mut test = old.clone();
    if was == *new {
        return Ok(test);
    }
    let what_cant = [
        (
            "variables before the request (use [vars] in the file)",
            !new.vars_pre.is_empty(),
        ),
        ("JavaScript tests (use Assert)", !new.tests.is_empty()),
        ("docs", !new.docs.is_empty()),
        ("path parameters", !new.path_params.is_empty()),
        (
            "descriptions of rows",
            crate::bruno_edit::has_descriptions(new),
        ),
    ];
    if let Some((what, _)) = what_cant.iter().find(|(_, set)| *set) {
        bail!("a .toml test can't hold {what}");
    }
    let off = new
        .headers
        .iter()
        .chain(&new.params)
        .chain(&new.asserts)
        .chain(&new.vars_post);
    if off
        .clone()
        .any(|r| !r.enabled && !(r.name.is_empty() && r.value.is_empty()))
    {
        bail!("a .toml test can't keep a row switched off: remove it instead");
    }
    test.name = new.name.clone();
    if new.script_pre != was.script_pre {
        test.script_pre = new.script_pre.clone();
    }
    if new.script_post != was.script_post {
        test.script_post = new.script_post.clone();
    }
    if !new.method.eq_ignore_ascii_case(if old.method.is_empty() {
        "get"
    } else {
        &old.method
    }) {
        test.method = new.method.to_uppercase();
    }
    if old.query.is_empty() {
        test.url = new.url.clone();
    } else {
        // It had a query table: the query string goes back into it.
        let (url, _) = new.url.split_once('?').unwrap_or((&new.url, ""));
        test.url = url.to_string();
        test.query = query_rows(&new.url)
            .into_iter()
            .map(|r| Row {
                name: r.name,
                value: r.value,
                json: false,
            })
            .collect();
    }
    let mut headers: Vec<Row> = new
        .headers
        .iter()
        .filter(|r| !(r.name.is_empty() && r.value.is_empty()))
        .map(|r| Row {
            name: r.name.clone(),
            value: r.value.clone(),
            json: false,
        })
        .collect();
    let field = |name: &str| {
        new.auth
            .iter()
            .find(|r| r.name == name)
            .map(|r| r.value.clone())
            .unwrap_or_default()
    };
    let auth = match new.auth_mode.as_str() {
        "none" | "inherit" => None,
        "bearer" => Some(format!("Bearer {}", field("token"))),
        "basic" => Some(format!("Basic {} {}", field("username"), field("password"))),
        other => bail!("a .toml test sends Bearer or Basic auth, not {other}"),
    };
    if let Some(value) = auth {
        let at = old
            .headers
            .iter()
            .position(|r| r.name.eq_ignore_ascii_case("authorization"))
            .unwrap_or(headers.len())
            .min(headers.len());
        headers.insert(
            at,
            Row {
                name: "Authorization".into(),
                value,
                json: false,
            },
        );
    }
    test.headers = headers;
    (test.body_kind, test.body) = match new.body_mode.as_str() {
        "none" => (BodyKind::None, String::new()),
        "json" => (BodyKind::Json, new.body.clone()),
        "text" | "xml" => (BodyKind::Text, new.body.clone()),
        "graphql" => (BodyKind::Graphql, new.body.clone()),
        other => bail!("a .toml test sends JSON, text or GraphQL bodies, not {other}"),
    };
    test.graphql_vars = if new.body_mode == "graphql" {
        new.graphql_vars.clone()
    } else {
        String::new()
    };

    test.status.clear();
    test.expect_headers.clear();
    test.body_contains.clear();
    test.expect_json.clear();
    for a in new
        .asserts
        .iter()
        .filter(|a| !(a.name.is_empty() && a.value.is_empty()))
    {
        let expr = a.name.trim();
        let (op, value) = a
            .value
            .trim()
            .split_once(char::is_whitespace)
            .unwrap_or((a.value.trim(), ""));
        let value = value.trim();
        match (expr, op) {
            ("res.status", "eq") if value.parse::<u16>().is_ok() => test.status = value.into(),
            ("res.body", "contains") if test.body_contains.is_empty() => {
                test.body_contains = value.into();
            }
            (_, "eq") if expr.starts_with("res.headers.") => test.expect_headers.push(Row {
                name: expr["res.headers.".len()..].into(),
                value: value.into(),
                json: false,
            }),
            (_, "eq") if expr_to_pointer(expr).is_some_and(|p| !p.is_empty()) => {
                let pointer = expr_to_pointer(expr).unwrap_or_default();
                test.expect_json.push(value_row(&pointer, value));
            }
            _ => bail!(
                "a .toml test checks res.status eq, res.headers.NAME eq, res.body contains, \
                 res.body.PATH eq and a JSONPath ($.path) eq, not {expr} {op}"
            ),
        }
    }
    test.save = new
        .vars_post
        .iter()
        .filter(|v| !(v.name.is_empty() && v.value.is_empty()))
        .map(|v| match expr_to_pointer(&v.value) {
            Some(pointer) if !pointer.is_empty() => Ok(Row {
                name: v.name.clone(),
                value: pointer,
                json: false,
            }),
            _ => bail!(
                "a .toml test saves a value from the JSON body, like res.body.id or $.id, not {}",
                v.value
            ),
        })
        .collect::<Result<_>>()?;
    Ok(test)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit;

    const FILE: &str = r#"[vars]
base_url = "http://localhost:3000"

[[test]]
name = "Create user"
method = "POST"
url = "/users"
headers = { Authorization = "Bearer {{token}}", X-App = "hermetic" }
json = { name = "Ada" }
expect.status = 201
expect.json = { "/name" = "Ada", "/id" = 42, "/items/0/ok" = true }
save = { user_id = "/id" }

[[test]]
name = "Search"
url = "/users"
query = { q = "ada", page = "2" }
expect.body_contains = "ada"
"#;

    fn test(i: usize) -> EditTest {
        edit::read(FILE).unwrap().tests[i].clone()
    }

    #[test]
    fn reads_as_bruno_tabs() {
        let r = read(&test(0));
        assert_eq!((r.method.as_str(), r.url.as_str()), ("post", "/users"));
        assert_eq!(
            (r.auth_mode.as_str(), r.auth[0].value.as_str()),
            ("bearer", "{{token}}")
        );
        assert_eq!(r.headers, vec![kv("X-App", "hermetic")]);
        assert_eq!(r.body_mode, "json");
        let asserts: Vec<(String, String)> = r
            .asserts
            .iter()
            .map(|a| (a.name.clone(), a.value.clone()))
            .collect();
        assert_eq!(
            asserts,
            [
                ("res.status".into(), "eq 201".into()),
                ("res.body.name".into(), "eq Ada".into()),
                ("res.body.id".into(), "eq 42".into()),
                ("res.body.items[0].ok".into(), "eq true".into()),
            ]
        );
        assert_eq!(r.vars_post, vec![kv("user_id", "res.body.id")]);
        let s = read(&test(1));
        assert_eq!(s.url, "/users?q=ada&page=2");
        assert_eq!(s.asserts, vec![kv("res.body", "contains ada")]);
    }

    #[test]
    fn unchanged_saves_the_same() {
        for i in 0..2 {
            let t = test(i);
            assert_eq!(write(&t, &read(&t)).unwrap(), t);
        }
        let doc = edit::read(FILE).unwrap();
        assert_eq!(edit::apply(FILE, &doc).unwrap(), FILE);
    }

    #[test]
    fn changes_come_back() {
        let mut r = read(&test(1));
        r.url = "/users?q=grace".into();
        r.params = vec![kv("q", "grace")];
        // A .toml file keeps its checks in one order: status first.
        r.asserts.insert(0, kv("res.status", "eq 200"));
        r.asserts.push(kv("res.body.count", "eq \"3\""));
        r.vars_post.push(kv("first", "res.body.items[0].id"));
        let t = write(&test(1), &r).unwrap();
        assert_eq!(t.url, "/users");
        assert_eq!(
            t.query,
            vec![Row {
                name: "q".into(),
                value: "grace".into(),
                json: false
            }]
        );
        assert_eq!(t.status, "200");
        assert_eq!(
            t.expect_json,
            vec![Row {
                name: "/count".into(),
                value: "3".into(),
                json: false
            }]
        );
        assert_eq!(t.save[0].value, "/items/0/id");
        assert_eq!(read(&t), r);
        let mut doc = edit::read(FILE).unwrap();
        doc.tests[1] = t;
        let out = edit::apply(FILE, &doc).unwrap();
        assert!(out.contains("query = { q = \"grace\" }"), "{out}");
        assert!(
            out.starts_with(
                "[vars]\nbase_url = \"http://localhost:3000\"\n\n[[test]]\nname = \"Create user\""
            ),
            "{out}"
        );
    }

    #[test]
    fn scripts_are_edited() {
        let mut r = read(&test(1));
        r.script_pre = "bru.setVar(\"q\", \"grace\");".into();
        r.script_post = "test(\"ok\", () => expect(res.status).to.equal(200));".into();
        let t = write(&test(1), &r).unwrap();
        let mut doc = edit::read(FILE).unwrap();
        doc.tests[1] = t;
        let out = edit::apply(FILE, &doc).unwrap();
        assert!(
            out.contains("[test.script]\npre = \'\'\'\nbru.setVar(\"q\", \"grace\");\n\'\'\'\npost = \'\'\'\ntest(\"ok\", () => expect(res.status).to.equal(200));\n\'\'\'\n"),
            "{out}"
        );
        // It reads back, runs as the file says, and saves unchanged.
        let back = edit::read(&out).unwrap();
        assert_eq!(read(&back.tests[1]), r);
        assert_eq!(edit::apply(&out, &back).unwrap(), out);
        let file = crate::testfile::TestFile::parse(&out).unwrap();
        assert_eq!(
            file.tests[1].scripts.pre[0].code,
            "bru.setVar(\"q\", \"grace\");\n"
        );
    }

    #[test]
    fn refuses_what_toml_cant_hold() {
        let mut r = read(&test(0));
        r.asserts.push(kv("res.body.name", "startsWith A"));
        assert!(
            write(&test(0), &r)
                .unwrap_err()
                .to_string()
                .contains("not res.body.name startsWith")
        );
        let mut r = read(&test(0));
        r.headers[0].enabled = false;
        assert!(write(&test(0), &r).is_err());
    }
}
