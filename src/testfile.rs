//! The test file format: what a `.toml` test file looks like, and loading it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result, bail};
use reqwest::Method;
use reqwest::header::{HeaderName, HeaderValue};
use serde::Deserialize;
use serde_json::Value;

use crate::vars::{self, Vars};

/// A whole test file: variables and a list of `[[test]]` tables.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestFile {
    /// Variables every test in this file can use as `{{name}}`.
    #[serde(default)]
    pub vars: Vars,
    #[serde(rename = "test", default)]
    pub tests: Vec<TestCase>,
}

/// One request and what its response should look like.
/// Text fields may contain `{{name}}` placeholders.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestCase {
    pub name: String,
    #[serde(default = "default_method")]
    method: String,
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// Raw request body.
    pub body: Option<String>,
    /// Request body as JSON; also sets `Content-Type: application/json`.
    pub json: Option<Value>,
    #[serde(default)]
    pub expect: Expect,
    /// Variable name -> JSON Pointer into the response body. Saved only
    /// when the test passes, for the tests after it to use.
    #[serde(default)]
    pub save: BTreeMap<String, String>,
}

/// What the response should look like. Anything left out is not checked.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    pub status: Option<u16>,
    /// Header name -> exact value. Names are not case-sensitive.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    pub body_contains: Option<String>,
    /// JSON Pointer (like "/user/id") -> expected value.
    #[serde(default)]
    pub json: BTreeMap<String, Value>,
}

fn default_method() -> String {
    "GET".to_string()
}

impl TestFile {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("could not read {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("invalid test file {}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Self> {
        let file: TestFile = toml::from_str(text)?;
        if file.tests.is_empty() {
            bail!("no [[test]] entries found");
        }
        for name in file.vars.keys() {
            check_name(name).context("in [vars]")?;
        }
        for case in &file.tests {
            case.validate()
                .with_context(|| format!("in test {:?}", case.name))?;
        }
        Ok(file)
    }

    /// Makes sure every `{{name}}` refers to a variable that exists by the
    /// time its test runs: from `[vars]`, `--var`, or an earlier test's `save`.
    pub fn check_variables(&self, cli_vars: &Vars) -> Result<()> {
        let mut known: BTreeSet<&str> = self
            .vars
            .keys()
            .chain(cli_vars.keys())
            .map(String::as_str)
            .collect();
        for case in &self.tests {
            for name in case.variables_used() {
                if !known.contains(name.as_str()) {
                    bail!(
                        "test {:?} uses {{{{{name}}}}}, which is not set by [vars], \
                         --var or the save of an earlier test",
                        case.name
                    );
                }
            }
            known.extend(case.save.keys().map(String::as_str));
        }
        Ok(())
    }
}

fn check_name(name: &str) -> Result<()> {
    if !vars::is_valid_name(name) {
        bail!("bad variable name {name:?}: use letters, digits and _");
    }
    Ok(())
}

impl TestCase {
    /// The HTTP method; "post" and "POST" both work.
    pub fn method(&self) -> Result<Method> {
        Method::from_bytes(self.method.to_uppercase().as_bytes())
            .with_context(|| format!("bad method {:?}", self.method))
    }

    /// Catches mistakes when the file is loaded, before any request is sent.
    fn validate(&self) -> Result<()> {
        self.method()?;
        if self.body.is_some() && self.json.is_some() {
            bail!("set `body` or `json`, not both");
        }
        for (name, value) in &self.headers {
            HeaderName::try_from(name).with_context(|| format!("bad header name {name:?}"))?;
            HeaderValue::try_from(value).with_context(|| format!("bad value for header {name}"))?;
        }
        for pointer in self.expect.json.keys() {
            if !pointer.starts_with('/') {
                bail!("expect.json key {pointer:?} must be a JSON Pointer like \"/user/id\"");
            }
        }
        for (name, pointer) in &self.save {
            check_name(name).context("in save")?;
            if !pointer.starts_with('/') {
                bail!("save {name} = {pointer:?} must be a JSON Pointer like \"/user/id\"");
            }
        }
        Ok(())
    }

    /// Calls `f` with every text field that may hold placeholders.
    /// Keep in step with `render`.
    fn for_each_template(&self, f: &mut dyn FnMut(&str)) {
        f(&self.url);
        for value in self.headers.values() {
            f(value);
        }
        if let Some(body) = &self.body {
            f(body);
        }
        if let Some(json) = &self.json {
            json_strings(json, f);
        }
        for value in self.expect.headers.values() {
            f(value);
        }
        if let Some(needle) = &self.expect.body_contains {
            f(needle);
        }
        for value in self.expect.json.values() {
            json_strings(value, f);
        }
    }

    /// The names of all variables this test uses.
    pub fn variables_used(&self) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        self.for_each_template(&mut |text| {
            names.extend(vars::placeholders(text).into_iter().map(str::to_string));
        });
        names
    }

