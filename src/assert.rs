//! Bruno's assertions, like `res.status: eq 200` or `res.body.id: isNumber`,
//! checked in Rust: no JavaScript needed.
//!
//! Ported to Rust from Bruno's assertion runtime
//! (<https://github.com/usebruno/bruno>,
//! packages/bruno-js/src/runtime/assert-runtime.js),
//! Copyright (c) 2022 Anoop M D, Anusree P S and Contributors, MIT License.
//! See THIRD_PARTY.md.
//!
//! The left side is an expression about the response. Hermetic reads the
//! common ones itself: `res.status`, `res.body` with `.key`, `[0]` and
//! `["key"]` after it (and `.length`), `res.headers.name`,
//! `res("path")`, `res.getStatus()`, `res.getBody()` and
//! `res.getHeader("name")`. Anything else is JavaScript, which waits for
//! scripts. The right side is an operator and a value, read the way Bruno
//! reads it: `true`, `false`, `null`, `undefined`, numbers, quoted text,
//! and anything else as text.

use regex::Regex;
use serde_json::Value;

use crate::check::Response;

/// Something about a response that an assertion or a saved variable reads.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Status,
    /// The body, then keys into it (a key may be an array index).
    Body(Vec<String>),
    Header(String),
}

impl Expr {
    /// Reads `res.status`, `res.body.items[0].id` and the like. None means
    /// it's JavaScript that Hermetic can't evaluate yet.
    pub fn parse(text: &str) -> Option<Expr> {
        let text = text.trim();
        match text {
            "res.status" | "res.getStatus()" => return Some(Expr::Status),
            "res.body" | "res.getBody()" => return Some(Expr::Body(Vec::new())),
            _ => {}
        }
        if let Some(path) = text.strip_prefix("res.body") {
            return path_keys(path).map(Expr::Body);
        }
        if let Some(arg) = text
            .strip_prefix("res(")
            .and_then(|a| a.strip_suffix(')'))
            .and_then(quoted)
        {
            return path_keys(&format!(".{arg}")).map(Expr::Body);
        }
        if let Some(arg) = text
            .strip_prefix("res.getHeader(")
            .and_then(|a| a.strip_suffix(')'))
            .and_then(quoted)
        {
            return Some(Expr::Header(arg.to_ascii_lowercase()));
        }
        if let Some(rest) = text.strip_prefix("res.headers") {
            let keys = path_keys(rest)?;
            return match keys.as_slice() {
                [name] => Some(Expr::Header(name.to_ascii_lowercase())),
                _ => None,
            };
        }
        None
    }

    /// What follows a request's name in a `.http` file's reference, like
    /// `response.body.$.items[0].id` (JSONPath), `response.body.*` (the whole
    /// body) or `response.headers.Location`. None for what Hermetic can't
    /// read yet (the request's own parts, XPath, JSONPath filters).
    pub fn parse_reference(path: &str) -> Option<Expr> {
        let rest = path.trim().strip_prefix("response.")?;
        if let Some(name) = rest.strip_prefix("headers.") {
            return Some(Expr::Header(name.trim().to_ascii_lowercase()));
        }
        let body = rest.strip_prefix("body")?;
        if body.is_empty() || body == ".*" {
            return Some(Expr::Body(Vec::new()));
        }
        let json = body.strip_prefix('.')?;
        let json = json.strip_prefix("asJson.").unwrap_or(json);
        let keys = json.strip_prefix('$')?;
        path_keys(keys).map(Expr::Body)
    }

    /// The value in this response, or None if it's not there (JavaScript's
    /// `undefined`). A body that isn't JSON is a string.
    pub fn eval(&self, response: &Response) -> Option<Value> {
        match self {
            Expr::Status => Some(Value::from(response.status)),
            Expr::Header(name) => response
                .headers
                .get(name.as_str())
                .map(|v| Value::from(String::from_utf8_lossy(v.as_bytes()).into_owned())),
            Expr::Body(keys) => {
                let body = serde_json::from_str::<Value>(&response.body)
                    .unwrap_or_else(|_| Value::from(response.body.clone()));
                let mut at = body;
                for key in keys {
                    at = step(&at, key)?;
                }
                Some(at)
            }
        }
    }
}

