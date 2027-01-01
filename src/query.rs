//! Picking values out of a JSON response, three ways:
//!
//! - **JSON Pointer** (`/items/0/id`), as test files have always used;
//! - **JSONPath** (`$.items[?(@.price < 10)].name`, RFC 9535), the
//!   standard, for filters and wildcards;
//! - **Bruno's query** (`..items.amount`, `orders[0].id`): a path where a
//!   name reaches into every item of an array, `..` searches at any
//!   depth, `[n]` indexes and `[?]` filters. This is what `res('...')`
//!   takes in scripts; [`get`] is the same in Rust.
//!
//! The query is ported to Rust from Bruno
//! (<https://github.com/usebruno/bruno>, packages/bruno-query/src/index.ts),
//! Copyright (c) 2022 Anoop M D, Anusree P S and Contributors, MIT License.
//! See THIRD_PARTY.md.
//!
//! [`filter`] takes any of the three, for the app's response filter and
//! `hermetic send --filter`; [`lookup`] takes a pointer or JSONPath, for
//! `expect.json` and `save` in test files.

use anyhow::{Context, Result, bail};
use serde_json::Value;

/// One step of a Bruno query.
#[derive(Debug, PartialEq)]
enum Token {
    /// `.`: the next name is looked for here.
    Dot,
    /// `..`: the next name is looked for here and at any depth below.
    Deep,
    /// `[?]`: keep the items the next filter matches.
    Filter,
    /// `[3]`
    Index(usize),
    Name(String),
}

fn tokens(path: &str) -> Vec<Token> {
    let path: String = path.chars().filter(|c| !c.is_whitespace()).collect();
    let mut out = Vec::new();
    let mut rest = path.as_str();
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("..") {
            out.push(Token::Deep);
            rest = r;
        } else if let Some(r) = rest.strip_prefix('.') {
            out.push(Token::Dot);
            rest = r;
        } else if let Some(r) = rest.strip_prefix("[?]") {
            out.push(Token::Filter);
            rest = r;
        } else if let Some((index, r)) = index(rest) {
            out.push(Token::Index(index));
            rest = r;
        } else {
            // A name: up to the next step.
            let mut end = rest.len();
            for (i, c) in rest.char_indices().skip(1) {
                let here = &rest[i..];
                if c == '.' || here.starts_with("[?]") || index(here).is_some() {
                    end = i;
                    break;
                }
            }
            let name = rest[..end].replace(['[', ']'], "");
            // As in Bruno, a name that starts with a number is an index.
            let digits: String = name.chars().take_while(char::is_ascii_digit).collect();
            match digits.parse() {
                Ok(n) => out.push(Token::Index(n)),
                Err(_) => out.push(Token::Name(name)),
            }
            rest = &rest[end..];
        }
    }
    out
}

/// `[12]...` as 12 and what follows.
fn index(text: &str) -> Option<(usize, &str)> {
    let inner = text.strip_prefix('[')?;
    let end = inner.find(']')?;
    let digits = &inner[..end];
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some((digits.parse().ok()?, &inner[end + 1..]))
}

/// An array flattened all the way down, without its nulls and gaps; None
/// if nothing is left. Anything else as it is.
fn normalize(value: Option<Value>) -> Option<Value> {
    let Some(Value::Array(items)) = value else {
        return value;
    };
    let mut values = Vec::new();
    for item in items {
        match normalize(Some(item)) {
            None | Some(Value::Null) => {}
            Some(Value::Array(inner)) => values.extend(inner),
            Some(other) => values.push(other),
        }
    }
    (!values.is_empty()).then_some(Value::Array(values))
}

/// The value of `prop` in `source`: from each item if it's an array, and
/// (if `deep`) from every object inside it too. A value that's found
/// isn't searched further.
fn value_of(source: &Value, prop: &str, deep: bool) -> Option<Value> {
    let found = match source {
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| value_of(item, prop, deep).unwrap_or(Value::Null))
                .collect(),
        ),
        Value::Object(map) => {
            let own = map.get(prop).cloned();
            if !deep {
                return normalize(own);
            }
            let mut all = vec![own.unwrap_or(Value::Null)];
            for (key, item) in map {
                if key != prop && (item.is_object() || item.is_array()) {
                    all.push(value_of(item, prop, deep).unwrap_or(Value::Null));
                }
            }
            Value::Array(all)
        }
        _ => return None,
    };
    normalize(Some(found))
}

