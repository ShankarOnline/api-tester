//! Writing YAML the way Bruno writes OpenCollection files, so a file
//! Hermetic saves looks like one Bruno saved and git diffs stay small.
//!
//! Bruno uses the `yaml` package with `indent: 2`, `lineWidth: 0` (no
//! folding) and plain strings where they're safe, then adds a blank line
//! before each top-level block (`info`, `http`, `runtime`...). This module
//! follows those rules for JSON-like values: strings are plain when they
//! read back as the same string, quoted (double, or single when they hold a
//! `"` and no `'`) when not, and written as `|` blocks when they have
//! several lines.
//!
//! Follows Bruno's `stringifyYml`
//! (<https://github.com/usebruno/bruno>, packages/bruno-filestore/src/formats/yml/utils.ts),
//! Copyright (c) 2022 Anoop M D, Anusree P S and Contributors, MIT License,
//! and the `yaml` package's defaults. See THIRD_PARTY.md.

use serde_json::Value;

/// Top-level keys Bruno puts a blank line before.
const BLOCK_KEYS: [&str; 12] = [
    "info",
    "http",
    "graphql",
    "grpc",
    "websocket",
    "routes",
    "runtime",
    "settings",
    "examples",
    "docs",
    "items",
    "request",
];

/// A whole document, as Bruno writes it.
pub fn to_string(value: &Value) -> String {
    let mut out = String::new();
    write_node(value, 0, &mut out);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    // A blank line before each top-level block, as Bruno adds them.
    let mut result: Vec<&str> = Vec::new();
    for (i, line) in out.split('\n').enumerate() {
        if i > 0 && !line.starts_with(' ') && !line.starts_with('\t') {
            let key = line.split(':').next().unwrap_or_default();
            if BLOCK_KEYS.contains(&key) && result.last().is_some_and(|l| !l.trim().is_empty()) {
                result.push("");
            }
        }
        result.push(line);
    }
    result.join("\n")
}

/// A value at the top of a document or on its own lines, `indent` spaces
/// in.
fn write_node(value: &Value, indent: usize, out: &mut String) {
    match value {
        Value::Object(map) if !map.is_empty() => {
            for (key, v) in map {
                out.push_str(&" ".repeat(indent));
                write_entry(key, v, indent, out);
            }
        }
        Value::Array(items) if !items.is_empty() => {
            for item in items {
                out.push_str(&" ".repeat(indent));
                write_item(item, indent, out);
            }
        }
        other => {
            out.push_str(&inline(other, indent));
            out.push('\n');
        }
    }
}

/// `key: value` (the key's indent is already written).
fn write_entry(key: &str, value: &Value, indent: usize, out: &mut String) {
    out.push_str(&scalar_string(key, indent, true));
    out.push(':');
    match value {
        Value::Object(m) if !m.is_empty() => {
            out.push('\n');
            write_node(value, indent + 2, out);
        }
        Value::Array(a) if !a.is_empty() => {
            out.push('\n');
            write_node(value, indent + 2, out);
        }
        other => {
            out.push(' ');
            out.push_str(&inline(other, indent));
            out.push('\n');
        }
    }
}

/// `- item` (the dash's indent is already written).
fn write_item(value: &Value, indent: usize, out: &mut String) {
    out.push_str("- ");
    match value {
        Value::Object(map) if !map.is_empty() => {
            // The first key goes on the dash's line, the rest under it.
            for (i, (key, v)) in map.iter().enumerate() {
                if i > 0 {
                    out.push_str(&" ".repeat(indent + 2));
                }
                write_entry(key, v, indent + 2, out);
            }
        }
        Value::Array(items) if !items.is_empty() => {
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(&" ".repeat(indent + 2));
                }
                write_item(item, indent + 2, out);
            }
        }
        other => {
            out.push_str(&inline(other, indent));
            out.push('\n');
        }
    }
}

/// A scalar (or empty collection) on the current line. A string of
/// several lines becomes a `|` block whose lines go `indent + 2` in.
fn inline(value: &Value, indent: usize) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => scalar_string(s, indent, false),
        Value::Array(_) => "[]".into(),
        Value::Object(_) => "{}".into(),
    }
}

fn scalar_string(s: &str, indent: usize, key: bool) -> String {
    // Control characters (other than tab and newline) are always written
    // double-quoted, with escapes.
    if s.chars().any(|c| c.is_control() && c != '\t' && c != '\n') {
        return double_quoted(s);
    }
    if s.contains('\n') && !key {
        // A block can't end with a line of only spaces.
        let last = s.rsplit('\n').next().unwrap_or_default();
        if !last.is_empty() && last.trim_matches([' ', '\t']).is_empty() {
            return quoted(s);
        }
        return block_literal(s, indent);
    }
    if plain_ok(s) {
        s.to_string()
    } else {
        quoted(s)
    }
}