/// One step into a value: an object key, an array index, or `length`.
fn step(value: &Value, key: &str) -> Option<Value> {
    match value {
        Value::Object(map) => map.get(key).cloned(),
        Value::Array(items) if key == "length" => Some(Value::from(items.len())),
        Value::Array(items) => key
            .parse::<usize>()
            .ok()
            .and_then(|i| items.get(i).cloned()),
        Value::String(s) if key == "length" => Some(Value::from(s.encode_utf16().count())),
        _ => None,
    }
}

/// `"text"` or `'text'`, without the quotes.
fn quoted(arg: &str) -> Option<String> {
    let arg = arg.trim();
    for q in ['"', '\''] {
        if arg.len() >= 2 && arg.starts_with(q) && arg.ends_with(q) {
            return Some(arg[1..arg.len() - 1].to_string());
        }
    }
    None
}

/// `.a.b[0]["c.d"]` into `["a", "b", "0", "c.d"]` (Bruno's `parsePath`).
/// None if it holds anything else, like a method call.
fn path_keys(path: &str) -> Option<Vec<String>> {
    let chars: Vec<char> = path.chars().collect();
    let mut keys = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '.' => {
                i += 1;
                let start = i;
                while i < chars.len()
                    && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '$' | '-'))
                {
                    i += 1;
                }
                if start == i {
                    return None;
                }
                keys.push(chars[start..i].iter().collect());
            }
            '[' => {
                i += 1;
                let mut key = String::new();
                if i < chars.len() && (chars[i] == '"' || chars[i] == '\'') {
                    let quote = chars[i];
                    i += 1;
                    while i < chars.len() && chars[i] != quote {
                        if chars[i] == '\\' && chars.get(i + 1) == Some(&quote) {
                            i += 1;
                        }
                        key.push(chars[i]);
                        i += 1;
                    }
                    i += 1; // the closing quote
                } else {
                    while i < chars.len() && chars[i] != ']' {
                        key.push(chars[i]);
                        i += 1;
                    }
                    if key.parse::<usize>().is_err() {
                        return None;
                    }
                }
                if chars.get(i) != Some(&']') {
                    return None;
                }
                i += 1;
                keys.push(key);
            }
            _ => return None,
        }
    }
    Some(keys)
}

/// The operators of Bruno's assert block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    Eq,
    Neq,
    Gt,
    Gte,
    Lt,
    Lte,
    In,
    NotIn,
    Contains,
    NotContains,
    Length,
    Matches,
    NotMatches,
    StartsWith,
    EndsWith,
    Between,
    IsEmpty,
    IsNotEmpty,
    IsNull,
    IsUndefined,
    IsDefined,
    IsTruthy,
    IsFalsy,
    IsJson,
    IsNumber,
    IsString,
    IsBoolean,
    IsArray,
}

const OPS: [(&str, Op); 28] = [
    ("eq", Op::Eq),
    ("neq", Op::Neq),
    ("gt", Op::Gt),
    ("gte", Op::Gte),
    ("lt", Op::Lt),
    ("lte", Op::Lte),
    ("in", Op::In),
    ("notIn", Op::NotIn),
    ("contains", Op::Contains),
    ("notContains", Op::NotContains),
    ("length", Op::Length),
    ("matches", Op::Matches),
    ("notMatches", Op::NotMatches),
    ("startsWith", Op::StartsWith),
    ("endsWith", Op::EndsWith),
    ("between", Op::Between),
    ("isEmpty", Op::IsEmpty),
    ("isNotEmpty", Op::IsNotEmpty),
    ("isNull", Op::IsNull),
    ("isUndefined", Op::IsUndefined),
    ("isDefined", Op::IsDefined),
    ("isTruthy", Op::IsTruthy),
    ("isFalsy", Op::IsFalsy),
    ("isJson", Op::IsJson),
    ("isNumber", Op::IsNumber),
    ("isString", Op::IsString),
    ("isBoolean", Op::IsBoolean),
    ("isArray", Op::IsArray),
];

