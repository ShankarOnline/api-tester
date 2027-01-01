//! Suites: a file that says what to run and how, so a run is one command
//! (`hermetic test smoke.suite.toml`) the same on every machine and in CI.
//!
//! ```toml
//! [suite]
//! name = "Smoke"
//! run = ["collection/users", "collection/orders", "checks.toml"]
//! env = "staging"
//! bail = true                 # stop at the first failure
//! iterations = 2              # run it all twice
//! data = "data/users.csv"     # or .json: one iteration per row
//! cassette = "cassettes/smoke.json"
//! contract = "openapi.yaml"
//! vars = { region = "eu" }
//! ```
//!
//! Paths are relative to the suite file. Options given on the command line
//! win over the file's.
//!
//! Data files ([`load_data`]) give each iteration its own variables, as
//! Postman's and Bruno's runners do: a CSV file with a header row, or a
//! JSON array of objects.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::Value;

use crate::vars::Vars;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SuiteFile {
    suite: Suite,
}

/// A suite, as its file says (paths already made relative to where the
/// command runs).
#[derive(Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Suite {
    #[serde(default)]
    pub name: String,
    /// Folders and files to run, in order.
    pub run: Vec<PathBuf>,
    pub env: Option<String>,
    #[serde(default)]
    pub bail: bool,
    #[serde(default)]
    pub iterations: usize,
    pub data: Option<PathBuf>,
    pub cassette: Option<PathBuf>,
    pub contract: Option<PathBuf>,
    #[serde(default)]
    pub vars: Vars,
}

/// True for a suite file's name: `*.suite.toml`.
pub fn is_suite(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.ends_with(".suite.toml"))
}

impl Suite {
    pub fn load(path: &Path) -> Result<Suite> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("could not read {}", path.display()))?;
        let mut suite = toml::from_str::<SuiteFile>(&text)
            .with_context(|| format!("{} isn't a suite file", path.display()))?
            .suite;
        if suite.run.is_empty() {
            anyhow::bail!("{}: `run` names nothing to run", path.display());
        }
        let base = path.parent().unwrap_or(Path::new(""));
        let at = |p: &PathBuf| {
            if p.is_absolute() {
                p.clone()
            } else {
                base.join(p)
            }
        };
        suite.run = suite.run.iter().map(at).collect();
        suite.data = suite.data.as_ref().map(at);
        suite.cassette = suite.cassette.as_ref().map(at);
        suite.contract = suite.contract.as_ref().map(at);
        Ok(suite)
    }
}

/// Reads a data file: one set of variables per row.
pub fn load_data(path: &Path) -> Result<Vec<Vars>> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("could not read the data file {}", path.display()))?;
    let is_json = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    let rows = if is_json {
        json_rows(&text)
    } else {
        csv_rows(&text)
    }
    .with_context(|| format!("in the data file {}", path.display()))?;
    if rows.is_empty() {
        anyhow::bail!("the data file {} has no rows", path.display());
    }
    Ok(rows)
}

fn json_rows(text: &str) -> Result<Vec<Vars>> {
    let Value::Array(items) = serde_json::from_str(text)? else {
        anyhow::bail!("a JSON data file is an array of objects");
    };
    items
        .into_iter()
        .enumerate()
        .map(|(i, item)| match item {
            Value::Object(map) => Ok(map.into_iter().collect()),
            _ => anyhow::bail!("row {} isn't an object", i + 1),
        })
        .collect()
}

/// CSV with a header row (RFC 4180: quotes, "" for a quote, commas and
/// line breaks inside quotes). Values stay text, as in Postman.
fn csv_rows(text: &str) -> Result<Vec<Vars>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut records: Vec<Vec<String>> = Vec::new();
    let mut record = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') if chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            (true, '"') => quoted = false,
            (true, c) => field.push(c),
            (false, '"') if field.is_empty() => quoted = true,
            (false, ',') => record.push(std::mem::take(&mut field)),
            (false, '\r') if chars.peek() == Some(&'\n') => {}
            (false, '\n') => {
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
            }
            (false, c) => field.push(c),
        }
    }
    if quoted {
        anyhow::bail!("a quote is never closed");
    }
    if !field.is_empty() || !record.is_empty() {
        record.push(field);
        records.push(record);
    }
    // Blank lines are nothing.
    records.retain(|r| !(r.len() == 1 && r[0].trim().is_empty()));
    let mut records = records.into_iter();
    let Some(header) = records.next() else {
        return Ok(Vec::new());
    };
    let header: Vec<String> = header.into_iter().map(|h| h.trim().to_string()).collect();
    records
        .enumerate()
        .map(|(i, r)| {
            if r.len() != header.len() {
                anyhow::bail!(
                    "row {} has {} values, but the header names {}",
                    i + 2,
                    r.len(),
                    header.len()
                );
            }
            Ok(header
                .iter()
                .cloned()
                .zip(r.into_iter().map(Value::from))
                .collect())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_csv() {
        let rows = csv_rows("name,note\r\nada,\"says \"\"hi\"\", then\nbye\"\n\nbob,\n").unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["name"], "ada");
        assert_eq!(rows[0]["note"], "says \"hi\", then\nbye");
        assert_eq!(rows[1]["note"], "");
        assert!(
            csv_rows("a,b\n1\n")
                .unwrap_err()
                .to_string()
                .contains("row 2 has 1 values")
        );
        assert!(csv_rows("a\n\"open\n").is_err());
    }

    #[test]
    fn reads_json() {
        let rows = json_rows(r#"[{"id": 1, "ok": true}, {"id": 2}]"#).unwrap();
        assert_eq!(rows[0]["id"], 1);
        assert!(json_rows("[1]").is_err());
        assert!(json_rows("{}").is_err());
    }

    #[test]
    fn reads_a_suite() {
        let dir = std::env::temp_dir().join(format!("hermetic-suite-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("smoke.suite.toml");
        // An absolute path, as each system writes one.
        let abs = if cfg!(windows) {
            "C:/abs/x.toml"
        } else {
            "/abs/x.toml"
        };
        std::fs::write(
            &path,
            format!(
                "[suite]\nname = \"Smoke\"\nrun = [\"users\", \"{abs}\"]\nbail = true\ndata = \"d.csv\"\nvars = {{ a = 1 }}\n"
            ),
        )
        .unwrap();
        assert!(is_suite(&path));
        let suite = Suite::load(&path).unwrap();
        assert_eq!(suite.run, vec![dir.join("users"), PathBuf::from(abs)]);
        assert_eq!(suite.data, Some(dir.join("d.csv")));
        assert!(suite.bail);
        assert_eq!(suite.vars["a"], 1);
        std::fs::write(&path, "[suite]\nrun = []\n").unwrap();
        assert!(Suite::load(&path).is_err());
        std::fs::write(&path, "[suite]\nrun = [\"a\"]\nbial = true\n").unwrap();
        assert!(format!("{:#}", Suite::load(&path).unwrap_err()).contains("bial"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
