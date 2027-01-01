//! A collection's or folder's shared settings in the app: the headers,
//! variables and auth that every request below it gets, and (in a Hermetic
//! collection) its environments. They live in Bruno's `collection.bru` /
//! `folder.bru`, OpenCollection's `opencollection.yml` / `folder.yml`, or
//! Hermetic's `hermetic.toml` / `folder.toml`; saving changes only what was
//! edited, as saving a request does.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use toml_edit::{DocumentMut, Item, Table, value};

use crate::bru::BruFile;
use crate::bruno_edit::{Kv, rows, set_pairs_by_key, set_rows};
use crate::{bruno, opencollection, toml_collection};

/// One environment's variables, as a collection or folder sets them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EnvRows {
    pub name: String,
    pub vars: Vec<Kv>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FolderSettings {
    pub headers: Vec<Kv>,
    pub vars: Vec<Kv>,
    /// none, inherit (folders only), basic, bearer, apikey...
    pub auth_mode: String,
    pub auth: Vec<Kv>,
    /// Environments set here: Hermetic collections only (a Bruno
    /// collection's are in its `environments` folder).
    #[serde(default)]
    pub envs: Vec<EnvRows>,
}

/// Where a folder's settings are, or would be written: the file, whether
/// it's the collection's own (top), and which format.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub file: PathBuf,
    pub top: bool,
    pub format: Format,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Format {
    Bru,
    Yaml,
    Toml,
}