impl Op {
    fn name(self) -> &'static str {
        OPS.iter()
            .find(|(_, op)| *op == self)
            .map(|(n, _)| *n)
            .unwrap_or("eq")
    }

    fn is_unary(self) -> bool {
        matches!(
            self,
            Op::IsEmpty
                | Op::IsNotEmpty
                | Op::IsNull
                | Op::IsUndefined
                | Op::IsDefined
                | Op::IsTruthy
                | Op::IsFalsy
                | Op::IsJson
                | Op::IsNumber
                | Op::IsString
                | Op::IsBoolean
                | Op::IsArray
        )
    }
}

/// One line of an assert block: `res.status: eq 200`.
#[derive(Debug, Clone, PartialEq)]
pub struct Assertion {
    /// The left side as written, for messages.
    pub lhs: String,
    pub expr: Expr,
    pub op: Op,
    /// The value to compare with, before `{{variables}}` are filled in.
    pub rhs: String,
}

impl Assertion {
    /// Reads an assertion; Err says why Hermetic can't check it yet.
    pub fn parse(lhs: &str, value: &str) -> Result<Assertion, String> {
        let expr = Expr::parse(lhs).ok_or_else(|| {
            format!(
                "{lhs} is JavaScript, which an assertion can't run: check it with test() in the Tests tab"
            )
        })?;
        // Bruno's parseAssertionOperator: an operator word, then the value;
        // with no known operator, the whole text is compared with `eq`.
        let value = value.trim();
        let (word, rest) = value.split_once(' ').unwrap_or((value, ""));
        let (op, rhs) = match OPS.iter().find(|(name, _)| *name == word) {
            Some((_, op)) if op.is_unary() => (*op, String::new()),
            Some((_, op)) => (*op, rest.to_string()),
            None => (Op::Eq, value.to_string()),
        };
        if matches!(op, Op::Matches | Op::NotMatches) {
            let pattern = rhs
                .strip_prefix('/')
                .and_then(|r| r.strip_suffix('/'))
                .unwrap_or(&rhs);
            // A pattern with {{variables}} is checked once they're filled in.
            if !pattern.contains("{{") {
                Regex::new(pattern).map_err(|e| format!("{lhs}: bad pattern {pattern:?}: {e}"))?;
            }
        }
        Ok(Assertion {
            lhs: lhs.trim().to_string(),
            expr,
            op,
            rhs,
        })
    }

    /// Checks the response; Err says what was expected and what came back.
    pub fn check(&self, response: &Response) -> Result<(), String> {
        let actual = self.expr.eval(response);
        if self.test(actual.as_ref())? {
            Ok(())
        } else {
            let wanted = if self.op.is_unary() {
                self.op.name().to_string()
            } else {
                format!("{} {}", self.op.name(), self.rhs)
            };
            Err(format!(
                "{}: expected {wanted}, got {}",
                self.lhs,
                show(actual.as_ref())
            ))
        }
    }

