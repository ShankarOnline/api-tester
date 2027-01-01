//! Bruno's `.bru` file format: reading and writing it.
//!
//! Ported to Rust from Bruno's `bruno-lang` package
//! (<https://github.com/usebruno/bruno>, packages/bruno-lang/v2/src),
//! Copyright (c) 2022 Anoop M D, Anusree P S and Contributors, MIT License.
//! See THIRD_PARTY.md.
//!
//! A `.bru` file is a list of blocks, each a name and a body:
//!
//! ```text
//! meta {                      a dictionary: `key: value` lines
//!   name: Get user
//!   seq: 1
//! }
//!
//! body:json {                 text, indented by two spaces
//!   { "name": "Ada" }
//! }
//!
//! vars:secret [               a list
//!   token
//! ]
//! ```
//!
//! Reading keeps each block's exact text, and writing puts it back unless
//! the block changed, so saving a file you edited in one place changes only
//! that place (as with the TOML editor). A changed block is written the way
//! Bruno writes it.

use anyhow::{Result, bail};

/// A whole `.bru` file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BruFile {
    pub blocks: Vec<Block>,
    /// Whatever followed the last block (usually a newline).
    trailing: String,
}

/// One block, like `headers { ... }`.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub name: String,
    pub body: Body,
    /// The blank lines (or anything else) before the block, and the block's
    /// own text as it was read, with the body it was read as. Used to write
    /// an unchanged block back exactly.
    source: Option<Source>,
}

#[derive(Debug, Clone, PartialEq)]
struct Source {
    before: String,
    text: String,
    body: Body,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    /// `key: value` lines.
    Dict(Vec<Pair>),
    /// Free text: a body, a script, docs.
    Text(String),
    /// `[ a, b ]`.
    List(Vec<String>),
}

/// One `key: value` line of a dictionary.
#[derive(Debug, Clone, PartialEq)]
pub struct Pair {
    /// Lines like `@description('...')` or `@number` above the pair, as
    /// written (without the indentation).
    pub annotations: Vec<String>,
    /// `~key: value` turns a header, parameter or variable off.
    pub enabled: bool,
    pub key: String,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// The usual one-line value, trimmed.
    Line(String),
    /// A `'''` block, maybe followed by `@contentType(...)`.
    Multiline {
        text: String,
        content_type: Option<String>,
    },
    /// A list, like `tags: [ smoke ]`.
    List(Vec<String>),
}

impl Value {
    /// The value as text (a list is joined with commas).
    pub fn text(&self) -> String {
        match self {
            Value::Line(s) | Value::Multiline { text: s, .. } => s.clone(),
            Value::List(items) => items.join(", "),
        }
    }
}

impl Pair {
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        let value: String = value.into();
        Pair {
            annotations: Vec::new(),
            enabled: true,
            key: key.into(),
            value: if value.contains('\n') {
                Value::Multiline {
                    text: value,
                    content_type: None,
                }
            } else {
                Value::Line(value)
            },
        }
    }

    /// The annotation `@name` or `@name(...)`, if the pair has one: its
    /// argument (empty when it has none).
    pub fn annotation(&self, name: &str) -> Option<String> {
        self.annotations.iter().find_map(|a| {
            let rest = a.strip_prefix('@')?.strip_prefix(name)?;
            if rest.is_empty() {
                return Some(String::new());
            }
            let arg = rest.strip_prefix('(')?.strip_suffix(')')?;
            Some(unquote_annotation_arg(arg))
        })
    }
}

/// `'text'`, `"text"`, `'''text'''` or plain text, without the quotes.
fn unquote_annotation_arg(arg: &str) -> String {
    let arg = arg.trim();
    if let Some(inner) = arg.strip_prefix("'''").and_then(|a| a.strip_suffix("'''")) {
        return outdent(inner.trim_matches('\n'), 2).trim_end().to_string();
    }
    for q in ['\'', '"'] {
        if arg.len() >= 2 && arg.starts_with(q) && arg.ends_with(q) {
            return arg[1..arg.len() - 1].to_string();
        }
    }
    arg.to_string()
}

impl Block {
    pub fn new(name: impl Into<String>, body: Body) -> Self {
        Block {
            name: name.into(),
            body,
            source: None,
        }
    }

    /// The dictionary's pairs (none for other kinds of block).
    pub fn pairs(&self) -> &[Pair] {
        match &self.body {
            Body::Dict(pairs) => pairs,
            _ => &[],
        }
    }

    /// The value of `key`, if the block is a dictionary that has it on.
    pub fn get(&self, key: &str) -> Option<String> {
        self.pairs()
            .iter()
            .find(|p| p.enabled && p.key == key)
            .map(|p| p.value.text())
    }