/// Keeps the items that have every field of `want` with the same value.
fn keep_matching(source: Value, want: &Value) -> Option<Value> {
    let matches = |item: &Value| {
        want.as_object()
            .is_some_and(|w| w.iter().all(|(k, v)| item.get(k) == Some(v)))
    };
    match source {
        Value::Array(items) => normalize(Some(Value::Array(
            items.into_iter().filter(|i| matches(i)).collect(),
        ))),
        other => matches(&other).then_some(other),
    }
}

/// Bruno's query: the value at `path` in `source`, or None if there's
/// none (JavaScript's `undefined`). Each `[?]` in the path takes the next
/// of `filters`: an object whose fields an item must have.
///
/// ```text
/// customer.orders.items.amount    every amount, as one list
/// ..items.amount                  the same, wherever items is
/// ..items[0].amount               the first item's
/// ..items[?].amount               with { "id": 2 }: item 2's
/// ```
pub fn get(source: &Value, path: &str, filters: &[Value]) -> Result<Option<Value>> {
    let mut at = Some(source.clone());
    let mut deep = false;
    let mut filters = filters.iter();
    for token in tokens(path) {
        let Some(here) = at.take().filter(|v| !v.is_null()) else {
            return Ok(None);
        };
        let next_deep = token == Token::Deep;
        at = match token {
            Token::Dot | Token::Deep => Some(here),
            Token::Filter => {
                let Some(want) = filters.next() else {
                    bail!("the query {path:?} has a [?] with no filter to go with it");
                };
                keep_matching(here, want)
            }
            Token::Index(n) => normalize(match &here {
                Value::Array(items) => items.get(n).cloned(),
                Value::Object(map) => map.get(&n.to_string()).cloned(),
                _ => None,
            }),
            Token::Name(name) => value_of(&here, &name, deep),
        };
        deep = next_deep;
    }
    Ok(at)
}

/// True if a JSONPath can match more than one value, so its answer is a
/// list even when one matched.
fn many(path: &str) -> bool {
    path.contains("..") || path.contains(['*', '?', ':', ','])
}

/// JSONPath (RFC 9535): the value a one-value path points at, or the list
/// of matches of a path with wildcards, filters, slices or `..`. None if
/// a one-value path matches nothing.
pub fn json_path(source: &Value, path: &str) -> Result<Option<Value>> {
    let parsed = serde_json_path::JsonPath::parse(path)
        .map_err(|e| anyhow::anyhow!("{path:?} isn't a JSONPath: {e}"))?;
    let found = parsed.query(source).all();
    if many(path) {
        return Ok(Some(Value::Array(found.into_iter().cloned().collect())));
    }
    Ok(found.first().map(|v| (*v).clone()))
}

/// The value a test file's key names: a JSON Pointer (`/items/0/id`) or a
/// JSONPath (`$.items[0].id`). None if it isn't there.
pub fn lookup(source: &Value, key: &str) -> Result<Option<Value>> {
    if key.starts_with('$') {
        json_path(source, key)
    } else {
        Ok(source.pointer(key).cloned())
    }
}

/// Checks a key for [`lookup`] when a test file is read.
pub fn check_key(key: &str) -> Result<()> {
    if key.starts_with('$') {
        serde_json_path::JsonPath::parse(key)
            .map(|_| ())
            .map_err(|e| anyhow::anyhow!("{key:?} isn't a JSONPath: {e}"))
    } else if key.is_empty() || key.starts_with('/') {
        Ok(())
    } else {
        bail!(
            "{key:?} is not a JSON Pointer or a JSONPath: start it with / (like \"/user/id\") or $ (like \"$.user.id\")"
        )
    }
}