    /// True if the value passes. Err when the check can't apply at all,
    /// like `gt` on text.
    fn test(&self, actual: Option<&Value>) -> Result<bool, String> {
        let number = |v: Option<&Value>, what: &str| -> Result<f64, String> {
            v.and_then(Value::as_f64)
                .ok_or_else(|| format!("{}: {what} {} is not a number", self.lhs, show(v)))
        };
        let rhs = || literal(&self.rhs);
        let list = || -> Vec<Option<Value>> {
            let text = self.rhs.trim();
            let text = text
                .strip_prefix('[')
                .and_then(|t| t.strip_suffix(']'))
                .unwrap_or(text);
            text.split(',').map(literal).collect()
        };
        Ok(match self.op {
            Op::Eq => strict_eq(actual, rhs().as_ref()),
            Op::Neq => !strict_eq(actual, rhs().as_ref()),
            Op::Gt => number(actual, "the value")? > number(rhs().as_ref(), "the expected value")?,
            Op::Gte => {
                number(actual, "the value")? >= number(rhs().as_ref(), "the expected value")?
            }
            Op::Lt => number(actual, "the value")? < number(rhs().as_ref(), "the expected value")?,
            Op::Lte => {
                number(actual, "the value")? <= number(rhs().as_ref(), "the expected value")?
            }
            Op::In => list().iter().any(|v| strict_eq(actual, v.as_ref())),
            Op::NotIn => !list().iter().any(|v| strict_eq(actual, v.as_ref())),
            Op::Contains | Op::NotContains => {
                let found = contains(actual, rhs().as_ref()).ok_or_else(|| {
                    format!("{}: {} can't contain anything", self.lhs, show(actual))
                })?;
                found == (self.op == Op::Contains)
            }
            Op::Length => {
                let len = match actual {
                    Some(Value::Array(items)) => items.len(),
                    Some(Value::String(s)) => s.encode_utf16().count(),
                    other => return Err(format!("{}: {} has no length", self.lhs, show(other))),
                };
                Some(len as f64) == rhs().as_ref().and_then(Value::as_f64)
            }
            Op::Matches | Op::NotMatches => {
                let pattern = self.rhs.trim();
                let pattern = pattern
                    .strip_prefix('/')
                    .and_then(|p| p.strip_suffix('/'))
                    .unwrap_or(pattern);
                let re =
                    Regex::new(pattern).map_err(|e| format!("{}: bad pattern: {e}", self.lhs))?;
                let found = actual.is_some_and(|v| re.is_match(&as_text(v)));
                found == (self.op == Op::Matches)
            }
            Op::StartsWith | Op::EndsWith => {
                let Some(Value::String(s)) = actual else {
                    return Err(format!("{}: {} is not text", self.lhs, show(actual)));
                };
                let affix = rhs().as_ref().map(as_text).unwrap_or_default();
                if self.op == Op::StartsWith {
                    s.starts_with(&affix)
                } else {
                    s.ends_with(&affix)
                }
            }
            Op::Between => {
                let bounds = list();
                let [low, high] = bounds.as_slice() else {
                    return Err(format!(
                        "{}: between needs two values, like `between 1, 10`",
                        self.lhs
                    ));
                };
                let n = number(actual, "the value")?;
                n >= number(low.as_ref(), "the low end")?
                    && n <= number(high.as_ref(), "the high end")?
            }
            Op::IsEmpty | Op::IsNotEmpty => {
                let empty = match actual {
                    Some(Value::String(s)) => s.is_empty(),
                    Some(Value::Array(a)) => a.is_empty(),
                    Some(Value::Object(o)) => o.is_empty(),
                    other => {
                        return Err(format!(
                            "{}: {} can't be empty or not",
                            self.lhs,
                            show(other)
                        ));
                    }
                };
                empty == (self.op == Op::IsEmpty)
            }
            Op::IsNull => actual == Some(&Value::Null),
            Op::IsUndefined => actual.is_none(),
            Op::IsDefined => actual.is_some(),
            // Bruno's isTruthy and isFalsy mean exactly true and false.
            Op::IsTruthy => actual == Some(&Value::Bool(true)),
            Op::IsFalsy => actual == Some(&Value::Bool(false)),
            Op::IsJson => matches!(actual, Some(Value::Object(_) | Value::Array(_))),
            Op::IsNumber => matches!(actual, Some(Value::Number(_))),
            Op::IsString => matches!(actual, Some(Value::String(_))),
            Op::IsBoolean => matches!(actual, Some(Value::Bool(_))),
            Op::IsArray => matches!(actual, Some(Value::Array(_))),
        })
    }
}