    /// A copy of this test with every placeholder filled in.
    /// Keep in step with `for_each_template`.
    pub fn render(&self, vars: &Vars) -> Result<TestCase> {
        let text = |s: &str| vars::render(s, vars);
        let mut case = self.clone();
        case.url = text(&self.url)?;
        for value in case.headers.values_mut() {
            *value = text(value)?;
        }
        if let Some(body) = &mut case.body {
            *body = text(body)?;
        }
        if let Some(json) = &mut case.json {
            *json = vars::render_json(json, vars)?;
        }
        for value in case.expect.headers.values_mut() {
            *value = text(value)?;
        }
        if let Some(needle) = &mut case.expect.body_contains {
            *needle = text(needle)?;
        }
        for value in case.expect.json.values_mut() {
            *value = vars::render_json(value, vars)?;
        }
        Ok(case)
    }
}

/// Calls `f` with every string inside a JSON value.
fn json_strings(value: &Value, f: &mut dyn FnMut(&str)) {
    match value {
        Value::String(s) => f(s),
        Value::Array(items) => items.iter().for_each(|item| json_strings(item, f)),
        Value::Object(map) => map.values().for_each(|item| json_strings(item, f)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_file_is_valid() {
        let file = TestFile::parse(include_str!("../samples/example.toml")).unwrap();
        assert_eq!(file.tests.len(), 4);
        file.check_variables(&Vars::new()).unwrap();
    }

    const CHAIN: &str = r#"
        [vars]
        base = "http://x"

        [[test]]
        name = "create"
        url = "{{base}}/users"
        save = { user_id = "/id" }

        [[test]]
        name = "fetch"
        url = "{{base}}/users/{{user_id}}"
        expect.json = { "/id" = "{{user_id}}", "/team" = "{{team}}" }
    "#;

    #[test]
    fn finds_variables_in_all_fields() {
        let file = TestFile::parse(CHAIN).unwrap();
        let used: Vec<_> = file.tests[1].variables_used().into_iter().collect();
        assert_eq!(used, ["base", "team", "user_id"]);
    }

    #[test]
    fn variables_from_vars_cli_and_earlier_saves_are_known() {
        let file = TestFile::parse(CHAIN).unwrap();
        let cli = Vars::from([("team".to_string(), Value::from("red"))]);
        file.check_variables(&cli).unwrap();
    }

    #[test]
    fn undefined_variable_is_caught_before_running() {
        let file = TestFile::parse(CHAIN).unwrap();
        let err = file.check_variables(&Vars::new()).unwrap_err();
        assert!(err.to_string().contains("uses {{team}}"), "{err}");
    }

    #[test]
    fn saved_variable_is_not_available_before_it_is_saved() {
        let file = TestFile::parse(
            r#"
            [[test]]
            name = "too early"
            url = "http://x/{{id}}"

            [[test]]
            name = "saves"
            url = "http://x"
            save = { id = "/id" }
            "#,
        )
        .unwrap();
        assert!(file.check_variables(&Vars::new()).is_err());
    }

    #[test]
    fn renders_every_field() {
        let file = TestFile::parse(CHAIN).unwrap();
        let vars = Vars::from([
            ("base".to_string(), Value::from("http://x")),
            ("user_id".to_string(), Value::from(7)),
            ("team".to_string(), Value::from("red")),
        ]);
        let case = file.tests[1].render(&vars).unwrap();
        assert_eq!(case.url, "http://x/users/7");
        assert_eq!(case.expect.json["/id"], Value::from(7));
        assert_eq!(case.expect.json["/team"], Value::from("red"));
    }

    #[test]
    fn rejects_save_that_is_not_a_pointer() {
        let err = TestFile::parse(
            r#"
            [[test]]
            name = "a"
            url = "http://x"
            save = { id = "id" }
            "#,
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("JSON Pointer"), "{err:#}");
    }

    #[test]
    fn method_defaults_to_get_and_ignores_case() {
        let file = TestFile::parse(
            r#"
            [[test]]
            name = "a"
            url = "http://x"

            [[test]]
            name = "b"
            method = "post"
            url = "http://x"
            "#,
        )
        .unwrap();
        assert_eq!(file.tests[0].method().unwrap(), Method::GET);
        assert_eq!(file.tests[1].method().unwrap(), Method::POST);
    }

    #[test]
    fn rejects_unknown_fields() {
        // A typo like `staus` must be an error, not a silently skipped check.
        let err = TestFile::parse(
            r#"
            [[test]]
            name = "a"
            url = "http://x"
            expect = { staus = 200 }
            "#,
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("staus"), "{err:#}");
    }

    #[test]
    fn rejects_body_and_json_together() {
        let err = TestFile::parse(
            r#"
            [[test]]
            name = "a"
            url = "http://x"
            body = "hi"
            json = { a = 1 }
            "#,
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("not both"), "{err:#}");
    }

    #[test]
    fn rejects_json_key_that_is_not_a_pointer() {
        let err = TestFile::parse(
            r#"
            [[test]]
            name = "a"
            url = "http://x"
            expect.json = { "user.id" = 1 }
            "#,
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("JSON Pointer"), "{err:#}");
    }

    #[test]
    fn rejects_empty_file() {
        assert!(TestFile::parse("").is_err());
    }
}
