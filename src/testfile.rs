//! The test file format: what a `.toml` test file looks like, and loading it.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use reqwest::Method;
use reqwest::header::{HeaderName, HeaderValue};
use serde::Deserialize;
use serde_json::Value;

/// A whole test file: a list of `[[test]]` tables.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestFile {
    #[serde(rename = "test", default)]
    pub tests: Vec<TestCase>,
}

/// One request and what its response should look like.
#[derive(Debug, Deserialize)]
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
}

/// What the response should look like. Anything left out is not checked.
#[derive(Debug, Default, Deserialize)]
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
        for case in &file.tests {
            case.validate()
                .with_context(|| format!("in test {:?}", case.name))?;
        }
        Ok(file)
    }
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
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_file_is_valid() {
        let file = TestFile::parse(include_str!("../samples/example.toml")).unwrap();
        assert_eq!(file.tests.len(), 2);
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