/// The settings file of `dir`, a collection's folder or one inside it.
pub fn place(dir: &Path) -> Option<Place> {
    if let Some(root) = bruno::find_root(dir) {
        let top = same_dir(&root, dir);
        let yaml = bruno::is_yaml_collection(&root);
        let file = match (top, yaml) {
            (true, true) => root.join(opencollection::MARKER),
            (true, false) => root.join("collection.bru"),
            (false, true) => {
                let yaml = dir.join("folder.yaml");
                if yaml.is_file() {
                    yaml
                } else {
                    dir.join("folder.yml")
                }
            }
            (false, false) => dir.join("folder.bru"),
        };
        let format = if yaml { Format::Yaml } else { Format::Bru };
        return Some(Place { file, top, format });
    }
    let root = toml_collection::find_root(dir)?;
    let top = same_dir(&root, dir);
    let file = dir.join(if top {
        toml_collection::MARKER
    } else {
        toml_collection::FOLDER
    });
    Some(Place {
        file,
        top,
        format: Format::Toml,
    })
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// The settings a `.bru` settings file holds.
pub fn from_bru(file: &BruFile, top: bool) -> FolderSettings {
    let default = if top { "none" } else { "inherit" };
    let auth_mode = file
        .block("auth")
        .and_then(|b| b.get("mode"))
        .unwrap_or_else(|| default.to_string());
    FolderSettings {
        headers: rows(file, "headers"),
        vars: rows(file, "vars:pre-request"),
        auth: rows(file, &format!("auth:{auth_mode}")),
        auth_mode,
        envs: Vec::new(),
    }
}

fn apply_bru(text: &str, top: bool, new: &FolderSettings) -> Result<Option<String>> {
    let mut file = BruFile::parse(text)?;
    let old = from_bru(&file, top);
    if old == *new {
        return Ok(None);
    }
    set_rows(&mut file, "headers", &new.headers);
    set_rows(&mut file, "vars:pre-request", &new.vars);
    if old.auth_mode != new.auth_mode || old.auth != new.auth {
        let default = if top { "none" } else { "inherit" };
        if old.auth_mode != new.auth_mode {
            file.blocks
                .retain(|b| b.name != format!("auth:{}", old.auth_mode));
        }
        if new.auth_mode == default && file.block("auth").is_none() {
            // Not written: that's what no auth block means.
        } else {
            set_pairs_by_key(&mut file, "auth", &[("mode", &new.auth_mode)]);
        }
        if !matches!(new.auth_mode.as_str(), "none" | "inherit") {
            set_rows(&mut file, &format!("auth:{}", new.auth_mode), &new.auth);
        }
    }
    Ok(Some(file.to_bru()))
}

fn toml_rows(table: Option<&Item>) -> Vec<Kv> {
    table
        .and_then(Item::as_table_like)
        .map(|t| {
            t.iter()
                .map(|(k, v)| Kv {
                    name: k.to_string(),
                    value: match v.as_str() {
                        Some(s) => s.to_string(),
                        None => v
                            .as_value()
                            .map(|v| v.to_string().trim().to_string())
                            .unwrap_or_default(),
                    },
                    enabled: true,
                    description: String::new(),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn read_toml(text: &str, top: bool) -> Result<FolderSettings> {
    let doc: DocumentMut = text.parse().context("not valid TOML")?;
    let auth = doc.get("auth").and_then(Item::as_table_like);
    let (auth_mode, auth) = match auth {
        Some(a) if a.get("bearer").is_some() => (
            "bearer".to_string(),
            vec![Kv {
                name: "token".into(),
                value: a
                    .get("bearer")
                    .and_then(Item::as_str)
                    .unwrap_or_default()
                    .into(),
                enabled: true,
                description: String::new(),
            }],
        ),
        Some(a) if a.get("basic").is_some() => {
            let basic = a.get("basic").and_then(Item::as_table_like);
            let field = |k: &str| Kv {
                name: k.into(),
                value: basic
                    .and_then(|b| b.get(k))
                    .and_then(Item::as_str)
                    .unwrap_or_default()
                    .into(),
                enabled: true,
                description: String::new(),
            };
            (
                "basic".to_string(),
                vec![field("username"), field("password")],
            )
        }
        _ => match crate::edit::read_auth(doc.get("auth")) {
            (mode, _) if mode.is_empty() => (
                (if top { "none" } else { "inherit" }).to_string(),
                Vec::new(),
            ),
            (mode, rows) => crate::toml_bru::auth_kvs(&mode, &rows),
        },
    };
    let envs = doc
        .get("env")
        .and_then(Item::as_table_like)
        .map(|t| {
            t.iter()
                .map(|(name, vars)| EnvRows {
                    name: name.to_string(),
                    vars: toml_rows(Some(vars)),
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(FolderSettings {
        headers: toml_rows(doc.get("headers")),
        vars: toml_rows(doc.get("vars")),
        auth_mode,
        auth,
        envs,
    })
}

/// Makes `doc[key]` hold these rows, keeping the values (and their
/// formatting) that didn't change. An empty list removes the table.
fn set_toml_rows(parent: &mut Table, key: &str, rows: &[Kv]) -> Result<()> {
    let rows: Vec<&Kv> = rows
        .iter()
        .filter(|r| !(r.name.is_empty() && r.value.is_empty()))
        .collect();
    if let Some(r) = rows.iter().find(|r| !r.enabled) {
        bail!(
            "a .toml file can't keep {} switched off: remove it instead",
            r.name
        );
    }
    if let Some(r) = rows.iter().find(|r| r.name.trim().is_empty()) {
        bail!("a row with the value {:?} has no name", r.value);
    }
    if rows.is_empty() {
        parent.remove(key);
        return Ok(());
    }
    if !parent.get(key).is_some_and(Item::is_table_like) {
        parent.insert(key, Item::Table(Table::new()));
    }
    let table = parent
        .get_mut(key)
        .and_then(Item::as_table_like_mut)
        .context("not a table")?;
    let gone: Vec<String> = table
        .iter()
        .map(|(k, _)| k.to_string())
        .filter(|k| !rows.iter().any(|r| r.name == *k))
        .collect();
    for k in gone {
        table.remove(&k);
    }
    for row in rows {
        let old = toml_rows(Some(&Item::Table({
            let mut t = Table::new();
            if let Some(v) = table.get(&row.name) {
                t.insert(&row.name, v.clone());
            }
            t
        })));
        if old.first().is_some_and(|o| o.value == row.value) {
            continue;
        }
        table.insert(&row.name, value(row.value.as_str()));
    }
    Ok(())
}

fn apply_toml(text: &str, top: bool, new: &FolderSettings) -> Result<Option<String>> {
    let old = read_toml(text, top)?;
    if old == *new {
        return Ok(None);
    }
    let mut doc: DocumentMut = text.parse().context("not valid TOML")?;
    if old.vars != new.vars {
        set_toml_rows(doc.as_table_mut(), "vars", &new.vars)?;
    }
    if old.headers != new.headers {
        set_toml_rows(doc.as_table_mut(), "headers", &new.headers)?;
    }
    if old.auth_mode != new.auth_mode || old.auth != new.auth {
        let field = |name: &str| {
            new.auth
                .iter()
                .find(|r| r.name == name)
                .map(|r| r.value.clone())
                .unwrap_or_default()
        };
        match new.auth_mode.as_str() {
            "none" | "inherit" => {
                doc.remove("auth");
            }
            "bearer" => {
                let mut t = Table::new();
                t.insert("bearer", value(field("token")));
                doc.insert("auth", Item::Table(t));
            }
            "basic" => {
                let mut basic = toml_edit::InlineTable::new();
                basic.insert("username", field("username").into());
                basic.insert("password", field("password").into());
                let mut t = Table::new();
                t.insert("basic", value(basic));
                doc.insert("auth", Item::Table(t));
            }
            other => {
                let (was, kept) = crate::edit::read_auth(doc.get("auth"));
                let same = crate::toml_bru::auth_kvs(&was, &[]).0 == other;
                let kept = if same { kept } else { Vec::new() };
                let (mode, rows) = crate::toml_bru::auth_rows(other, &new.auth, &kept)?;
                crate::edit::write_auth(doc.as_table_mut(), &mode, &rows)?;
            }
        }
    }
    if old.envs != new.envs {
        let mut names = std::collections::BTreeSet::new();
        for env in &new.envs {
            if env.name.trim().is_empty() {
                bail!("an environment has no name");
            }
            if !names.insert(env.name.as_str()) {
                bail!("there are two environments called {}", env.name);
            }
        }
        if new.envs.is_empty() {
            doc.remove("env");
        } else {
            if !doc.get("env").is_some_and(Item::is_table) {
                let mut t = Table::new();
                t.set_implicit(true);
                doc.insert("env", Item::Table(t));
            }
            let env = doc["env"]
                .as_table_mut()
                .context("env must be [env.NAME] tables")?;
            let gone: Vec<String> = env
                .iter()
                .map(|(k, _)| k.to_string())
                .filter(|k| !names.contains(k.as_str()))
                .collect();
            for k in gone {
                env.remove(&k);
            }
            for e in &new.envs {
                set_toml_rows(env, &e.name, &e.vars)?;
                if e.vars.is_empty() {
                    env.insert(&e.name, Item::Table(Table::new()));
                }
            }
        }
    }
    Ok(Some(doc.to_string()))
}

/// Reads the settings at `place` (none yet if the file isn't there).
pub fn read(place: &Place) -> Result<FolderSettings> {
    let text = std::fs::read_to_string(&place.file).unwrap_or_default();
    match place.format {
        Format::Bru => Ok(from_bru(&BruFile::parse(&text)?, place.top)),
        Format::Yaml if text.trim().is_empty() => Ok(from_bru(&BruFile::default(), place.top)),
        Format::Yaml => opencollection::read_settings(&text, place.top),
        Format::Toml => read_toml(&text, place.top),
    }
}

/// The settings file's new text with `new` in it; None if nothing changed.
pub fn apply(place: &Place, text: &str, new: &FolderSettings) -> Result<Option<String>> {
    match place.format {
        Format::Bru => apply_bru(text, place.top, new),
        Format::Yaml => opencollection::apply_settings(text, place.top, new),
        Format::Toml => apply_toml(text, place.top, new),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kv(name: &str, value: &str) -> Kv {
        Kv {
            name: name.into(),
            value: value.into(),
            enabled: true,
            description: String::new(),
        }
    }

    #[test]
    fn bru_settings() {
        let text = "meta {\n  name: users\n  seq: 2\n}\n\nheaders {\n  @description('''the app''')\n  x-app: hermetic\n}\n\nauth {\n  mode: inherit\n}\n\nvars:pre-request {\n  @number\n  page: 1\n}\n";
        let place = Place {
            file: "folder.bru".into(),
            top: false,
            format: Format::Bru,
        };
        let s = from_bru(&BruFile::parse(text).unwrap(), false);
        let mut app = kv("x-app", "hermetic");
        app.description = "the app".into();
        assert_eq!(s.headers, vec![app]);
        // A changed description goes in the annotation; a new one is added.
        let mut d = s.clone();
        d.headers[0].description = "which app".into();
        d.vars[0].description = "the page".into();
        let out = apply(&place, text, &d).unwrap().unwrap();
        assert!(
            out.contains("headers {\n  @description(\'\'\'which app\'\'\')\n  x-app: hermetic\n}"),
            "{out}"
        );
        assert!(
            out.contains("  @number\n  @description(\'\'\'the page\'\'\')\n  page: 1"),
            "{out}"
        );
        assert_eq!(from_bru(&BruFile::parse(&out).unwrap(), false), d);
        assert_eq!(s.auth_mode, "inherit");
        assert_eq!(apply(&place, text, &s).unwrap(), None);
        let mut s2 = s.clone();
        s2.vars[0].value = "2".into();
        s2.auth_mode = "bearer".into();
        s2.auth = vec![kv("token", "{{token}}")];
        let out = apply(&place, text, &s2).unwrap().unwrap();
        assert_eq!(
            out,
            "meta {\n  name: users\n  seq: 2\n}\n\nheaders {\n  @description('''the app''')\n  x-app: hermetic\n}\n\nauth {\n  mode: bearer\n}\n\nauth:bearer {\n  token: {{token}}\n}\n\nvars:pre-request {\n  @number\n  page: 2\n}\n"
        );
        assert_eq!(from_bru(&BruFile::parse(&out).unwrap(), false), s2);
        // A new folder.bru holds only what was set.
        let mut fresh = from_bru(&BruFile::default(), false);
        fresh.headers.push(kv("x-team", "core"));
        assert_eq!(
            apply(&place, "", &fresh).unwrap().unwrap(),
            "headers {\n  x-team: core\n}\n"
        );
    }

    #[test]
    fn yaml_settings() {
        let text = "opencollection: 1.0.0\ninfo:\n  name: Shop\nrequest:\n  headers:\n    - name: x-app\n      value: hermetic\n  auth:\n    type: bearer\n    token: \"{{token}}\"\n";
        let place = Place {
            file: "opencollection.yml".into(),
            top: true,
            format: Format::Yaml,
        };
        let s = opencollection::read_settings(text, true).unwrap();
        assert_eq!(
            (s.auth_mode.as_str(), s.auth[0].value.as_str()),
            ("bearer", "{{token}}")
        );
        assert_eq!(apply(&place, text, &s).unwrap(), None);
        let mut s2 = s.clone();
        let mut page = kv("page", "1");
        page.description = "which page".into();
        s2.vars.push(page);
        s2.headers.clear();
        let out = apply(&place, text, &s2).unwrap().unwrap();
        assert_eq!(
            out,
            "opencollection: 1.0.0\n\ninfo:\n  name: Shop\n\nrequest:\n  auth:\n    type: bearer\n    token: \"{{token}}\"\n  variables:\n    - name: page\n      value: \"1\"\n      description: which page\n"
        );
        assert_eq!(opencollection::read_settings(&out, true).unwrap(), s2);
    }

    #[test]
    fn toml_settings() {
        let text = "name = \"Shop\"\n\n[vars]\nbase_url = \"http://localhost:3000\" # local\npage = 1\n\n[env.staging]\nbase_url = \"https://staging.test\"\n";
        let place = Place {
            file: "hermetic.toml".into(),
            top: true,
            format: Format::Toml,
        };
        let s = read_toml(text, true).unwrap();
        assert_eq!(
            s.vars,
            vec![kv("base_url", "http://localhost:3000"), kv("page", "1")]
        );
        assert_eq!(s.envs[0].name, "staging");
        assert_eq!(apply(&place, text, &s).unwrap(), None);
        let mut s2 = s.clone();
        s2.vars[1].value = "2".into();
        s2.headers.push(kv("X-App", "hermetic"));
        s2.auth_mode = "bearer".into();
        s2.auth = vec![kv("token", "{{token}}")];
        s2.envs.push(EnvRows {
            name: "prod".into(),
            vars: vec![kv("base_url", "https://api.test")],
        });
        let out = apply(&place, text, &s2).unwrap().unwrap();
        assert_eq!(
            out,
            "name = \"Shop\"\n\n[vars]\nbase_url = \"http://localhost:3000\" # local\npage = \"2\"\n\n[env.staging]\nbase_url = \"https://staging.test\"\n\n[env.prod]\nbase_url = \"https://api.test\"\n\n[headers]\nX-App = \"hermetic\"\n\n[auth]\nbearer = \"{{token}}\"\n"
        );
        assert_eq!(read_toml(&out, true).unwrap(), s2);
        let mut off = s2.clone();
        off.headers[0].enabled = false;
        assert!(apply(&place, &out, &off).is_err());

        // OAuth 2 as the Auth tab gives it: every field, many of them
        // empty or the default. Only what says something is written.
        let mut s3 = s2.clone();
        s3.auth_mode = "oauth2".into();
        s3.auth = [
            ("grant_type", "client_credentials"),
            ("access_token_url", "{{base_url}}/token"),
            ("client_id", "app"),
            ("client_secret", "{{process.env.SECRET}}"),
            ("scope", ""),
            ("credentials_placement", "body"),
            ("token_placement", "header"),
            ("token_header_prefix", "Bearer"),
            ("authorization_url", ""),
            ("callback_url", "http://127.0.0.1:7777/callback"),
            ("state", ""),
            ("pkce", "true"),
        ]
        .iter()
        .map(|(k, v)| kv(k, v))
        .collect();
        let out = apply(&place, &out, &s3).unwrap().unwrap();
        assert!(
            out.ends_with("[auth.oauth2]\ngrant_type = \"client_credentials\"\naccess_token_url = \"{{base_url}}/token\"\nclient_id = \"app\"\nclient_secret = \"{{process.env.SECRET}}\"\n"),
            "{out}"
        );
        assert!(!out.contains("bearer"), "{out}");
        toml::from_str::<toml_collection::Settings>(&out).unwrap();
        let back = read_toml(&out, true).unwrap();
        assert_eq!(back.auth_mode, "oauth2");
        assert_eq!(apply(&place, &out, &back).unwrap(), None);
        // One field changed: the others stay as written.
        let mut s4 = back.clone();
        s4.auth[2].value = "other".into();
        let out = apply(&place, &out, &s4).unwrap().unwrap();
        assert!(
            out.contains("client_id = \"other\"\nclient_secret"),
            "{out}"
        );

        // AWS: Bruno's names in the tab, Hermetic's in the file.
        let mut s5 = s4.clone();
        s5.auth_mode = "awsv4".into();
        s5.auth = vec![
            kv("accessKeyId", "AKID"),
            kv("secretAccessKey", "{{key}}"),
            kv("sessionToken", ""),
            kv("service", "s3"),
            kv("region", "eu-west-2"),
        ];
        let out = apply(&place, &out, &s5).unwrap().unwrap();
        assert!(
            out.ends_with("[auth.aws]\naccess_key_id = \"AKID\"\nsecret_access_key = \"{{key}}\"\nservice = \"s3\"\nregion = \"eu-west-2\"\n"),
            "{out}"
        );
        let back = read_toml(&out, true).unwrap();
        assert_eq!(
            (back.auth_mode.as_str(), back.auth[0].clone()),
            ("awsv4", kv("accessKeyId", "AKID"))
        );
        let mut none = back.clone();
        none.auth_mode = "none".into();
        none.auth.clear();
        let out = apply(&place, &out, &none).unwrap().unwrap();
        assert!(!out.contains("auth"), "{out}");
    }

    /// Every settings file in Bruno's own collection and e2e fixtures
    /// saves unchanged as nothing, and a change reads back as made.
    #[test]
    fn bruno_settings_files() {
        let roots: Vec<String> = ["BRUNO_COLLECTION", "BRUNO_E2E"]
            .iter()
            .filter_map(|v| std::env::var(v).ok())
            .collect();
        let mut seen = 0;
        for root in roots {
            let out = std::process::Command::new("find")
                .args([
                    &root,
                    "-name",
                    "collection.bru",
                    "-o",
                    "-name",
                    "folder.bru",
                    "-o",
                    "-name",
                    "folder.yml",
                    "-o",
                    "-name",
                    "opencollection.yml",
                ])
                .output()
                .unwrap();
            for path in String::from_utf8_lossy(&out.stdout).lines() {
                let text = std::fs::read_to_string(path).unwrap();
                let top = !path.ends_with("folder.bru") && !path.ends_with("folder.yml");
                let format = if path.ends_with(".yml") {
                    Format::Yaml
                } else {
                    Format::Bru
                };
                let place = Place {
                    file: path.into(),
                    top,
                    format,
                };
                let Ok(s) = read(&place) else { continue };
                assert_eq!(apply(&place, &text, &s).unwrap(), None, "{path}");
                let mut s2 = s.clone();
                s2.headers.push(kv("x-hermetic", "1"));
                let new = apply(&place, &text, &s2).unwrap().unwrap();
                let back = match format {
                    Format::Yaml => opencollection::read_settings(&new, top).unwrap(),
                    _ => from_bru(&BruFile::parse(&new).unwrap(), top),
                };
                assert_eq!(back, s2, "{path}");
                seen += 1;
            }
        }
        eprintln!("{seen} settings files");
    }
}