    pub fn text(&self) -> Option<&str> {
        match &self.body {
            Body::Text(t) => Some(t),
            _ => None,
        }
    }
}

impl BruFile {
    /// The first block with this name.
    pub fn block(&self, name: &str) -> Option<&Block> {
        self.blocks.iter().find(|b| b.name == name)
    }

    pub fn block_mut(&mut self, name: &str) -> Option<&mut Block> {
        self.blocks.iter_mut().find(|b| b.name == name)
    }

    /// Reads a `.bru` file.
    pub fn parse(text: &str) -> Result<BruFile> {
        let lines: Vec<&str> = text.split('\n').collect();
        let mut file = BruFile::default();
        let mut i = 0;
        // Where the text before the next block starts, as a byte offset.
        let mut gap_start = 0;
        let offsets = line_offsets(&lines);

        while i < lines.len() {
            let line = lines[i].trim_end_matches('\r');
            if line.trim().is_empty() {
                i += 1;
                continue;
            }
            let start = i;
            let (name, open) = block_header(line).ok_or_else(|| {
                anyhow::anyhow!(
                    "line {}: expected a block like `name {{`, found {line:?}",
                    i + 1
                )
            })?;
            let end = closing_line(&lines, i + 1, if open == '[' { ']' } else { '}' })
                .ok_or_else(|| anyhow::anyhow!("line {}: block `{name}` is never closed", i + 1))?;
            let inner: Vec<&str> = lines[i + 1..end]
                .iter()
                .map(|l| l.trim_end_matches('\r'))
                .collect();
            let body =
                if open == '[' {
                    Body::List(list_items(&inner))
                } else if is_text_block(name) {
                    Body::Text(text_body(&inner))
                } else {
                    Body::Dict(dict_pairs(&inner, name == "assert").map_err(|e| {
                        anyhow::anyhow!("in block `{name}` (line {}): {e}", start + 1)
                    })?)
                };
            let block_start = offsets[start];
            let block_end = offsets[end] + lines[end].len();
            file.blocks.push(Block {
                name: name.to_string(),
                body: body.clone(),
                source: Some(Source {
                    before: text[gap_start..block_start].to_string(),
                    text: text[block_start..block_end].to_string(),
                    body,
                }),
            });
            gap_start = block_end;
            i = end + 1;
        }
        file.trailing = text[gap_start.min(text.len())..].to_string();
        Ok(file)
    }

    /// Writes the file: unchanged blocks exactly as they were read, new or
    /// changed ones the way Bruno writes them.
    pub fn to_bru(&self) -> String {
        let mut out = String::new();
        for (n, block) in self.blocks.iter().enumerate() {
            // A block read from the file that now follows a new one at the
            // top: it had nothing before it, so it needs the blank line.
            if let Some(source) = &block.source
                && !out.is_empty()
                && !source.before.contains('\n')
            {
                out.push_str("\n\n");
            }
            match &block.source {
                Some(source) if source.body == block.body => {
                    out.push_str(&source.before);
                    out.push_str(&source.text);
                }
                Some(source) => {
                    out.push_str(&source.before);
                    out.push_str(&write_block(block));
                }
                None => {
                    // Bruno leaves one blank line between blocks.
                    if n > 0 {
                        out.push_str("\n\n");
                    }
                    out.push_str(&write_block(block));
                }
            }
        }
        if self.blocks.iter().any(|b| b.source.is_some()) {
            out.push_str(&self.trailing);
        } else {
            out.push('\n');
        }
        out
    }

    /// Writes every block the way Bruno would, ignoring how it was read.
    pub fn to_bru_canonical(&self) -> String {
        let blocks: Vec<String> = self.blocks.iter().map(write_block).collect();
        format!("{}\n", blocks.join("\n\n"))
    }
}

fn line_offsets(lines: &[&str]) -> Vec<usize> {
    let mut offsets = Vec::with_capacity(lines.len());
    let mut at = 0;
    for line in lines {
        offsets.push(at);
        at += line.len() + 1;
    }
    offsets
}

/// `name {` or `name [`: the name and the bracket.
fn block_header(line: &str) -> Option<(&str, char)> {
    if line.starts_with(char::is_whitespace) {
        return None;
    }
    let trimmed = line.trim_end();
    let open = trimmed.chars().last().filter(|c| *c == '{' || *c == '[')?;
    let name = trimmed[..trimmed.len() - 1].trim_end();
    if name.is_empty() || name.contains(char::is_whitespace) {
        return None;
    }
    Some((name, open))
}