/// A value on the right of an assertion, read as Bruno reads it
/// (`evaluateJsTemplateLiteral`). None is `undefined`.
fn literal(text: &str) -> Option<Value> {
    let text = text.trim();
    match text {
        "true" => return Some(Value::Bool(true)),
        "false" => return Some(Value::Bool(false)),
        "null" => return Some(Value::Null),
        "undefined" => return None,
        "" => return Some(Value::from("")),
        _ => {}
    }
    for q in ['"', '\''] {
        if text.len() >= 2 && text.starts_with(q) && text.ends_with(q) {
            return Some(Value::from(&text[1..text.len() - 1]));
        }
    }
    if let Ok(n) = text.parse::<f64>()
        && n.is_finite()
    {
        // Bruno keeps numbers too big to be exact as text.
        const MAX_SAFE: f64 = 9_007_199_254_740_991.0;
        if n.abs() > MAX_SAFE {
            return Some(Value::from(text));
        }
        return serde_json::Number::from_f64(n).map(Value::Number);
    }
    Some(Value::from(text))
}

/// JavaScript's `===`: numbers by value, and never two objects or arrays.
fn strict_eq(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(Value::Number(x)), Some(Value::Number(y))) => x.as_f64() == y.as_f64(),
        (Some(Value::Object(_) | Value::Array(_)), _) => false,
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

/// Chai's `include`: text in text, or an item in an array.
fn contains(haystack: Option<&Value>, needle: Option<&Value>) -> Option<bool> {
    match haystack? {
        Value::String(s) => Some(s.contains(&needle.map(as_text).unwrap_or_default())),
        Value::Array(items) => Some(items.iter().any(|item| strict_eq(Some(item), needle))),
        _ => None,
    }
}