/// `|` with Bruno's chomping: `|-` without a final newline, `|` with one,
/// `|+` with more.
fn block_literal(s: &str, indent: usize) -> String {
    let trailing = s.len() - s.trim_end_matches('\n').len();
    let chomp = match trailing {
        0 => "-",
        1 => "",
        _ => "+",
    };
    let body = s.trim_end_matches('\n');
    // A first line starting with a space needs the indentation said.
    let marker = if body.starts_with(' ') { "2" } else { "" };
    let pad = " ".repeat(indent + 2);
    let mut out = format!("|{marker}{chomp}");
    for line in body.split('\n') {
        out.push('\n');
        if !line.is_empty() {
            out.push_str(&pad);
            out.push_str(line);
        }
    }
    for _ in 1..trailing {
        out.push('\n');
    }
    out
}

/// True if `s` written plain reads back as the same string: the `yaml`
/// package's test, `^[\n\t ,[\]{}#&*!|>'"%@`]|^[?-]$|^[?-][ \t]|[\n:][ \t]|[ \t]\n|[\n\t ]#|[\n\t :]$`,
/// then whether it would read as null, a boolean or a number.
fn plain_ok(s: &str) -> bool {
    let Some(first) = s.chars().next() else {
        return false;
    };
    if "\n\t ,[]{}#&*!|>'\"%@`".contains(first) {
        return false;
    }
    if matches!(first, '?' | '-') {
        match s.chars().nth(1) {
            None | Some(' ' | '\t') => return false,
            _ => {}
        }
    }
    let chars: Vec<char> = s.chars().collect();
    for w in chars.windows(2) {
        let bad = matches!(
            (w[0], w[1]),
            ('\n' | ':', ' ' | '\t') | (' ' | '\t', '\n') | ('\n' | '\t' | ' ', '#')
        );
        if bad {
            return false;
        }
    }
    if matches!(chars.last(), Some('\n' | '\t' | ' ' | ':')) {
        return false;
    }
    // Text that would read as something else: null, a boolean, a number.
    !looks_typed(s)
}

/// YAML 1.2 core schema: what plain text means other than a string.
fn looks_typed(s: &str) -> bool {
    if matches!(
        s,
        "null" | "Null" | "NULL" | "~" | "true" | "True" | "TRUE" | "false" | "False" | "FALSE"
    ) {
        return true;
    }
    let unsigned = s.strip_prefix(['-', '+']).unwrap_or(s);
    if matches!(unsigned, ".inf" | ".Inf" | ".INF") || matches!(s, ".nan" | ".NaN" | ".NAN") {
        return true;
    }
    if let Some(hex) = s.strip_prefix("0x") {
        return !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit());
    }
    if let Some(oct) = s.strip_prefix("0o") {
        return !oct.is_empty() && oct.chars().all(|c| ('0'..='7').contains(&c));
    }
    // [-+]? ( digits [. digits?] | . digits ) ([eE][-+]? digits)?
    let body = s.strip_prefix(['-', '+']).unwrap_or(s);
    let (mantissa, exponent) = match body.find(['e', 'E']) {
        Some(i) => (&body[..i], Some(&body[i + 1..])),
        None => (body, None),
    };
    let digits = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit());
    let mantissa_ok = match mantissa.split_once('.') {
        Some((a, b)) => (digits(a) && (b.is_empty() || digits(b))) || (a.is_empty() && digits(b)),
        None => digits(mantissa),
    };
    let exponent_ok = exponent.is_none_or(|e| digits(e.strip_prefix(['-', '+']).unwrap_or(e)));
    mantissa_ok && exponent_ok
}

/// Single quotes for text with a `"` and no `'`, double quotes otherwise.
fn quoted(s: &str) -> String {
    if s.contains('"') && !s.contains('\'') && !s.contains('\n') {
        return format!("'{s}'");
    }
    double_quoted(s)
}