/// The line that closes a block: one starting with `}` (or `]`) with no
/// indentation, as in Bruno's grammar (`tagend = nl "}"`).
fn closing_line(lines: &[&str], from: usize, close: char) -> Option<usize> {
    (from..lines.len()).find(|&i| lines[i].starts_with(close))
}

/// Blocks whose body is free text rather than `key: value` lines.
fn is_text_block(name: &str) -> bool {
    const DICT_BODIES: [&str; 5] = [
        "body:form-urlencoded",
        "body:multipart-form",
        "body:file",
        "body:grpc",
        "body:ws",
    ];
    (name == "body" || name.starts_with("body:")) && !DICT_BODIES.contains(&name)
        || name.starts_with("script:")
        || matches!(name, "tests" | "docs" | "example")
}

/// A text body: leading blank lines dropped, two spaces of indentation
/// taken off each line (Bruno's `outdentString`).
fn text_body(inner: &[&str]) -> String {
    let first = inner
        .iter()
        .position(|l| !l.is_empty())
        .unwrap_or(inner.len());
    outdent(&inner[first..].join("\n"), 2)
}

fn outdent(text: &str, spaces: usize) -> String {
    let indent = " ".repeat(spaces);
    text.split('\n')
        .map(|l| l.strip_prefix(indent.as_str()).unwrap_or(l))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Indents every line, empty ones too, as Bruno's `indentString` does.
fn indent(text: &str, spaces: usize) -> String {
    let indent = " ".repeat(spaces);
    text.split('\n')
        .map(|l| format!("{indent}{l}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `a, b` or one item per line.
fn list_items(inner: &[&str]) -> Vec<String> {
    inner
        .iter()
        .flat_map(|l| l.split(','))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

fn dict_pairs(inner: &[&str], assert: bool) -> Result<Vec<Pair>> {
    let mut pairs = Vec::new();
    let mut annotations = Vec::new();
    let mut i = 0;
    while i < inner.len() {
        let line = inner[i].trim();
        i += 1;
        if line.is_empty() {
            continue;
        }
        // An annotation: `@name`, `@name(arg)`, or `@name('''` over lines.
        if line.starts_with('@') && !is_pair_line(line, assert) {
            let mut text = line.to_string();
            if text.contains("('''") && !text[text.find("('''").unwrap() + 4..].contains("'''") {
                while i < inner.len() {
                    let next = inner[i];
                    i += 1;
                    text.push('\n');
                    // Kept relative to the pair, as `indent` puts it back.
                    text.push_str(next.strip_prefix("  ").unwrap_or(next));
                    if next.trim_start().starts_with("'''") {
                        break;
                    }
                }
            }
            annotations.push(text);
            continue;
        }

        let (enabled, key, rest) = split_pair(line, assert)
            .ok_or_else(|| anyhow::anyhow!("expected `key: value`, found {line:?}"))?;
        let value = if rest == "'''" || rest.starts_with("''' ") {
            // `'''`, then lines indented by four spaces, then `'''`.
            let mut text_lines = Vec::new();
            let mut closing = None;
            while i < inner.len() {
                let next = inner[i];
                i += 1;
                if next.trim_start().starts_with("'''") {
                    closing = Some(next.trim_start()[3..].trim().to_string());
                    break;
                }
                text_lines.push(next.get(4..).unwrap_or("").to_string());
            }
            let Some(after) = closing else {
                bail!("the ''' value of {key:?} is never closed");
            };
            let content_type = after
                .strip_prefix("@contentType(")
                .and_then(|s| s.strip_suffix(')'))
                .map(String::from);
            Value::Multiline {
                text: text_lines.join("\n").trim().to_string(),
                content_type,
            }
        } else if rest == "[" {
            let mut items = Vec::new();
            while i < inner.len() {
                let next = inner[i].trim();
                i += 1;
                if next == "]" {
                    break;
                }
                if !next.is_empty() {
                    items.push(next.to_string());
                }
            }
            Value::List(items)
        } else {
            Value::Line(rest.to_string())
        };
        pairs.push(Pair {
            annotations: std::mem::take(&mut annotations),
            enabled,
            key,
            value,
        });
    }
    Ok(pairs)
}

/// An `@...` line is a pair, not an annotation, when it has `key: value`
/// with nothing but key characters before the colon (`@key: v` is rare,
/// but possible in an assert block).
fn is_pair_line(line: &str, assert: bool) -> bool {
    if !assert {
        return false;
    }
    match line.find(':') {
        Some(colon) => !line[..colon].contains('('),
        None => false,
    }
}

/// `~"quoted key": value` or `key: value`: whether it's on, the key, and
/// the value (trimmed).
fn split_pair(line: &str, assert: bool) -> Option<(bool, String, &str)> {
    let (enabled, line) = match line.strip_prefix('~') {
        Some(rest) => (false, rest),
        None => (true, line),
    };
    if let Some(rest) = line.strip_prefix('"') {
        // A quoted key, with \" inside.
        let mut key = String::new();
        let mut chars = rest.char_indices();
        while let Some((at, c)) = chars.next() {
            match c {
                '\\' if rest[at + 1..].starts_with('"') => {
                    key.push('"');
                    chars.next();
                }
                '"' => {
                    let after = rest[at + 1..].trim_start().strip_prefix(':')?;
                    return Some((enabled, key, after.trim()));
                }
                c => key.push(c),
            }
        }
        return None;
    }
    let colon = line.find(':')?;
    let key = line[..colon].trim();
    if key.is_empty() || (!assert && key.contains(char::is_whitespace)) {
        return None;
    }
    Some((enabled, key.to_string(), line[colon + 1..].trim()))
}

/// A block the way Bruno's `jsonToBru` writes it.
fn write_block(block: &Block) -> String {
    match &block.body {
        Body::Text(text) => format!("{} {{\n{}\n}}", block.name, indent(text, 2)),
        Body::List(items) => format!("{} [\n{}\n]", block.name, indent(&items.join(",\n"), 2)),
        Body::Dict(pairs) => {
            let mut out = format!("{} {{\n", block.name);
            for pair in pairs {
                for annotation in &pair.annotations {
                    out.push_str(&indent(annotation, 2));
                    out.push('\n');
                }
                let key = write_key(&pair.key, block.name == "assert");
                let off = if pair.enabled { "" } else { "~" };
                match &pair.value {
                    Value::Line(v) => out.push_str(&format!("  {off}{key}: {v}\n")),
                    Value::Multiline { text, content_type } => {
                        out.push_str(&format!("  {off}{key}: '''\n{}\n  '''", indent(text, 4)));
                        if let Some(ct) = content_type {
                            out.push_str(&format!(" @contentType({ct})"));
                        }
                        out.push('\n');
                    }
                    Value::List(items) => {
                        out.push_str(&format!("  {off}{key}: [\n"));
                        for item in items {
                            out.push_str(&format!("    {item}\n"));
                        }
                        out.push_str("  ]\n");
                    }
                }
            }
            out.push('}');
            out
        }
    }
}

/// Keys with `:`, `"`, `{`, `}` or a space are quoted (Bruno's
/// `getKeyString`); assertion keys are written as they are.
fn write_key(key: &str, assert: bool) -> String {
    if !assert && key.contains([':', '"', '{', '}', ' ']) {
        format!("\"{}\"", key.replace('"', "\\\""))
    } else {
        key.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUEST: &str = r#"meta {
  name: echo json
  type: http
  seq: 2
}

post {
  url: {{host}}/api/echo/json
  body: json
  auth: none
}

headers {
  foo: bar
  ~x-off: no
  "a key": quoted
}

auth:bearer {
  token: {{token}}
}

body:json {
  {
    "hello": "bruno"
  }
}

assert {
  res.status: eq 200
  res.body.a b: isDefined
}

vars:pre-request {
  @number
  count: 3
  @object
  obj: '''
    {"scope":"collection"}
  '''
}

tests {
  test("ok", function() {
    expect(res.status).to.equal(200);
  });
}
"#;

    #[test]
    fn reads_every_kind_of_block() {
        let file = BruFile::parse(REQUEST).unwrap();
        let names: Vec<&str> = file.blocks.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "meta",
                "post",
                "headers",
                "auth:bearer",
                "body:json",
                "assert",
                "vars:pre-request",
                "tests"
            ]
        );
        assert_eq!(file.block("meta").unwrap().get("seq").as_deref(), Some("2"));
        let headers = file.block("headers").unwrap().pairs();
        assert!(!headers[1].enabled);
        assert_eq!(headers[1].key, "x-off");
        assert_eq!(headers[2].key, "a key");
        assert_eq!(
            file.block("auth:bearer").unwrap().get("token").as_deref(),
            Some("{{token}}")
        );
        // Bruno writes an empty value as `key: `, with the space.
        let empty = BruFile::parse("auth:bearer {\n  token: \n}\n").unwrap();
        assert_eq!(
            empty.block("auth:bearer").unwrap().get("token").as_deref(),
            Some("")
        );
        assert_eq!(empty.to_bru_canonical(), "auth:bearer {\n  token: \n}\n");
        assert_eq!(
            file.block("body:json").unwrap().text(),
            Some("{\n  \"hello\": \"bruno\"\n}")
        );
        let asserts = file.block("assert").unwrap().pairs();
        assert_eq!(asserts[1].key, "res.body.a b");
        let vars = file.block("vars:pre-request").unwrap().pairs();
        assert_eq!(vars[0].annotation("number"), Some(String::new()));
        assert_eq!(vars[1].value.text(), "{\"scope\":\"collection\"}");
    }

    #[test]
    fn writes_back_exactly_and_the_way_bruno_does() {
        let file = BruFile::parse(REQUEST).unwrap();
        assert_eq!(file.to_bru(), REQUEST);
        assert_eq!(file.to_bru_canonical(), REQUEST);
    }

    #[test]
    fn a_change_rewrites_only_its_block() {
        let text = "meta {\n  name: a\n}\n\n\nget {\n  url:   http://x   \n}\n";
        let mut file = BruFile::parse(text).unwrap();
        assert_eq!(file.to_bru(), text);
        let Body::Dict(pairs) = &mut file.block_mut("meta").unwrap().body else {
            panic!()
        };
        pairs[0].value = Value::Line("b".into());
        // The odd spacing in `get` is kept; only `meta` is rewritten.
        assert_eq!(
            file.to_bru(),
            "meta {\n  name: b\n}\n\n\nget {\n  url:   http://x   \n}\n"
        );
    }

    #[test]
    fn reads_environments_with_secret_lists() {
        let env = "vars {\n  host: http://localhost:8080\n  env.var1: one\n}\nvars:secret [\n  token,\n  other\n]\n";
        let file = BruFile::parse(env).unwrap();
        assert_eq!(
            file.block("vars").unwrap().get("env.var1").as_deref(),
            Some("one")
        );
        assert_eq!(
            file.block("vars:secret").unwrap().body,
            Body::List(vec!["token".into(), "other".into()])
        );
        assert_eq!(file.to_bru(), env);
    }

    #[test]
    fn multiline_annotations_and_content_types() {
        let text = "headers {\n  @description('''\n    one\n    two\n  ''')\n  token: x\n}\n\nbody:multipart-form {\n  file: @file(a.png) @contentType(image/png)\n  data: '''\n    a\n    b\n  ''' @contentType(text/plain)\n}\n";
        let file = BruFile::parse(text).unwrap();
        let token = &file.block("headers").unwrap().pairs()[0];
        assert_eq!(token.annotation("description").as_deref(), Some("one\ntwo"));
        let data = &file.block("body:multipart-form").unwrap().pairs()[1];
        assert_eq!(
            data.value,
            Value::Multiline {
                text: "a\nb".into(),
                content_type: Some("text/plain".into())
            }
        );
        assert_eq!(file.to_bru_canonical(), text);
    }

    #[test]
    fn explains_what_is_wrong() {
        let err = BruFile::parse("meta {\n  name: a\n")
            .unwrap_err()
            .to_string();
        assert!(err.contains("never closed"), "{err}");
        let err = BruFile::parse("  oops\n").unwrap_err().to_string();
        assert!(err.contains("line 1"), "{err}");
        let err = BruFile::parse("headers {\n  no colon here\n}\n")
            .unwrap_err()
            .to_string();
        assert!(err.contains("key: value"), "{err}");
    }

    /// Every `.bru` file of Bruno's own test collection reads, and writes
    /// back exactly. Set BRUNO_COLLECTION to a checkout of
    /// packages/bruno-tests/collection to run it.
    #[test]
    fn bruno_test_collection_round_trips() {
        let Ok(root) = std::env::var("BRUNO_COLLECTION") else {
            return;
        };
        let mut files = Vec::new();
        let mut dirs = vec![std::path::PathBuf::from(root)];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "bru") {
                    files.push(path);
                }
            }
        }
        assert!(files.len() > 100, "found only {} files", files.len());
        let mut canonical_differs = Vec::new();
        for path in &files {
            let text = std::fs::read_to_string(path).unwrap();
            let file =
                BruFile::parse(&text).unwrap_or_else(|e| panic!("{}: {e:#}", path.display()));
            assert_eq!(file.to_bru(), text, "{}", path.display());
            if file.to_bru_canonical() != text {
                canonical_differs.push(path.display().to_string());
            }
        }
        eprintln!(
            "{} files; {} not exactly as Bruno would write them: {:#?}",
            files.len(),
            canonical_differs.len(),
            canonical_differs
        );
    }
}
