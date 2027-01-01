//! Editing a test file from the desktop app: reading it into plain rows
//! and fields, and writing changes back into the same file. Comments,
//! layout and everything the editor doesn't show (webhooks, signing,
//! replays, the catcher) are kept as they were.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, TableLike};

use crate::curl::CurlRequest;

/// One name = value line of a table: a variable, header, query parameter,
/// JSON check or saved value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub name: String,
    pub value: String,
    /// The value is JSON (a number, true, a list...) rather than text.
    #[serde(default)]
    pub json: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EditEnv {
    pub name: String,
    pub vars: Vec<Row>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BodyKind {
    #[default]
    None,
    Json,
    Text,
    /// A GraphQL query in `body`, its variables (JSON) in `graphql_vars`.
    Graphql,
}

/// One `[[test]]`, as the editor shows it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EditTest {
    /// Its place in the file when it was read; None for a new test. Saving
    /// starts from that table, so the parts the editor leaves alone stay.
    pub orig: Option<usize>,
    pub name: String,
    /// Empty: not set in the file (GET, or the recorded method for a replay).
    pub method: String,
    pub url: String,
    pub query: Vec<Row>,
    pub headers: Vec<Row>,
    pub body_kind: BodyKind,
    pub body: String,
    /// The variables of a GraphQL body, as JSON text; empty for none.
    #[serde(default)]
    pub graphql_vars: String,
    /// Expected status; empty means not checked.
    pub status: String,
    pub expect_headers: Vec<Row>,
    pub body_contains: String,
    /// JSON Pointer -> expected value.
    pub expect_json: Vec<Row>,
    /// Variable name -> JSON Pointer.
    pub save: Vec<Row>,
    /// `script.pre` and `script.post`: JavaScript run before the request
    /// and after the response.
    #[serde(default)]
    pub script_pre: String,
    #[serde(default)]
    pub script_post: String,
    /// The mode of the test's `auth` table (bearer, basic, digest, oauth2
    /// or aws); empty for none.
    #[serde(default)]
    pub auth_mode: String,
    /// That mode's fields; a Bearer token is the row `token`.
    #[serde(default)]
    pub auth: Vec<Row>,
    /// Parts of this test the editor shows but doesn't change, like
    /// "webhook" or "sign".
    #[serde(default)]
    pub other: Vec<String>,
}

/// A whole test file, as the editor shows it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EditDoc {
    pub vars: Vec<Row>,
    pub envs: Vec<EditEnv>,
    pub tests: Vec<EditTest>,
}

/// The keys of a test the editor handles itself.
const EDITED: &[&str] = &[
    "name",
    "method",
    "url",
    "query",
    "headers",
    "body",
    "json",
    "graphql",
    "variables",
    "expect",
    "save",
    "script",
];