fn as_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// A value for a message: JSON, or `undefined`. Long ones are cut short.
fn show(value: Option<&Value>) -> String {
    let text = value.map_or("undefined".to_string(), Value::to_string);
    if text.chars().count() > 120 {
        format!("{}…", text.chars().take(120).collect::<String>())
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{HeaderMap, HeaderValue};

    fn response(body: &str) -> Response {
        let mut headers = HeaderMap::new();
        headers.insert("content-type", HeaderValue::from_static("application/json"));
        Response {
            status: 200,
            headers,
            body: body.to_string(),
        }
    }

    const BODY: &str = r#"{"string":"foo","number":123,"numberAsString":"123","null":null,
        "yes":true,"no":false,"items":[1,2,3],"empty":[],"obj":{"a.b":{"c":"d"}},
        "big":"9007199254740991999","text":"hello world"}"#;

    fn check(lhs: &str, rhs: &str) -> Result<(), String> {
        Assertion::parse(lhs, rhs)?.check(&response(BODY))
    }

    #[test]
    fn reads_the_response_like_bruno() {
        let r = response(BODY);
        let eval = |s: &str| Expr::parse(s).unwrap().eval(&r);
        assert_eq!(eval("res.status"), Some(Value::from(200)));
        assert_eq!(eval("res.getStatus()"), Some(Value::from(200)));
        assert_eq!(eval("res.body.items[1]"), Some(Value::from(2)));
        assert_eq!(eval("res.body.items.length"), Some(Value::from(3)));
        assert_eq!(eval(r#"res.body.obj["a.b"].c"#), Some(Value::from("d")));
        assert_eq!(eval("res('obj')"), eval("res.body.obj"));
        assert_eq!(
            eval("res.headers.content-type"),
            Some(Value::from("application/json"))
        );
        assert_eq!(
            eval("res.headers['Content-Type']"),
            Some(Value::from("application/json"))
        );
        assert_eq!(
            eval("res.getHeader('content-type')"),
            Some(Value::from("application/json"))
        );
        assert_eq!(eval("res.body.missing"), None);
        assert_eq!(Expr::parse("res.body.big.toString()"), None);
        assert_eq!(Expr::parse("bru.getVar('x')"), None);
    }

    #[test]
    fn eq_reads_values_as_bruno_does() {
        // From Bruno's own test-assert-combinations.bru.
        assert_eq!(check("res.body.string", "eq foo"), Ok(()));
        assert_eq!(check("res.body.string", "eq 'foo'"), Ok(()));
        assert_eq!(check("res.body.string", "eq \"foo\""), Ok(()));
        assert_eq!(check("res.body.number", "eq 123"), Ok(()));
        assert_eq!(check("res.body.numberAsString", "eq '123'"), Ok(()));
        assert!(check("res.body.numberAsString", "eq 123").is_err());
        assert_eq!(check("res.body.null", "eq null"), Ok(()));
        assert_eq!(check("res.body.yes", "eq true"), Ok(()));
        assert_eq!(check("res.body.big", "eq 9007199254740991999"), Ok(()));
        assert_eq!(check("res.body.missing", "eq undefined"), Ok(()));
        // With no operator, the whole value is compared.
        assert_eq!(check("res.status", "200"), Ok(()));
        assert_eq!(check("res.body.text", "hello world"), Ok(()));
    }

    #[test]
    fn every_operator() {
        let pass = [
            ("res.status", "neq 404"),
            ("res.body.number", "gt 100"),
            ("res.body.number", "gte 123"),
            ("res.body.number", "lt 124"),
            ("res.body.number", "lte 123"),
            ("res.status", "in 200, 201"),
            ("res.status", "in [200,201]"),
            ("res.status", "notIn 400,500"),
            ("res.body.text", "contains world"),
            ("res.body.items", "contains 2"),
            ("res.body.text", "notContains bye"),
            ("res.body.items", "length 3"),
            ("res.body.text", "matches ^hello"),
            ("res.body.text", "matches /w.rld$/"),
            ("res.body.text", "notMatches ^bye"),
            ("res.body.text", "startsWith hello"),
            ("res.body.text", "endsWith world"),
            ("res.body.number", "between 100, 200"),
            ("res.body.empty", "isEmpty"),
            ("res.body.items", "isNotEmpty"),
            ("res.body.null", "isNull"),
            ("res.body.missing", "isUndefined"),
            ("res.body.null", "isDefined"),
            ("res.body.yes", "isTruthy"),
            ("res.body.no", "isFalsy"),
            ("res.body.obj", "isJson"),
            ("res.body.number", "isNumber"),
            ("res.body.string", "isString"),
            ("res.body.yes", "isBoolean"),
            ("res.body.items", "isArray"),
        ];
        for (lhs, rhs) in pass {
            assert_eq!(check(lhs, rhs), Ok(()), "{lhs}: {rhs}");
        }
        let fail = [
            ("res.body.number", "gt 200"),
            ("res.status", "in 201, 204"),
            ("res.body.text", "contains bye"),
            ("res.body.number", "isString"),
            // isTruthy is exactly true, as in Bruno.
            ("res.body.number", "isTruthy"),
            ("res.body.missing", "isDefined"),
        ];
        for (lhs, rhs) in fail {
            assert!(check(lhs, rhs).is_err(), "{lhs}: {rhs}");
        }
    }

    #[test]
    fn says_what_went_wrong() {
        assert_eq!(
            check("res.status", "eq 201"),
            Err("res.status: expected eq 201, got 200".into())
        );
        assert_eq!(
            check("res.body.missing", "isNumber"),
            Err("res.body.missing: expected isNumber, got undefined".into())
        );
        assert!(
            check("res.body.string", "gt 1")
                .unwrap_err()
                .contains("not a number")
        );
        let err = Assertion::parse("res.body.x.toString()", "eq 1").unwrap_err();
        assert!(err.contains("check it with test()"), "{err}");
        let err = Assertion::parse("res.body.x", "matches (").unwrap_err();
        assert!(err.contains("bad pattern"), "{err}");
    }

    #[test]
    fn a_body_that_is_not_json_is_text() {
        let r = response("plain words");
        let a = Assertion::parse("res.body", "eq plain words").unwrap();
        assert_eq!(a.check(&r), Ok(()));
    }
}