fn double_quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => out.push_str(&format!("\\x{:02X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn writes_like_bruno() {
        let doc = json!({
            "info": { "name": "Create user", "type": "http", "seq": 2 },
            "http": {
                "method": "POST",
                "url": "{{host}}/users",
                "headers": [{ "name": "x-app", "value": "hermetic" }, { "name": "x-off", "value": "", "disabled": true }],
                "body": { "type": "json", "data": "{\n  \"name\": \"Ada\"\n}" },
                "auth": "inherit"
            },
            "runtime": {
                "assertions": [{ "expression": "res.status", "operator": "eq", "value": "201" }]
            },
            "docs": "Makes a user."
        });
        assert_eq!(
            to_string(&doc),
            "info:\n  name: Create user\n  type: http\n  seq: 2\n\nhttp:\n  method: POST\n  url: \"{{host}}/users\"\n  headers:\n    - name: x-app\n      value: hermetic\n    - name: x-off\n      value: \"\"\n      disabled: true\n  body:\n    type: json\n    data: |-\n      {\n        \"name\": \"Ada\"\n      }\n  auth: inherit\n\nruntime:\n  assertions:\n    - expression: res.status\n      operator: eq\n      value: \"201\"\n\ndocs: Makes a user.\n"
        );
    }

    #[test]
    fn quotes_only_what_needs_it() {
        for plain in [
            "hermetic",
            "res.body.id",
            "application/json",
            "a-b",
            "1.0.0",
            "-x",
            "Bearer {{token}}",
            "http://localhost:3000",
        ] {
            assert_eq!(scalar_string(plain, 0, false), plain, "{plain}");
        }
        for (raw, out) in [
            ("", "\"\""),
            ("201", "\"201\""),
            ("true", "\"true\""),
            ("null", "\"null\""),
            ("1e3", "\"1e3\""),
            ("{{host}}", "\"{{host}}\""),
            ("a: b", "\"a: b\""),
            (" lead", "\" lead\""),
            ("say \"hi\"", "say \"hi\""),
            ("\"hi\" there", "'\"hi\" there'"),
            ("a #b", "\"a #b\""),
            ("x:", "\"x:\""),
            (".inf", "\".inf\""),
            ("- x", "\"- x\""),
            ("#tag", "\"#tag\""),
        ] {
            assert_eq!(scalar_string(raw, 0, false), out, "{raw}");
        }
    }

    #[test]
    fn what_it_writes_reads_back_the_same() {
        let doc = json!({
            "a": ["", "201", "x: y", "it's", "say \"hi\"", "line\nnext\n", "two\n\n", " lead\nx", "tab\there"],
            "b": { "empty": [], "none": {}, "n": 1.5, "t": true, "z": null }
        });
        let text = to_string(&doc);
        let back: Value = serde_yaml_ng::from_str(&text).unwrap();
        assert_eq!(back, doc, "{text}");
    }

    /// Bruno's own YAML files, read and written again: every one reads back
    /// as the same data, and most come back byte for byte (the rest are
    /// hand-written, in a style Bruno's own save would also change). Set
    /// BRUNO_E2E to a checkout of Bruno's e2e/tests.
    #[test]
    fn bruno_files_write_back_the_same() {
        let Ok(root) = std::env::var("BRUNO_E2E") else {
            return;
        };
        let mut dirs = vec![std::path::PathBuf::from(root)];
        let (mut same, mut total, mut differ) = (0, 0, Vec::new());
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if path.is_dir() {
                    dirs.push(path);
                } else if name.ends_with(".yml")
                    && path.components().any(|c| c.as_os_str() == "fixtures")
                {
                    let text = std::fs::read_to_string(&path).unwrap();
                    let Ok(value) = serde_yaml_ng::from_str::<Value>(&text) else {
                        continue;
                    };
                    total += 1;
                    let out = to_string(&value);
                    let back: Value = serde_yaml_ng::from_str(&out).unwrap();
                    assert_eq!(
                        back,
                        value,
                        "{} reads back differently:\n{out}",
                        path.display()
                    );
                    if out == text {
                        same += 1;
                    } else {
                        let line = text
                            .lines()
                            .zip(out.lines())
                            .position(|(a, b)| a != b)
                            .unwrap_or(0);
                        differ.push(format!(
                            "{}:{}\n  file: {:?}\n  ours: {:?}",
                            path.display(),
                            line + 1,
                            text.lines().nth(line).unwrap_or(""),
                            out.lines().nth(line).unwrap_or("")
                        ));
                    }
                }
            }
        }
        eprintln!("{same} of {total} write back byte for byte");
        if std::env::var("SHOW_DIFFERENCES").is_ok() {
            for d in &differ {
                eprintln!("{d}");
            }
        }
        assert!(total > 300 && same * 2 > total, "{same} of {total}");
    }
}