/// Reads a test file for the editor. It doesn't need to be a valid test
/// file, only valid TOML, so a file with a mistake can still be fixed.
pub fn read(text: &str) -> Result<EditDoc> {
    let doc: DocumentMut = text.parse().context("not valid TOML")?;
    let vars = doc
        .get("vars")
        .and_then(Item::as_table_like)
        .map(rows)
        .unwrap_or_default();
    let envs = doc
        .get("env")
        .and_then(Item::as_table_like)
        .map(|envs| {
            envs.iter()
                .map(|(name, item)| EditEnv {
                    name: name.to_string(),
                    vars: item.as_table_like().map(rows).unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    let tests = match doc.get("test") {
        None => Vec::new(),
        Some(item) => item
            .as_array_of_tables()
            .context("test must be [[test]] tables")?
            .iter()
            .enumerate()
            .map(|(i, t)| read_test(i, t))
            .collect(),
    };
    Ok(EditDoc { vars, envs, tests })
}

fn read_test(index: usize, t: &Table) -> EditTest {
    let text = |table: &dyn TableLike, key: &str| {
        table
            .get(key)
            .and_then(|item| match item_json(item) {
                Some(Value::String(s)) => Some(s),
                Some(other) => Some(other.to_string()),
                None => None,
            })
            .unwrap_or_default()
    };
    let table_rows = |table: &dyn TableLike, key: &str| {
        table
            .get(key)
            .and_then(Item::as_table_like)
            .map(rows)
            .unwrap_or_default()
    };
    let graphql_vars = t
        .get("variables")
        .and_then(item_json)
        .map(|v| serde_json::to_string_pretty(&v).unwrap_or_default())
        .unwrap_or_default();
    let (body_kind, body) = if t.contains_key("graphql") {
        (BodyKind::Graphql, text(t, "graphql").trim().to_string())
    } else if let Some(json) = t.get("json").and_then(item_json) {
        (
            BodyKind::Json,
            serde_json::to_string_pretty(&json).unwrap_or_default(),
        )
    } else if t.contains_key("body") {
        (BodyKind::Text, text(t, "body"))
    } else {
        (BodyKind::None, String::new())
    };
    let empty = Table::new();
    let expect: &dyn TableLike = t
        .get("expect")
        .and_then(Item::as_table_like)
        .unwrap_or(&empty);
    let (auth_mode, auth) = read_auth(t.get("auth"));
    EditTest {
        orig: Some(index),
        auth_mode,
        auth,
        name: text(t, "name"),
        method: text(t, "method").to_uppercase(),
        url: text(t, "url"),
        query: table_rows(t, "query"),
        headers: table_rows(t, "headers"),
        body_kind,
        body,
        graphql_vars,
        status: text(expect, "status"),
        expect_headers: table_rows(expect, "headers"),
        body_contains: text(expect, "body_contains"),
        expect_json: table_rows(expect, "json"),
        save: table_rows(t, "save"),
        script_pre: t
            .get("script")
            .and_then(Item::as_table_like)
            .map(|s| text(s, "pre"))
            .unwrap_or_default(),
        script_post: t
            .get("script")
            .and_then(Item::as_table_like)
            .map(|s| text(s, "post"))
            .unwrap_or_default(),
        other: t
            .iter()
            .map(|(key, _)| key)
            .filter(|key| !EDITED.contains(key))
            .map(str::to_string)
            .collect(),
    }
}

/// An `auth` table as the editor shows it: its mode (empty for none) and
/// the mode's fields. A Bearer token is the row `token`.
pub(crate) fn read_auth(item: Option<&Item>) -> (String, Vec<Row>) {
    let Some(auth) = item.and_then(Item::as_table_like) else {
        return (String::new(), Vec::new());
    };
    for (mode, _) in crate::toml_collection::AUTH_MODES {
        match auth.get(mode) {
            Some(item) if mode == "bearer" => {
                let token = item.as_str().unwrap_or_default().to_string();
                return (
                    mode.to_string(),
                    vec![Row {
                        name: "token".into(),
                        value: token,
                        json: false,
                    }],
                );
            }
            Some(item) => {
                return (
                    mode.to_string(),
                    item.as_table_like().map(rows).unwrap_or_default(),
                );
            }
            None => {}
        }
    }
    (String::new(), Vec::new())
}

/// Makes `parent.auth` hold this mode and its fields: removed for no
/// mode, its values updated in place when the mode is the same, and a
/// new `[auth]` (or `[auth.MODE]`) table otherwise.
pub(crate) fn write_auth(parent: &mut dyn TableLike, mode: &str, fields: &[Row]) -> Result<()> {
    let (old_mode, old_fields) = read_auth(parent.get("auth"));
    if old_mode == mode && old_fields == fields {
        return Ok(());
    }
    if mode.is_empty() {
        parent.remove("auth");
        return Ok(());
    }
    if !crate::toml_collection::AUTH_MODES
        .iter()
        .any(|(m, _)| *m == mode)
    {
        bail!("a .toml file has Bearer, Basic, Digest, OAuth 2 and AWS auth, not {mode}");
    }
    if old_mode != mode {
        parent.remove("auth");
    }
    if parent.get("auth").is_none() {
        let mut table = Table::new();
        // `[auth.digest]` needs no `[auth]` line above it.
        table.set_implicit(mode != "bearer");
        parent.insert("auth", Item::Table(table));
    }
    let auth = parent
        .get_mut("auth")
        .and_then(Item::as_table_like_mut)
        .context("auth must be a table")?;
    if mode == "bearer" {
        let token = fields
            .iter()
            .find(|r| r.name == "token")
            .map(|r| r.value.clone())
            .unwrap_or_default();
        return set_value_like(auth, "bearer", &Value::from(token));
    }
    if auth.get(mode).is_none() {
        auth.insert(mode, Item::Table(Table::new()));
    }
    let table = auth
        .get_mut(mode)
        .and_then(Item::as_table_like_mut)
        .with_context(|| format!("auth.{mode} must be a table"))?;
    set_rows(table, fields, Kind::Typed).with_context(|| format!("in auth.{mode}"))
}

/// The lines of a table: text values as they are, others as JSON.
fn rows(table: &dyn TableLike) -> Vec<Row> {
    table
        .iter()
        .map(|(name, item)| match item_json(item) {
            Some(Value::String(s)) => Row {
                name: name.to_string(),
                value: s,
                json: false,
            },
            other => Row {
                name: name.to_string(),
                value: other.map(|v| v.to_string()).unwrap_or_default(),
                json: true,
            },
        })
        .collect()
}

/// Writes the editor's version into the file's text and returns the new
/// text. Only what changed is touched.
pub fn apply(text: &str, edit: &EditDoc) -> Result<String> {
    let mut doc: DocumentMut = text.parse().context("not valid TOML")?;
    // The tests are taken out and put back last, so new [vars] and [env.*]
    // tables land above them.
    let mut old_tests: Vec<Table> = match doc.remove("test") {
        Some(Item::ArrayOfTables(tables)) => tables.into_iter().collect(),
        Some(_) => bail!("test must be [[test]] tables"),
        None => Vec::new(),
    };

    set_map(doc.as_table_mut(), "vars", &edit.vars, Kind::Typed, false).context("in [vars]")?;

    let mut seen = std::collections::BTreeSet::new();
    for env in &edit.envs {
        if env.name.trim().is_empty() {
            bail!("an environment has no name");
        }
        if !seen.insert(env.name.as_str()) {
            bail!("two environments are called {:?}", env.name);
        }
    }
    if edit.envs.is_empty() {
        doc.remove("env");
    } else {
        let envs = doc
            .entry("env")
            .or_insert_with(|| {
                let mut t = Table::new();
                t.set_implicit(true);
                Item::Table(t)
            })
            .as_table_like_mut()
            .context("env must be a table of [env.NAME] tables")?;
        let gone: Vec<String> = envs
            .iter()
            .map(|(k, _)| k.to_string())
            .filter(|k| !edit.envs.iter().any(|e| &e.name == k))
            .collect();
        for name in gone {
            envs.remove(&name);
        }
        for env in &edit.envs {
            if envs.get(&env.name).is_none() {
                envs.insert(&env.name, Item::Table(Table::new()));
            }
            let table = envs
                .get_mut(&env.name)
                .and_then(Item::as_table_like_mut)
                .with_context(|| format!("env.{} must be a table", env.name))?;
            set_rows(table, &env.vars, Kind::Typed)
                .with_context(|| format!("in [env.{}]", env.name))?;
        }
    }

    let mut tests = toml_edit::ArrayOfTables::new();
    for (i, test) in edit.tests.iter().enumerate() {
        let mut table = match test.orig {
            Some(orig) if orig < old_tests.len() => std::mem::take(&mut old_tests[orig]),
            _ => Table::new(),
        };
        write_test(&mut table, test).with_context(|| {
            let name = if test.name.is_empty() {
                format!("number {}", i + 1)
            } else {
                format!("{:?}", test.name)
            };
            format!("in test {name}")
        })?;
        tests.push(table);
    }
    if !tests.is_empty() {
        doc.insert("test", Item::ArrayOfTables(tests));
    }
    // Tables remember where they were in the file, and would go back there
    // (undoing a reorder). Without positions they are written in order.
    clear_positions(doc.as_table_mut());
    Ok(doc.to_string())
}

/// A script as a TOML multi-line string: `"""` with the code as it is,
/// unless the code would need escapes, then a plain string.
fn script_value(code: &str) -> toml_edit::Value {
    let literal = format!("\'\'\'\n{code}\n\'\'\'");
    if !code.contains("\'\'\'")
        && let Ok(value) = literal.parse::<toml_edit::Value>()
        && value.as_str() == Some(&format!("{code}\n"))
    {
        return value;
    }
    toml_edit::Value::from(code)
}

/// Sets `script.pre` / `script.post`, keeping one that didn't change as
/// it was written.
fn write_scripts(t: &mut Table, test: &EditTest) -> Result<()> {
    if test.script_pre.trim().is_empty() && test.script_post.trim().is_empty() {
        t.remove("script");
        return Ok(());
    }
    if t.get("script").is_none() {
        let mut table = Table::new();
        table.set_dotted(false);
        t.insert("script", Item::Table(table));
    }
    let script = t
        .get_mut("script")
        .and_then(Item::as_table_like_mut)
        .context("script must be a table")?;
    for (key, code) in [("pre", &test.script_pre), ("post", &test.script_post)] {
        let old = script
            .get(key)
            .and_then(Item::as_str)
            .map(|s| s.trim_end().to_string());
        if code.trim().is_empty() {
            script.remove(key);
        } else if old.as_deref() != Some(code.trim_end()) {
            script.insert(key, Item::Value(script_value(code.trim_end())));
        }
    }
    Ok(())
}

fn write_test(t: &mut Table, test: &EditTest) -> Result<()> {
    set_text(t, "name", &test.name);
    write_scripts(t, test)?;
    let method = test.method.trim().to_uppercase();
    if method.is_empty() {
        t.remove("method");
    } else {
        set_text(t, "method", &method);
    }
    if test.url.trim().is_empty() {
        bail!("the URL is empty");
    }
    set_text(t, "url", test.url.trim());
    set_map(t, "query", &test.query, Kind::Text, true).context("in query")?;
    set_map(t, "headers", &test.headers, Kind::Text, true).context("in headers")?;
    write_auth(t, &test.auth_mode, &test.auth)?;
    match test.body_kind {
        BodyKind::None => {
            t.remove("body");
            t.remove("json");
            t.remove("graphql");
            t.remove("variables");
        }
        BodyKind::Text => {
            t.remove("json");
            t.remove("graphql");
            t.remove("variables");
            set_text(t, "body", &test.body);
        }
        BodyKind::Graphql => {
            t.remove("body");
            t.remove("json");
            // Unchanged text stays as it's written in the file.
            let written = t.get("graphql").and_then(Item::as_str).unwrap_or_default();
            if written.trim() != test.body.trim() {
                set_text(t, "graphql", test.body.trim());
            }
            if test.graphql_vars.trim().is_empty() {
                t.remove("variables");
            } else {
                let vars: Value = serde_json::from_str(&test.graphql_vars).map_err(|e| {
                    anyhow::anyhow!("the GraphQL variables are not valid JSON: {e}")
                })?;
                set_value(t, "variables", &vars)?;
            }
        }
        BodyKind::Json => {
            t.remove("body");
            t.remove("graphql");
            t.remove("variables");
            let json: Value = serde_json::from_str(&test.body)
                .map_err(|e| anyhow::anyhow!("the JSON body is not valid JSON: {e}"))?;
            set_value(t, "json", &json)?;
        }
    }

    let checks = !test.status.trim().is_empty()
        || !test.expect_headers.is_empty()
        || !test.body_contains.is_empty()
        || !test.expect_json.is_empty();
    if !checks {
        t.remove("expect");
    } else {
        if t.get("expect").is_none() {
            t.insert("expect", Item::Table(Table::new()));
        }
        let expect = t
            .get_mut("expect")
            .and_then(Item::as_table_like_mut)
            .context("expect must be a table")?;
        let status = test.status.trim();
        if status.is_empty() {
            expect.remove("status");
        } else {
            let code: u16 = status
                .parse()
                .ok()
                .filter(|c| (100..=599).contains(c))
                .with_context(|| format!("status {status:?} is not a number from 100 to 599"))?;
            set_value_like(expect, "status", &Value::from(code))?;
        }
        set_map_like(expect, "headers", &test.expect_headers, Kind::Text)
            .context("in the header checks")?;
        if test.body_contains.is_empty() {
            expect.remove("body_contains");
        } else {
            set_value_like(
                expect,
                "body_contains",
                &Value::from(test.body_contains.clone()),
            )?;
        }
        set_map_like(expect, "json", &test.expect_json, Kind::Typed)
            .context("in the JSON checks")?;
    }
    set_map(t, "save", &test.save, Kind::Text, true).context("in save")?;
    Ok(())
}

#[derive(Clone, Copy)]
enum Kind {
    /// Always text.
    Text,
    /// Text, or JSON where the row says so.
    Typed,
}

fn row_value(row: &Row, kind: Kind) -> Result<Value> {
    if matches!(kind, Kind::Typed) && row.json {
        serde_json::from_str(&row.value)
            .with_context(|| format!("{}: {:?} is not valid JSON", row.name, row.value))
    } else {
        Ok(Value::String(row.value.clone()))
    }
}

/// Makes `key` hold these rows: removed when there are none, updated in
/// place when it exists, a new table otherwise (inline, like
/// `headers = { a = "1" }`, or a `[table]`).
fn set_map(t: &mut Table, key: &str, rows: &[Row], kind: Kind, inline: bool) -> Result<()> {
    if rows.is_empty() {
        t.remove(key);
        return Ok(());
    }
    if t.get(key).is_none() {
        let item = if inline {
            Item::Value(InlineTable::new().into())
        } else {
            Item::Table(Table::new())
        };
        t.insert(key, item);
    }
    let table = t
        .get_mut(key)
        .and_then(Item::as_table_like_mut)
        .with_context(|| format!("{key} must be a table"))?;
    set_rows(table, rows, kind)
}

fn set_map_like(t: &mut dyn TableLike, key: &str, rows: &[Row], kind: Kind) -> Result<()> {
    if rows.is_empty() {
        t.remove(key);
        return Ok(());
    }
    if t.get(key).is_none() {
        t.insert(key, Item::Value(InlineTable::new().into()));
    }
    let table = t
        .get_mut(key)
        .and_then(Item::as_table_like_mut)
        .with_context(|| format!("{key} must be a table"))?;
    set_rows(table, rows, kind)
}

fn set_rows(table: &mut dyn TableLike, rows: &[Row], kind: Kind) -> Result<()> {
    let mut names = std::collections::BTreeSet::new();
    for row in rows {
        if row.name.trim().is_empty() {
            bail!("a row has a value but no name");
        }
        if !names.insert(row.name.as_str()) {
            bail!("{:?} is there twice", row.name);
        }
    }
    let gone: Vec<String> = table
        .iter()
        .map(|(k, _)| k.to_string())
        .filter(|k| !names.contains(k.as_str()))
        .collect();
    let removed = !gone.is_empty();
    for key in gone {
        table.remove(&key);
    }
    // A removed last entry leaves `{ a = "1"}`: tidy the spacing.
    if removed {
        table.fmt();
    }
    for row in rows {
        set_value_like(table, &row.name, &row_value(row, kind)?)?;
    }
    Ok(())
}

fn set_text(t: &mut Table, key: &str, text: &str) {
    // A string never fails to convert.
    let _ = set_value_like(t, key, &Value::from(text));
}

fn set_value(t: &mut Table, key: &str, value: &Value) -> Result<()> {
    set_value_like(t, key, value)
}

/// Sets a value, unless it is already equal (so its formatting and any
/// comment beside it stay).
fn set_value_like(t: &mut dyn TableLike, key: &str, value: &Value) -> Result<()> {
    if t.get(key).and_then(item_json).as_ref() == Some(value) {
        return Ok(());
    }
    let new = toml_value(value)?;
    match t.get_mut(key) {
        // Keep the comments around the old value.
        Some(Item::Value(old)) => {
            let decor = old.decor().clone();
            *old = new;
            *old.decor_mut() = decor;
        }
        _ => {
            t.insert(key, Item::Value(new));
        }
    }
    Ok(())
}

fn toml_value(value: &Value) -> Result<toml_edit::Value> {
    Ok(match value {
        Value::Null => bail!("TOML has no null: leave the key out, or use \"\""),
        Value::Bool(b) => (*b).into(),
        Value::Number(n) => match n.as_i64() {
            Some(i) => i.into(),
            None => n.as_f64().context("number out of range")?.into(),
        },
        Value::String(s) => s.as_str().into(),
        Value::Array(items) => {
            let mut array = Array::new();
            for item in items {
                array.push(toml_value(item)?);
            }
            array.into()
        }
        Value::Object(map) => {
            let mut table = InlineTable::new();
            for (k, v) in map {
                table.insert(k, toml_value(v)?);
            }
            table.into()
        }
    })
}

/// A TOML item as JSON (dates become text).
fn item_json(item: &Item) -> Option<Value> {
    match item {
        Item::None => None,
        Item::Value(v) => Some(value_json(v)),
        Item::Table(t) => Some(Value::Object(
            t.iter()
                .filter_map(|(k, v)| Some((k.to_string(), item_json(v)?)))
                .collect(),
        )),
        Item::ArrayOfTables(a) => Some(Value::Array(
            a.iter()
                .map(|t| {
                    Value::Object(
                        t.iter()
                            .filter_map(|(k, v)| Some((k.to_string(), item_json(v)?)))
                            .collect(),
                    )
                })
                .collect(),
        )),
    }
}

fn value_json(v: &toml_edit::Value) -> Value {
    use toml_edit::Value as V;
    match v {
        V::String(s) => Value::String(s.value().clone()),
        V::Integer(i) => Value::from(*i.value()),
        V::Float(f) => Value::from(*f.value()),
        V::Boolean(b) => Value::from(*b.value()),
        V::Datetime(d) => Value::String(d.value().to_string()),
        V::Array(a) => Value::Array(a.iter().map(value_json).collect()),
        V::InlineTable(t) => Value::Object(
            t.iter()
                .map(|(k, v)| (k.to_string(), value_json(v)))
                .collect(),
        ),
    }
}

fn clear_positions(table: &mut Table) {
    table.set_position(None);
    for (_, item) in table.iter_mut() {
        match item {
            Item::Table(t) => clear_positions(t),
            Item::ArrayOfTables(a) => a.iter_mut().for_each(clear_positions),
            _ => {}
        }
    }
}

/// A new test from a curl command.
pub fn test_from_curl(name: &str, curl: &CurlRequest) -> EditTest {
    let text_rows = |pairs: &[(String, String)]| {
        // A name given twice keeps its last value: a table has one per name.
        let mut rows: Vec<Row> = Vec::new();
        for (name, value) in pairs {
            rows.retain(|r: &Row| !r.name.eq_ignore_ascii_case(name));
            rows.push(Row {
                name: name.clone(),
                value: value.clone(),
                json: false,
            });
        }
        rows
    };
    let is_json_type = curl.headers.iter().any(|(n, v)| {
        n.eq_ignore_ascii_case("content-type") && v.to_ascii_lowercase().contains("json")
    });
    let (body_kind, body, headers) = match &curl.body {
        None => (BodyKind::None, String::new(), text_rows(&curl.headers)),
        Some(b) => match serde_json::from_str::<Value>(b) {
            // A JSON body goes in `json`, which sets Content-Type itself.
            Ok(json) if is_json_type && json.is_object() || json_like(b) => {
                let headers: Vec<(String, String)> = curl
                    .headers
                    .iter()
                    .filter(|(n, v)| {
                        !(n.eq_ignore_ascii_case("content-type") && v.contains("json"))
                    })
                    .cloned()
                    .collect();
                (
                    BodyKind::Json,
                    serde_json::to_string_pretty(&json).unwrap_or_default(),
                    text_rows(&headers),
                )
            }
            _ => (BodyKind::Text, b.clone(), text_rows(&curl.headers)),
        },
    };
    EditTest {
        orig: None,
        name: name.to_string(),
        method: if curl.method == "GET" {
            String::new()
        } else {
            curl.method.clone()
        },
        url: curl.url.clone(),
        query: text_rows(&curl.query),
        headers,
        body_kind,
        body,
        ..EditTest::default()
    }
}

fn json_like(body: &str) -> bool {
    let t = body.trim_start();
    t.starts_with('{') || t.starts_with('[')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testfile::TestFile;

    const FILE: &str = r#"# My API tests.

[vars]
base_url = "https://api.example.com" # production
retries = 3

[env.local]
base_url = "http://localhost:3000"

# Users come first.
[[test]]
name = "list users"
url = "/users"
query = { page = "1" }

[test.expect]
status = 200 # always
json = { "/0/id" = 1 }

[[test]]
name = "create user"
method = "POST"
url = "/users"
json = { name = "Ada" }
save = { user_id = "/id" }

[test.webhook]
path = "/hooks/users"
"#;

    #[test]
    fn reads_every_part_the_editor_shows() {
        let doc = read(FILE).unwrap();
        assert_eq!(doc.vars[0].value, "https://api.example.com");
        assert_eq!(
            doc.vars[1],
            Row {
                name: "retries".into(),
                value: "3".into(),
                json: true
            }
        );
        assert_eq!(doc.envs[0].name, "local");
        let first = &doc.tests[0];
        assert_eq!(first.method, "");
        assert_eq!(first.query[0].value, "1");
        assert_eq!(first.status, "200");
        assert_eq!(first.expect_json[0].name, "/0/id");
        let second = &doc.tests[1];
        assert_eq!(second.body_kind, BodyKind::Json);
        assert_eq!(second.other, ["webhook"]);
        assert_eq!(second.save[0].value, "/id");
    }

    #[test]
    fn saving_unchanged_keeps_the_file_exactly() {
        let doc = read(FILE).unwrap();
        assert_eq!(apply(FILE, &doc).unwrap(), FILE);
    }

    #[test]
    fn changes_keep_comments_and_untouched_parts() {
        let mut doc = read(FILE).unwrap();
        doc.tests[0].status = "201".into();
        doc.tests[1].headers.push(Row {
            name: "x-trace".into(),
            value: "{{trace}}".into(),
            json: false,
        });
        doc.envs.push(EditEnv {
            name: "staging".into(),
            vars: vec![Row {
                name: "base_url".into(),
                value: "https://staging.example.com".into(),
                json: false,
            }],
        });
        let text = apply(FILE, &doc).unwrap();
        assert!(text.contains("status = 201 # always"), "{text}");
        assert!(text.contains("# Users come first."));
        assert!(text.contains("base_url = \"https://api.example.com\" # production"));
        assert!(
            text.contains("[test.webhook]\npath = \"/hooks/users\""),
            "{text}"
        );
        assert!(text.contains("x-trace"));
        // The new environment goes with the others, above the tests.
        let staging = text.find("[env.staging]").unwrap();
        assert!(staging < text.find("[[test]]").unwrap(), "{text}");
        TestFile::parse(&text).unwrap();
        assert_eq!(read(&text).unwrap().envs.len(), 2);
    }

    #[test]
    fn reordering_and_adding_tests_keeps_each_tests_own_tables() {
        let mut doc = read(FILE).unwrap();
        doc.tests.swap(0, 1);
        doc.tests.push(EditTest {
            name: "health".into(),
            url: "/health".into(),
            status: "200".into(),
            ..EditTest::default()
        });
        let text = apply(FILE, &doc).unwrap();
        let file = TestFile::parse(&text).unwrap();
        let names: Vec<_> = file.tests.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["create user", "list users", "health"]);
        assert!(file.tests[0].webhook.is_some(), "{text}");
        assert_eq!(file.tests[1].expect.status, Some(200));
        assert_eq!(file.tests[2].expect.status, Some(200));
        // The webhook table follows its own test.
        let create = text.find("name = \"create user\"").unwrap();
        let webhook = text.find("[test.webhook]").unwrap();
        let list = text.find("name = \"list users\"").unwrap();
        assert!(create < webhook && webhook < list, "{text}");
    }

    #[test]
    fn removing_everything_optional_leaves_a_plain_test() {
        let mut doc = read(FILE).unwrap();
        let t = &mut doc.tests[0];
        t.query.clear();
        t.status.clear();
        t.expect_json.clear();
        doc.envs.clear();
        doc.vars.clear();
        doc.tests[0].url = "https://e.com/users".into();
        doc.tests.truncate(1);
        let text = apply(FILE, &doc).unwrap();
        assert!(!text.contains("expect") && !text.contains("query") && !text.contains("[env"));
        assert!(!text.contains("[vars]"), "{text}");
        TestFile::parse(&text).unwrap();
    }

    #[test]
    fn mistakes_are_explained() {
        let mut doc = read(FILE).unwrap();
        doc.tests[1].body = "{ not json".into();
        let err = format!("{:#}", apply(FILE, &doc).unwrap_err());
        assert!(
            err.contains("create user") && err.contains("not valid JSON"),
            "{err}"
        );

        let mut doc = read(FILE).unwrap();
        doc.tests[0].status = "abc".into();
        assert!(format!("{:#}", apply(FILE, &doc).unwrap_err()).contains("100 to 599"));

        let mut doc = read(FILE).unwrap();
        doc.vars.push(doc.vars[0].clone());
        assert!(format!("{:#}", apply(FILE, &doc).unwrap_err()).contains("twice"));
    }

    #[test]
    fn a_new_file_gets_everything_in_a_sensible_order() {
        let doc = EditDoc {
            vars: vec![Row {
                name: "base_url".into(),
                value: "https://api.example.com".into(),
                json: false,
            }],
            envs: vec![EditEnv {
                name: "local".into(),
                vars: vec![Row {
                    name: "base_url".into(),
                    value: "http://localhost:3000".into(),
                    json: false,
                }],
            }],
            tests: vec![EditTest {
                name: "home".into(),
                url: "/".into(),
                status: "200".into(),
                ..EditTest::default()
            }],
        };
        let text = apply("", &doc).unwrap();
        let vars = text.find("[vars]").unwrap();
        let env = text.find("[env.local]").unwrap();
        let test = text.find("[[test]]").unwrap();
        let expect = text.find("[test.expect]").unwrap();
        assert!(vars < env && env < test && test < expect, "{text}");
        TestFile::parse(&text).unwrap();
    }

    #[test]
    fn a_curl_command_becomes_a_test() {
        let curl = crate::curl::parse(
            r#"curl -X POST 'https://e.com/users?notify=1' -H 'Content-Type: application/json' -H 'X-Key: k' -d '{"name":"Ada"}'"#,
        )
        .unwrap();
        let test = test_from_curl("from curl", &curl);
        assert_eq!(test.method, "POST");
        assert_eq!(test.url, "https://e.com/users");
        assert_eq!(test.query[0].name, "notify");
        assert_eq!(test.body_kind, BodyKind::Json);
        // `json` sets the Content-Type itself.
        assert_eq!(test.headers.len(), 1);
        let doc = EditDoc {
            tests: vec![test],
            ..EditDoc::default()
        };
        TestFile::parse(&apply("", &doc).unwrap()).unwrap();
    }

    #[test]
    fn grpc_keys_are_kept() {
        let text = "[[test]]\nname = \"hello\"\nurl = \"grpc://localhost:50051\"\ngrpc = \"hello.Greeter/SayHello\"\nproto = \"protos/hello.proto\"\njson = { name = \"Ada\" }\nreceive = 1\n";
        let doc = read(text).unwrap();
        assert_eq!(apply(text, &doc).unwrap(), text);
        // Through the request editor too, with a check added.
        let mut request = crate::toml_bru::read(&doc.tests[0]);
        assert_eq!(
            apply(
                text,
                &EditDoc {
                    tests: vec![crate::toml_bru::write(&doc.tests[0], &request).unwrap()],
                    ..doc.clone()
                }
            )
            .unwrap(),
            text
        );
        request.url = "grpc://localhost:50052".into();
        let saved = apply(
            text,
            &EditDoc {
                tests: vec![crate::toml_bru::write(&doc.tests[0], &request).unwrap()],
                ..doc.clone()
            },
        )
        .unwrap();
        assert_eq!(saved, text.replace("50051", "50052"));
    }

    #[test]
    fn graphql_round_trip() {
        let text = "[[test]]\nname = \"users\"\nurl = \"/api\"\ngraphql = \"\"\"\nquery($n: Int) { users(first: $n) { id } }\n\"\"\"\nvariables = { n = 3 }\n";
        let doc = read(text).unwrap();
        let mut test = doc.tests[0].clone();
        assert_eq!(test.body_kind, BodyKind::Graphql);
        assert_eq!(test.body, "query($n: Int) { users(first: $n) { id } }");
        assert_eq!(test.graphql_vars, "{\n  \"n\": 3\n}");
        // Saved unchanged: the file stays as it was.
        assert_eq!(apply(text, &doc).unwrap(), text);
        // The variables change; switching to no body removes both.
        test.graphql_vars = r#"{"n": 5}"#.into();
        let saved = apply(
            text,
            &EditDoc {
                tests: vec![test.clone()],
                ..doc.clone()
            },
        )
        .unwrap();
        assert!(saved.contains("variables = { n = 5 }"), "{saved}");
        test.body_kind = BodyKind::None;
        let saved = apply(
            text,
            &EditDoc {
                tests: vec![test],
                ..doc
            },
        )
        .unwrap();
        assert!(
            !saved.contains("graphql") && !saved.contains("variables"),
            "{saved}"
        );
    }

    /// A key the editor doesn't show, like the version a file needs,
    /// stays where it is through a save.
    #[test]
    fn keeps_the_version_line() {
        let text = "hermetic = \"1.0\"\n\n[[test]]\nname = \"a\"\nurl = \"/a\"\n";
        let mut doc = read(text).unwrap();
        assert_eq!(apply(text, &doc).unwrap(), text);
        doc.tests[0].url = "/b".into();
        let saved = apply(text, &doc).unwrap();
        assert!(saved.starts_with("hermetic = \"1.0\"\n"), "{saved}");
        assert!(saved.contains("url = \"/b\""), "{saved}");
    }
}
