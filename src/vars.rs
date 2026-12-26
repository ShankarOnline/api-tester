//! Variables: `{{name}}` placeholders in test files.

use std::collections::HashMap;

use anyhow::{Result, bail};
use serde_json::Value;

/// Variable name -> value. Values keep their JSON type (string, number, ...).
pub type Vars = HashMap<String, Value>;

/// Variable names use letters, digits and `_`.
pub fn is_valid_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A piece of text: either plain text or a `{{name}}` placeholder.
enum Piece<'a> {
    Text(&'a str),
    Var(&'a str),
}

/// Splits text into plain text and placeholders. Braces around something
/// that is not a valid name (like `{{"a":1}}`) stay as plain text.
fn pieces(mut s: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    while let Some(start) = s.find("{{") {
        let after = &s[start + 2..];
        let Some(len) = after.find("}}") else { break };
        let name = after[..len].trim();
        if !is_valid_name(name) {
            out.push(Piece::Text(&s[..start + 2]));
            s = after;
            continue;
        }
        if start > 0 {
            out.push(Piece::Text(&s[..start]));
        }
        out.push(Piece::Var(name));
        s = &after[len + 2..];
    }
    if !s.is_empty() {
        out.push(Piece::Text(s));
    }
    out
}

/// The names of all placeholders in `s`.
pub fn placeholders(s: &str) -> Vec<&str> {
    pieces(s)
        .into_iter()
        .filter_map(|piece| match piece {
            Piece::Var(name) => Some(name),
            Piece::Text(_) => None,
        })
        .collect()
}

/// Fills in every placeholder in `s`.
pub fn render(s: &str, vars: &Vars) -> Result<String> {
    let mut out = String::new();
    for piece in pieces(s) {
        match piece {
            Piece::Text(text) => out.push_str(text),
            Piece::Var(name) => out.push_str(&as_text(lookup(name, vars)?)),
        }
    }
    Ok(out)
}

/// Fills in placeholders in every string inside a JSON value.
pub fn render_json(value: &Value, vars: &Vars) -> Result<Value> {
    Ok(match value {
        Value::String(s) => match pieces(s).as_slice() {
            // The whole string is one variable: keep its type, so a saved
            // number 7 stays 7 instead of becoming the text "7".
            [Piece::Var(name)] => lookup(name, vars)?.clone(),
            _ => Value::String(render(s, vars)?),
        },
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| render_json(item, vars))
                .collect::<Result<_>>()?,
        ),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| Ok((key.clone(), render_json(item, vars)?)))
                .collect::<Result<_>>()?,
        ),
        other => other.clone(),
    })
}

fn lookup<'v>(name: &str, vars: &'v Vars) -> Result<&'v Value> {
    match vars.get(name) {
        Some(value) => Ok(value),
        None => bail!("unknown variable {{{{{name}}}}}"),
    }
}

/// How a value looks inside text: strings without quotes, the rest as JSON.
fn as_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Parses `--var name=value` from the command line.
pub fn parse_cli_var(s: &str) -> Result<(String, Value), String> {
    let (name, value) = s
        .split_once('=')
        .ok_or_else(|| format!("expected name=value, got {s:?}"))?;
    if !is_valid_name(name) {
        return Err(format!(
            "bad variable name {name:?}: use letters, digits and _"
        ));
    }
    Ok((name.to_string(), Value::String(value.to_string())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn vars() -> Vars {
        Vars::from([
            ("base".to_string(), json!("http://localhost:8080")),
            ("id".to_string(), json!(7)),
        ])
    }

    #[test]
    fn finds_placeholders() {
        assert_eq!(placeholders("{{base}}/users/{{ id }}"), ["base", "id"]);
        assert!(placeholders("no placeholders").is_empty());
    }

    #[test]
    fn renders_text() {
        assert_eq!(
            render("{{base}}/users/{{id}}?x=1", &vars()).unwrap(),
            "http://localhost:8080/users/7?x=1"
        );
    }

    #[test]
    fn unknown_variable_is_an_error() {
        let err = render("{{nope}}", &vars()).unwrap_err();
        assert_eq!(err.to_string(), "unknown variable {{nope}}");
    }

    #[test]
    fn braces_that_are_not_placeholders_stay() {
        assert_eq!(
            render(r#"{{"a":1}} {{ }} {{open"#, &vars()).unwrap(),
            r#"{{"a":1}} {{ }} {{open"#
        );
    }

    #[test]
    fn whole_string_variable_keeps_its_type() {
        let rendered =
            render_json(&json!({ "id": "{{id}}", "label": "user {{id}}" }), &vars()).unwrap();
        assert_eq!(rendered, json!({ "id": 7, "label": "user 7" }));
    }

    #[test]
    fn renders_nested_json() {
        let rendered = render_json(&json!([{ "ids": ["{{id}}", 1] }]), &vars()).unwrap();
        assert_eq!(rendered, json!([{ "ids": [7, 1] }]));
    }

    #[test]
    fn parses_cli_var() {
        assert_eq!(
            parse_cli_var("base=http://a=b").unwrap(),
            ("base".to_string(), json!("http://a=b"))
        );
        assert!(parse_cli_var("no-equals").is_err());
        assert!(parse_cli_var("bad name=1").is_err());
    }
}