/// Part of a JSON body, for looking at a response: `query` is a JSONPath
/// (starting `$`), a JSON Pointer (starting `/`) or a Bruno query. An
/// empty query is the whole body; nothing found is `null`.
pub fn filter(body: &str, query: &str) -> Result<Value> {
    let source: Value = serde_json::from_str(body).context("the body isn't JSON")?;
    let query = query.trim();
    let found = if query.is_empty() {
        Some(source)
    } else if query.starts_with('$') {
        json_path(&source, query)?
    } else if query.starts_with('/') {
        source.pointer(query).cloned()
    } else {
        get(&source, query, &[])?
    };
    Ok(found.unwrap_or(Value::Null))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn data() -> Value {
        json!({ "customer": {
            "address": { "city": "bangalore" },
            "orders": [
                { "id": "order-1", "items": [{ "id": 1, "amount": 10 }, { "id": 2, "amount": 20 }] },
                { "id": "order-2", "items": [{ "id": 3, "amount": 30 }, { "id": 4, "amount": 40 }] }
            ]
        }})
    }

    /// Bruno's own tests for its query (packages/bruno-query/tests).
    #[test]
    fn brunos_cases() {
        let data = data();
        let cases = [
            ("customer.address.city", Some(json!("bangalore"))),
            (
                "customer.orders.items.amount",
                Some(json!([10, 20, 30, 40])),
            ),
            ("customer.orders.items.amount[0]", Some(json!(10))),
            ("..items.amount", Some(json!([10, 20, 30, 40]))),
            ("..amount", Some(json!([10, 20, 30, 40]))),
            ("..items.amount[0]", Some(json!(10))),
            ("..items[0].amount", Some(json!(10))),
            ("..items[5].amount", None),
            ("..id", Some(json!(["order-1", 1, 2, "order-2", 3, 4]))),
            ("customer.orders.foo", None),
            ("..customer.foo", None),
            ("..address", Some(json!([{ "city": "bangalore" }]))),
            ("..address[0]", Some(json!({ "city": "bangalore" }))),
        ];
        for (path, want) in cases {
            assert_eq!(get(&data, path, &[]).unwrap(), want, "{path}");
        }
        // [?] with an object: the items that have those fields.
        let four = json!({ "id": 4, "amount": 40 });
        assert_eq!(
            get(&data, "..items[?].amount", std::slice::from_ref(&four)).unwrap(),
            Some(json!([40]))
        );
        let none = json!({ "id": 5, "amount": 40 });
        assert_eq!(get(&data, "..items[?].amount", &[none]).unwrap(), None);
        assert!(get(&data, "..items[?]", &[]).is_err());
    }

    #[test]
    fn json_paths() {
        let data = data();
        assert_eq!(
            json_path(&data, "$.customer.address.city").unwrap(),
            Some(json!("bangalore"))
        );
        assert_eq!(json_path(&data, "$.customer.nope").unwrap(), None);
        // A path that can match many answers with a list, even of one.
        assert_eq!(
            json_path(&data, "$..items[?(@.amount > 30)].id").unwrap(),
            Some(json!([4]))
        );
        assert_eq!(
            json_path(&data, "$.customer.orders[*].id").unwrap(),
            Some(json!(["order-1", "order-2"]))
        );
        assert!(json_path(&data, "$[").is_err());
    }

    #[test]
    fn lookups_and_filters() {
        let data = data();
        assert_eq!(
            lookup(&data, "/customer/orders/0/id").unwrap(),
            Some(json!("order-1"))
        );
        assert_eq!(
            lookup(&data, "$.customer.orders[1].id").unwrap(),
            Some(json!("order-2"))
        );
        assert!(check_key("/a/b").is_ok());
        assert!(check_key("$.a.b").is_ok());
        assert!(check_key("a.b").is_err());
        assert!(check_key("$[").is_err());

        let body = data.to_string();
        assert_eq!(filter(&body, "").unwrap(), data);
        assert_eq!(filter(&body, " ..amount[1] ").unwrap(), json!(20));
        assert_eq!(filter(&body, "$..city").unwrap(), json!(["bangalore"]));
        assert_eq!(
            filter(&body, "/customer/address/city").unwrap(),
            json!("bangalore")
        );
        assert_eq!(filter(&body, "nope").unwrap(), Value::Null);
        assert!(filter("<html>", "a").is_err());
    }
}
