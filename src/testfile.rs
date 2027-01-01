//! The test file format: what a `.toml` test file looks like, and loading it.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use reqwest::Method;
use reqwest::header::{HeaderName, HeaderValue};
use serde::Deserialize;
use serde_json::Value;

use crate::assert::{Assertion, Expr};
use crate::fixture::Fixture;
use crate::script::{Script, Scripts};
use crate::signature::Signature;
use crate::vars::{self, Vars};

/// A whole test file: variables and a list of `[[test]]` tables.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestFile {
    /// The oldest Hermetic that can run this file, like "1.2": set it
    /// when the file uses something newer, and an older Hermetic says
    /// which version is needed.
    pub hermetic: Option<String>,
    /// Variables every test in this file can use as `{{name}}`.
    #[serde(default)]
    pub vars: Vars,
    /// Environments, like `[env.staging]`: variables that replace `[vars]`
    /// when the file is run with `--env staging` (or picked in the app).
    /// Each one usually sets its own `base_url`.
    #[serde(default)]
    pub env: BTreeMap<String, Vars>,
    /// Where the webhook catcher listens; see `catcher_config`.
    catcher: Option<CatcherConfig>,
    #[serde(rename = "test", default)]
    pub tests: Vec<TestCase>,
    /// What can't run yet (in a Bruno collection), told before running.
    #[serde(skip)]
    pub notes: Vec<String>,
    /// Loaded from a Bruno collection, where scripts may set variables: a
    /// request using one that nothing sets is skipped, not refused.
    #[serde(skip)]
    pub bruno: bool,
}

/// Checks a file's `hermetic = "1.2"` against this program's version.
fn check_version(needs: &str) -> Result<()> {
    let numbers = |text: &str| -> Option<(u64, u64)> {
        let mut parts = text.trim().split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next().map_or(Some(0), |m| m.parse().ok())?;
        Some((major, minor))
    };
    let Some(wanted) = numbers(needs) else {
        bail!("`hermetic` is the version this file needs, like \"1.2\", not {needs:?}");
    };
    let this = env!("CARGO_PKG_VERSION");
    if numbers(this).is_some_and(|have| have < wanted) {
        bail!("this file needs Hermetic {needs} or later; this is Hermetic {this}");
    }
    Ok(())
}

/// Where the webhook catcher listens. Tests reach it as `{{catcher}}`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatcherConfig {
    /// 0 (the default) takes any free port.
    #[serde(default)]
    pub port: u16,
    /// 0.0.0.0 accepts webhooks from other machines or containers.
    #[serde(default = "default_host")]
    pub host: IpAddr,
}

impl Default for CatcherConfig {
    fn default() -> Self {
        Self {
            port: 0,
            host: default_host(),
        }
    }
}

fn default_host() -> IpAddr {
    Ipv4Addr::LOCALHOST.into()
}

/// A webhook the app should send after a test's request. Only one that
/// arrives after the request starts, and matches `method` and `path`, counts.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Webhook {
    /// Match only this method (any, if left out).
    method: Option<String>,
    /// Match only this path, like "/hooks/payments" (any, if left out).
    pub path: Option<String>,
    /// Seconds to wait for it.
    #[serde(default = "default_within")]
    pub within: f64,
    /// The same checks as `[test.expect]`, on the webhook.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    pub body_contains: Option<String>,
    #[serde(default)]
    pub json: BTreeMap<String, Value>,
    /// Check that the webhook is signed with this scheme and secret.
    pub signature: Option<Signature>,
}

fn default_within() -> f64 {
    10.0
}

impl Webhook {
    /// True if a webhook with this method and path is the one we wait for.
    pub fn matches(&self, method: &Method, path: &str) -> bool {
        self.method
            .as_ref()
            .is_none_or(|m| m.eq_ignore_ascii_case(method.as_str()))
            && self.path.as_deref().is_none_or(|p| p == path)
    }

    /// What it waits for, in words: "POST /hooks/payments", "webhook to /x".
    pub fn describe(&self) -> String {
        match (&self.method, &self.path) {
            (Some(m), Some(p)) => format!("{} {p}", m.to_uppercase()),
            (Some(m), None) => format!("{} webhook", m.to_uppercase()),
            (None, Some(p)) => format!("webhook to {p}"),
            (None, None) => "webhook".to_string(),
        }
    }

    /// Its content checks, in the same form as a response's.
    pub fn expect(&self) -> Expect {
        Expect {
            status: None,
            headers: self.headers.clone(),
            body_contains: self.body_contains.clone(),
            json: self.json.clone(),
        }
    }

    fn validate(&self) -> Result<()> {
        if let Some(method) = &self.method {
            Method::from_bytes(method.to_uppercase().as_bytes())
                .with_context(|| format!("bad method {method:?}"))?;
        }
        if !(self.within > 0.0 && self.within <= 600.0) {
            bail!("within = {} must be between 0 and 600 seconds", self.within);
        }
        if let Some(path) = &self.path
            && !path.starts_with('/')
        {
            bail!("path {path:?} must start with /");
        }
        if let Some(signature) = &self.signature {
            signature.validate().context("in signature")?;
        }
        self.expect().validate()
    }
}

/// One request and what its response should look like.
/// Text fields may contain `{{name}}` placeholders.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestCase {
    pub name: String,
    /// GET if left out, or the recorded method when replaying.
    method: Option<String>,
    /// A full URL, or a path like "/users/1" that is added to `{{base_url}}`.
    pub url: String,
    /// Query parameters, added to the URL (and encoded) when it is sent.
    #[serde(default)]
    pub query: BTreeMap<String, String>,
    /// A fixture file (from `catch --record`) to send instead of `body` or
    /// `json`, relative to the test file. Its body is sent exactly as
    /// recorded: placeholders in it are not filled in, as that would break
    /// signatures. `headers` here are added to (or replace) the recorded ones.
    replay: Option<PathBuf>,
    /// The fixture `replay` names, read when the file is loaded.
    #[serde(skip)]
    pub replayed: Option<Fixture>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// Raw request body.
    pub body: Option<String>,
    /// Request body as JSON; also sets `Content-Type: application/json`.
    pub json: Option<Value>,
    /// A GraphQL query or mutation, sent as `{"query", "variables"}` with
    /// POST (unless `method` says otherwise). A response with `errors`
    /// fails the test, unless the test checks `errors` itself.
    pub graphql: Option<String>,
    /// The variables for `graphql`.
    pub variables: Option<Value>,
    /// For a gRPC test: the method to call, like
    /// `helloworld.Greeter/SayHello`. The URL is the server's address
    /// (`grpc://localhost:50051`, or `grpcs://` for TLS); the message is
    /// `json`, or `send` for a method that takes a stream.
    pub grpc: Option<String>,
    /// For a gRPC test: the service's `.proto` file, relative to the
    /// test file. Left out, the server is asked (reflection).
    proto: Option<PathBuf>,
    /// The `.proto` file `proto` names, and the folders its imports are
    /// looked for in.
    #[serde(skip)]
    pub proto_file: Option<PathBuf>,
    #[serde(skip)]
    pub proto_paths: Vec<PathBuf>,
    /// For a WebSocket test (a `ws://` or `wss://` URL): the messages to
    /// send once connected, in order. Text is sent as it is; a table or
    /// list as JSON. For a gRPC test: the messages of a stream.
    #[serde(default)]
    pub send: Vec<Value>,
    /// For a WebSocket test: how many messages to wait for (1 if left
    /// out). They are the response body, as a JSON list.
    pub receive: Option<usize>,
    /// For a WebSocket test: how long to wait for them, in milliseconds
    /// (5000 if left out).
    pub wait_ms: Option<u64>,
    #[serde(default)]
    pub expect: Expect,
    /// Variable name -> JSON Pointer (or JSONPath) into the response body. Saved only
    /// when the test passes, for the tests after it to use.
    #[serde(default)]
    pub save: BTreeMap<String, String>,
    /// A webhook to wait for after the request.
    pub webhook: Option<Webhook>,
    /// Sign the request's body (sets the scheme's signature header).
    pub sign: Option<Signature>,
    /// How the request signs in: `auth.bearer`, `auth.basic`,
    /// `auth.digest`, `auth.oauth2` or `auth.aws`. Without it, the
    /// collection's or folder's `[auth]` is used.
    #[serde(rename = "auth")]
    auth_toml: Option<crate::toml_collection::Auth>,
    /// `script.pre` and `script.post`: JavaScript (or a `#!` command) run
    /// before the request and after the response.
    #[serde(default)]
    script: ScriptToml,
    /// Every script this test runs: the collection's and folders' too.
    #[serde(skip)]
    pub scripts: Scripts,
    /// Developer Mode: scripts may run external commands.
    #[serde(skip)]
    pub developer: bool,

    // The fields below come from Bruno collections (see `bruno.rs`); a
    // `.toml` file can't set them yet.
    /// Bruno's assertions, like `res.status: eq 200`.
    #[serde(skip)]
    pub asserts: Vec<Assertion>,
    /// Variables taken from the response by expression, like
    /// `token: res.body.token` (Bruno's `vars:post-response`).
    #[serde(skip)]
    pub save_from: BTreeMap<String, Expr>,
    /// The folder's and the request's own variables, over the file's.
    #[serde(skip)]
    pub vars: Vars,
    /// A form body, encoded (`name=value&...`) once variables are filled in.
    #[serde(skip)]
    pub form: Vec<(String, String)>,
    /// Basic auth (username, password), encoded once variables are filled in.
    #[serde(skip)]
    pub basic_auth: Option<(String, String)>,
    /// Digest, OAuth 2 or AWS Signature auth, done as it is sent.
    #[serde(skip)]
    pub auth: Option<crate::auth::Auth>,
    /// A GraphQL request, whichever way its body was written: `errors`
    /// in the response fail it, and with a `ws://` URL it subscribes.
    #[serde(skip)]
    pub is_graphql: bool,
    /// What Hermetic can't do yet for this request, told when it's loaded.
    #[serde(skip)]
    pub notes: Vec<String>,
}

/// A test's own scripts in a `.toml` file.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScriptToml {
    pre: Option<String>,
    post: Option<String>,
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
    /// JSON Pointer (like "/user/id") or JSONPath (like "$.user.id") ->
    /// expected value.
    #[serde(default)]
    pub json: BTreeMap<String, Value>,
}

impl TestFile {
    /// A test file put together in code (from a Bruno collection).
    pub fn from_parts(
        vars: Vars,
        env: BTreeMap<String, Vars>,
        tests: Vec<TestCase>,
    ) -> Result<TestFile> {
        for case in &tests {
            case.validate()
                .with_context(|| format!("in {:?}", case.name))?;
        }
        Ok(TestFile {
            hermetic: None,
            vars,
            env,
            catcher: None,
            tests,
            notes: Vec::new(),
            bruno: false,
        })
    }

    /// Loads a `.toml` test file, or Bruno requests (a `.bru` file, or a
    /// folder in a Bruno collection).
    pub fn load_any(path: &Path) -> Result<Self> {
        if crate::bruno::is_bruno_path(path) {
            crate::bruno::load(path)
        } else if crate::http_file::is_http(path) {
            crate::http_file::load(path)
        } else if path.is_dir() && crate::toml_collection::find_root(path).is_some() {
            crate::toml_collection::load_dir(path)
        } else if crate::http_file::is_http_folder(path) {
            crate::http_file::load_dir(path)
        } else {
            Self::load(path)
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("could not read {}", path.display()))?;
        let dir = path.parent().unwrap_or(Path::new(""));
        let mut file = Self::parse_in(&text, dir)
            .with_context(|| format!("invalid test file {}", path.display()))?;
        // In a collection: what hermetic.toml and folder.toml files set.
        crate::toml_collection::inherit(&mut file, path)?;
        // A .env file beside it (or above) gives {{process.env.NAME}}.
        let dir = if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        };
        let mut vars = crate::secrets::env_vars(dir)?;
        vars.extend(std::mem::take(&mut file.vars));
        file.vars = vars;
        Ok(file)
    }

    /// Parses a test file; `replay` paths are taken from the current folder.
    #[cfg(test)]
    pub fn parse(text: &str) -> Result<Self> {
        Self::parse_in(text, Path::new(""))
    }

    /// Parses a test file whose `replay` paths are relative to `dir`.
    pub fn parse_in(text: &str, dir: &Path) -> Result<Self> {
        // First, and leniently: a file made for a newer Hermetic should
        // say so, not fail on the first key this one doesn't know.
        if let Ok(toml::Value::Table(top)) = toml::from_str::<toml::Value>(text)
            && let Some(needs) = top.get("hermetic")
        {
            check_version(needs.as_str().unwrap_or_default())?;
        }
        let mut file: TestFile = toml::from_str(text)?;
        if file.tests.is_empty() {
            bail!("no [[test]] entries found");
        }
        for name in file.vars.keys() {
            check_name(name).context("in [vars]")?;
        }
        for (env, vars) in &file.env {
            check_env_name(env)?;
            for name in vars.keys() {
                check_name(name).with_context(|| format!("in [env.{env}]"))?;
            }
        }
        for case in &mut file.tests {
            if let Some(pre) = case.script.pre.take() {
                case.scripts.pre.push(Script::new(pre, ""));
            }
            if let Some(post) = case.script.post.take() {
                case.scripts.post.push(Script::new(post, ""));
            }
            case.is_graphql = case.graphql.is_some();
            if let Some(proto) = &case.proto {
                case.proto_file = Some(dir.join(proto));
            }
            if case.grpc.is_some() {
                case.proto_paths.push(dir.to_path_buf());
            }
            case.load_replay(dir)
                .and_then(|()| case.read_auth())
                .and_then(|()| case.validate())
                .with_context(|| format!("in test {:?}", case.name))?;
        }
        Ok(file)
    }

    /// True if any test runs a script (which may set any variable).
    pub fn has_scripts(&self) -> bool {
        self.tests.iter().any(|t| !t.scripts.is_empty())
    }

    /// Lets (or stops) this file's scripts run external commands.
    pub fn set_developer_mode(&mut self, on: bool) {
        for case in &mut self.tests {
            case.developer = on;
        }
    }

    /// Where to run a webhook catcher for this file, if it needs one: when it
    /// has a `[catcher]` table, or any test waits for a webhook.
    pub fn catcher_config(&self) -> Option<CatcherConfig> {
        if self.tests.iter().any(|t| t.webhook.is_some()) {
            Some(self.catcher.clone().unwrap_or_default())
        } else {
            self.catcher.clone()
        }
    }

    /// The variables that replace `[vars]` for one run: the environment's
    /// (if one is picked), then `--var` values over them. A file without
    /// environments runs with any `env`, so a folder of files can share one
    /// `--env`; a file that has environments, but not this one, is an error.
    pub fn overrides(&self, env: Option<&str>, cli_vars: &Vars) -> Result<Vars> {
        let mut vars = match env {
            Some(name) if !self.env.is_empty() => match self.env.get(name) {
                Some(vars) => vars.clone(),
                None => bail!(
                    "no environment {name:?} (this file has: {})",
                    self.env.keys().cloned().collect::<Vec<_>>().join(", ")
                ),
            },
            _ => Vars::new(),
        };
        vars.extend(cli_vars.clone());
        Ok(vars)
    }

    /// Makes sure every `{{name}}` refers to a variable that exists by the
    /// time its test runs: from `[vars]`, `--var`, `{{catcher}}`, or an earlier
    /// test's `save`.
    pub fn check_variables(&self, cli_vars: &Vars) -> Result<()> {
        let mut known: BTreeSet<&str> = self
            .vars
            .keys()
            .chain(cli_vars.keys())
            .map(String::as_str)
            .collect();
        if self.catcher_config().is_some() {
            known.insert(CATCHER_VAR);
        }
        let known_vars: Vars = self
            .vars
            .iter()
            .chain(cli_vars)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for case in &self.tests {
            for name in case.variables_used() {
                if !known.contains(name.as_str())
                    && !vars::is_set(&name, &known_vars)
                    && !self.bruno
                    && !self.has_scripts()
                {
                    if name == BASE_URL_VAR && case.url.starts_with('/') {
                        bail!(
                            "test {:?} has the path {:?} as its URL: set base_url in [vars] \
                             or an [env.NAME] table, or use --var base_url=...",
                            case.name,
                            case.url
                        );
                    }
                    let in_envs: Vec<&str> = self
                        .env
                        .iter()
                        .filter(|(_, vars)| vars.contains_key(&name))
                        .map(|(env, _)| env.as_str())
                        .collect();
                    if let Some(first) = in_envs.first() {
                        bail!(
                            "test {:?} uses {{{{{name}}}}}, which is set in the {} \
                             environment{}: pick one with --env {first}",
                            case.name,
                            in_envs.join(", "),
                            if in_envs.len() > 1 { "s" } else { "" }
                        );
                    }
                    if let Some(secret) = name.strip_prefix(crate::keychain::PREFIX) {
                        match crate::keychain::get(secret) {
                            Err(e) => bail!("test {:?} uses {{{{{name}}}}}, but {e:#}", case.name),
                            _ => bail!(
                                "test {:?} uses {{{{{name}}}}}, which the keychain doesn't have: \
                                 add it with `hermetic keychain set {secret}`",
                                case.name
                            ),
                        }
                    }
                    bail!(
                        "test {:?} uses {{{{{name}}}}}, which is not set by the file's \
                         variables, --var or the save of an earlier test",
                        case.name
                    );
                }
            }
            known.extend(case.saves().map(String::as_str));
            // A `secret_env` that is not set fails now, not mid-run.
            let signatures = case
                .sign
                .iter()
                .chain(case.webhook.iter().flat_map(|w| w.signature.iter()));
            for signature in signatures {
                signature
                    .secret()
                    .with_context(|| format!("test {:?}", case.name))?;
            }
        }
        Ok(())
    }
}

/// The variable holding the catcher's URL, like "http://127.0.0.1:41234".
pub const CATCHER_VAR: &str = "catcher";

/// The variable a URL like "/users/1" is added to.
pub const BASE_URL_VAR: &str = "base_url";

/// Environment names: letters, digits, `_` and `-` (like "local", "pre-prod").
fn check_env_name(name: &str) -> Result<()> {
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        bail!("bad environment name {name:?}: use letters, digits, _ and -");
    }
    Ok(())
}

fn check_name(name: &str) -> Result<()> {
    if !vars::is_valid_name(name) {
        bail!("bad variable name {name:?}: use letters, digits and _");
    }
    Ok(())
}

impl TestCase {
    /// A request with nothing else set.
    pub fn new(name: impl Into<String>, method: &str, url: impl Into<String>) -> TestCase {
        TestCase {
            name: name.into(),
            method: Some(method.to_uppercase()),
            url: url.into(),
            query: BTreeMap::new(),
            replay: None,
            replayed: None,
            headers: BTreeMap::new(),
            body: None,
            json: None,
            graphql: None,
            variables: None,
            grpc: None,
            proto: None,
            proto_file: None,
            proto_paths: Vec::new(),
            send: Vec::new(),
            receive: None,
            wait_ms: None,
            expect: Expect::default(),
            save: BTreeMap::new(),
            webhook: None,
            sign: None,
            asserts: Vec::new(),
            save_from: BTreeMap::new(),
            vars: Vars::new(),
            form: Vec::new(),
            basic_auth: None,
            auth: None,
            is_graphql: false,
            notes: Vec::new(),
            auth_toml: None,
            script: ScriptToml::default(),
            scripts: Scripts::default(),
            developer: false,
        }
    }

    /// The names of the variables this test saves for later ones.
    pub fn saves(&self) -> impl Iterator<Item = &String> {
        self.save.keys().chain(self.save_from.keys())
    }

    /// Sets the HTTP method (a script may change it).
    pub fn set_method(&mut self, method: &str) {
        if self.method.as_deref().map(str::to_uppercase) != Some(method.to_uppercase()) {
            self.method = Some(method.to_uppercase());
        }
    }

    /// The HTTP method; "post" and "POST" both work.
    pub fn method(&self) -> Result<Method> {
        let name = match (&self.method, &self.replayed) {
            (Some(method), _) => method.as_str(),
            (None, Some(fixture)) => fixture.method.as_str(),
            (None, None) if self.graphql.is_some() => "POST",
            (None, None) => "GET",
        };
        Method::from_bytes(name.to_uppercase().as_bytes())
            .with_context(|| format!("bad method {name:?}"))
    }

    /// Sets what the test's `auth` table asks for.
    fn read_auth(&mut self) -> Result<()> {
        let Some(auth) = self.auth_toml.take() else {
            return Ok(());
        };
        auth.validate().context("in auth")?;
        if self
            .headers
            .keys()
            .any(|h| h.eq_ignore_ascii_case("authorization"))
        {
            bail!("set `auth` or an Authorization header, not both");
        }
        auth.apply(self);
        Ok(())
    }

    fn load_replay(&mut self, dir: &Path) -> Result<()> {
        if let Some(path) = &self.replay {
            self.replayed = Some(Fixture::load(&dir.join(path))?);
        }
        Ok(())
    }

    /// Catches mistakes when the file is loaded, before any request is sent.
    fn validate(&self) -> Result<()> {
        self.method()?;
        if self.body.is_some() && self.json.is_some() {
            bail!("set `body` or `json`, not both");
        }
        if self.replay.is_some() && (self.body.is_some() || self.json.is_some()) {
            bail!("`replay` sends the recorded body: leave out `body` and `json`");
        }
        if self.graphql.is_some()
            && (self.body.is_some() || self.json.is_some() || self.replay.is_some())
        {
            bail!("`graphql` is the body: leave out `body`, `json` and `replay`");
        }
        if !self.send.is_empty()
            && (self.body.is_some()
                || self.json.is_some()
                || self.graphql.is_some()
                || self.replay.is_some())
        {
            bail!(
                "`send` is for a WebSocket test: leave out `body`, `json`, `graphql` and `replay`"
            );
        }
        match &self.grpc {
            Some(_) if self.graphql.is_some() || self.replay.is_some() => {
                bail!("`grpc` calls a method: leave out `graphql` and `replay`")
            }
            Some(method) if !method.contains("{{") => {
                crate::grpc::split_method(method)?;
            }
            None if self.proto.is_some() => bail!("`proto` goes with `grpc`, which isn't set"),
            _ => {}
        }
        match &self.variables {
            Some(_) if self.graphql.is_none() => {
                bail!("`variables` goes with `graphql`, which isn't set")
            }
            Some(v) if !v.is_object() => bail!("`variables` must be a table of name = value"),
            _ => {}
        }
        for (name, value) in &self.headers {
            HeaderName::try_from(name).with_context(|| format!("bad header name {name:?}"))?;
            HeaderValue::try_from(value).with_context(|| format!("bad value for header {name}"))?;
        }
        self.expect.validate().context("in [test.expect]")?;
        for (name, pointer) in &self.save {
            check_name(name).context("in save")?;
            crate::query::check_key(pointer).with_context(|| format!("in save {name}"))?;
        }
        if let Some(webhook) = &self.webhook {
            webhook.validate().context("in [test.webhook]")?;
        }
        if let Some(sign) = &self.sign {
            sign.validate().context("in sign")?;
        }
        Ok(())
    }

    /// Calls `f` on every field that may hold `{{name}}` placeholders. This is
    /// the one list of them: finding variables and filling them in both use it.
    fn each_template(&mut self, f: &mut dyn FnMut(Template<'_>) -> Result<()>) -> Result<()> {
        use Template::{Json, Text};
        f(Text(&mut self.url))?;
        for value in self.query.values_mut() {
            f(Text(value))?;
        }
        for value in self.headers.values_mut() {
            f(Text(value))?;
        }
        if let Some(body) = &mut self.body {
            f(Text(body))?;
        }
        if let Some(json) = &mut self.json {
            f(Json(json))?;
        }
        if let Some(query) = &mut self.graphql {
            f(Text(query))?;
        }
        if let Some(method) = &mut self.grpc {
            f(Text(method))?;
        }
        if let Some(variables) = &mut self.variables {
            f(Json(variables))?;
        }
        for message in &mut self.send {
            f(Json(message))?;
        }
        self.expect.each_template(f)?;
        if let Some(webhook) = &mut self.webhook {
            if let Some(path) = &mut webhook.path {
                f(Text(path))?;
            }
            for value in webhook.headers.values_mut() {
                f(Text(value))?;
            }
            if let Some(needle) = &mut webhook.body_contains {
                f(Text(needle))?;
            }
            for value in webhook.json.values_mut() {
                f(Json(value))?;
            }
            if let Some(secret) = webhook.signature.as_mut().and_then(|s| s.secret.as_mut()) {
                f(Text(secret))?;
            }
        }
        if let Some(secret) = self.sign.as_mut().and_then(|s| s.secret.as_mut()) {
            f(Text(secret))?;
        }
        for assertion in &mut self.asserts {
            f(Text(&mut assertion.rhs))?;
        }
        for (_, value) in &mut self.form {
            f(Text(value))?;
        }
        if let Some((user, password)) = &mut self.basic_auth {
            f(Text(user))?;
            f(Text(password))?;
        }
        if let Some(auth) = &mut self.auth {
            for text in auth.texts_mut() {
                f(Text(text))?;
            }
        }
        Ok(())
    }

    /// The names of all variables this test uses.
    pub fn variables_used(&self) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        let mut add =
            |text: &str| names.extend(vars::placeholders(text).into_iter().map(str::to_string));
        // Walking needs `&mut` access, so walk a copy; nothing is changed.
        let _ = self.clone().each_template(&mut |field| {
            match field {
                Template::Text(text) => add(text),
                Template::Json(json) => json_strings(json, &mut add),
            }
            Ok(())
        });
        for value in self.vars.values() {
            json_strings(value, &mut |text| {
                names.extend(vars::placeholders(text).into_iter().map(str::to_string))
            });
        }
        if self.url.starts_with('/') {
            names.insert(BASE_URL_VAR.to_string());
        }
        // A variable this test sets itself is not needed from elsewhere,
        // unless one of its own values uses it.
        names.retain(|name| !self.vars.contains_key(name));
        names
    }

    /// A copy of this test with every placeholder filled in.
    pub fn render(&self, vars: &Vars) -> Result<TestCase> {
        // The test's own variables go over the others; their values may use
        // the others, or each other one level deep.
        let mut merged;
        let vars = if self.vars.is_empty() {
            vars
        } else {
            merged = vars.clone();
            merged.extend(self.vars.clone());
            let own: Vars = self
                .vars
                .iter()
                .map(|(name, value)| Ok((name.clone(), vars::render_json(value, &merged)?)))
                .collect::<Result<_>>()?;
            merged.extend(own);
            &merged
        };
        let mut case = self.clone();
        case.each_template(&mut |field| {
            match field {
                Template::Text(text) => *text = vars::render(text, vars)?,
                Template::Json(json) => *json = vars::render_json(json, vars)?,
            }
            Ok(())
        })?;
        if case.url.starts_with('/') {
            let base =
                vars::render(&format!("{{{{{BASE_URL_VAR}}}}}"), vars).with_context(|| {
                    format!("the URL {:?} is a path, but base_url is not set", case.url)
                })?;
            case.url = format!("{}{}", base.trim_end_matches('/'), case.url);
        }
        // A GraphQL request is a JSON body of the query and its variables.
        if let Some(query) = &case.graphql {
            let mut body = serde_json::Map::new();
            body.insert("query".into(), Value::from(query.trim()));
            if let Some(variables) = case.variables.take() {
                body.insert("variables".into(), variables);
            }
            case.json = Some(Value::Object(body));
        }
        Ok(case)
    }
}

/// A field that may hold `{{name}}` placeholders.
enum Template<'a> {
    Text(&'a mut String),
    /// Every string inside it may hold placeholders.
    Json(&'a mut Value),
}

impl Expect {
    fn validate(&self) -> Result<()> {
        for name in self.headers.keys() {
            HeaderName::try_from(name).with_context(|| format!("bad header name {name:?}"))?;
        }
        for pointer in self.json.keys() {
            crate::query::check_key(pointer).context("in json")?;
        }
        Ok(())
    }

    fn each_template(&mut self, f: &mut dyn FnMut(Template<'_>) -> Result<()>) -> Result<()> {
        for value in self.headers.values_mut() {
            f(Template::Text(value))?;
        }
        if let Some(needle) = &mut self.body_contains {
            f(Template::Text(needle))?;
        }
        for value in self.json.values_mut() {
            f(Template::Json(value))?;
        }
        Ok(())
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

    #[test]
    fn webhook_sample_is_valid() {
        let file = TestFile::parse(include_str!("../samples/webhook.toml")).unwrap();
        assert_eq!(file.tests.len(), 1);
        file.check_variables(&Vars::new()).unwrap();
    }

    #[test]
    fn replay_sample_is_valid_and_its_fixture_is_loaded() {
        let file = TestFile::load(Path::new("samples/replay.toml")).unwrap();
        let case = &file.tests[0];
        let fixture = case.replayed.as_ref().expect("fixture loaded");
        assert_eq!(fixture.path, "/hooks/payments");
        // No `method` in the test: the recorded one is used.
        assert_eq!(case.method().unwrap(), Method::POST);
        file.check_variables(&Vars::new()).unwrap();
    }

    #[test]
    fn replay_paths_are_relative_to_the_test_file() {
        let dir = crate::fixture::tests::temp_dir();
        std::fs::create_dir(dir.join("fixtures")).unwrap();
        std::fs::write(
            dir.join("fixtures/hook.toml"),
            "method = \"PUT\"\npath = \"/x\"\nbody = \"hi\"",
        )
        .unwrap();
        let test = "[[test]]\nname = \"a\"\nurl = \"http://x\"\nreplay = \"fixtures/hook.toml\"\n";
        std::fs::write(dir.join("t.toml"), test).unwrap();
        let file = TestFile::load(&dir.join("t.toml")).unwrap();
        assert_eq!(file.tests[0].method().unwrap(), Method::PUT);

        // The test's own method wins over the recorded one.
        std::fs::write(dir.join("t.toml"), format!("{test}method = \"POST\"\n")).unwrap();
        let file = TestFile::load(&dir.join("t.toml")).unwrap();
        assert_eq!(file.tests[0].method().unwrap(), Method::POST);

        // A missing fixture names the file it looked for.
        std::fs::remove_file(dir.join("fixtures/hook.toml")).unwrap();
        let err = format!("{:#}", TestFile::load(&dir.join("t.toml")).unwrap_err());
        assert!(err.contains("fixtures/hook.toml"), "{err}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn replay_cannot_have_its_own_body() {
        let dir = crate::fixture::tests::temp_dir();
        std::fs::write(dir.join("hook.toml"), "method = \"POST\"\npath = \"/\"").unwrap();
        let text = "[[test]]\nname = \"a\"\nurl = \"http://x\"\nreplay = \"hook.toml\"\njson = {}";
        let err = format!("{:#}", TestFile::parse_in(text, &dir).unwrap_err());
        assert!(err.contains("leave out `body` and `json`"), "{err}");
        std::fs::remove_dir_all(dir).unwrap();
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
    fn graphql_is_a_json_body() {
        let file = TestFile::parse(
            r#"
            [[test]]
            name = "users"
            url = "http://x/graphql"
            graphql = """
            query Users($n: Int) { users(first: $n) { id } }
            """
            variables = { n = "{{count}}" }
            "#,
        )
        .unwrap();
        let vars = Vars::from([("count".to_string(), Value::from(3))]);
        let case = file.tests[0].render(&vars).unwrap();
        assert_eq!(case.method().unwrap(), Method::POST);
        assert_eq!(
            case.json,
            Some(serde_json::json!({
                "query": "query Users($n: Int) { users(first: $n) { id } }",
                "variables": { "n": 3 }
            }))
        );
        for (bad, why) in [
            ("graphql = \"{ a }\"\njson = {}", "leave out"),
            ("variables = { a = 1 }", "goes with `graphql`"),
            ("graphql = \"{ a }\"\nvariables = 1", "must be a table"),
        ] {
            let text = format!("[[test]]\nname = \"a\"\nurl = \"http://x\"\n{bad}");
            let err = format!("{:#}", TestFile::parse(&text).unwrap_err());
            assert!(err.contains(why), "{err}");
        }
    }

    #[test]
    fn grpc_keys() {
        let parse = |keys: &str| {
            TestFile::parse_in(
                &format!("[[test]]\nname = \"a\"\nurl = \"grpc://localhost:50051\"\n{keys}\n"),
                Path::new("/somewhere"),
            )
        };
        let file =
            parse("grpc = \"hello.Greeter/SayHello\"\nproto = \"protos/hello.proto\"").unwrap();
        let test = &file.tests[0];
        assert_eq!(test.grpc.as_deref(), Some("hello.Greeter/SayHello"));
        assert_eq!(
            test.proto_file.as_deref(),
            Some(Path::new("/somewhere/protos/hello.proto"))
        );
        assert_eq!(test.proto_paths, [PathBuf::from("/somewhere")]);
        // The method may be a placeholder; checked when it's filled in.
        assert!(parse("grpc = \"{{method}}\"").is_ok());
        for (keys, why) in [
            ("grpc = \"SayHello\"", "isn't a method"),
            ("proto = \"hello.proto\"", "`proto` goes with `grpc`"),
            (
                "grpc = \"a.B/C\"\ngraphql = \"{ me }\"",
                "leave out `graphql`",
            ),
        ] {
            let err = format!("{:#}", parse(keys).unwrap_err());
            assert!(err.contains(why), "{keys}: {err}");
        }
    }

    #[test]
    fn auth_tables() {
        let parse = |auth: &str| {
            TestFile::parse(&format!(
                "[[test]]\nname = \"a\"\nurl = \"http://x\"\n{auth}\n"
            ))
        };
        use crate::auth::Auth;
        let file = parse("auth.digest = { username = \"ada\", password = \"{{pw}}\" }").unwrap();
        assert_eq!(
            file.tests[0].auth,
            Some(Auth::Digest {
                username: "ada".into(),
                password: "{{pw}}".into()
            })
        );
        // Its variables are checked like any others.
        assert!(file.tests[0].variables_used().contains("pw"));

        let file = parse(
            "[test.auth.oauth2]\ngrant_type = \"authorization_code\"\nauthorization_url = \"http://a/authorize\"\naccess_token_url = \"http://a/token\"\nclient_id = \"app\"\npkce = true",
        )
        .unwrap();
        let Some(Auth::OAuth2(o)) = &file.tests[0].auth else {
            panic!("{:?}", file.tests[0].auth)
        };
        assert_eq!((o.pkce.as_str(), o.client_id.as_str()), ("true", "app"));

        let file = parse("auth.basic = { username = \"ada\", password = \"pw\" }").unwrap();
        assert_eq!(
            file.tests[0].basic_auth,
            Some(("ada".to_string(), "pw".to_string()))
        );
        let file = parse("auth.bearer = \"{{token}}\"").unwrap();
        assert_eq!(file.tests[0].headers["Authorization"], "Bearer {{token}}");

        for (bad, why) in [
            ("auth = {}", "needs one of"),
            (
                "auth = { bearer = \"t\", digest = { username = \"a\" } }",
                "not several",
            ),
            (
                "auth.oauth2 = { client_id = \"app\" }",
                "access_token_url is needed",
            ),
            (
                "auth.oauth2 = { access_token_url = \"http://a\", grant_type = \"implicit\" }",
                "grant_type is",
            ),
            (
                "auth.aws = { access_key_id = \"a\" }",
                "secret_access_key is needed",
            ),
            (
                "auth.digest = { username = \"a\", pasword = \"b\" }",
                "pasword",
            ),
            (
                "auth.bearer = \"t\"\nheaders = { authorization = \"x\" }",
                "not both",
            ),
        ] {
            let err = format!("{:#}", parse(bad).unwrap_err());
            assert!(err.contains(why), "{bad}: {err}");
        }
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

    const WEBHOOK: &str = r#"
        [[test]]
        name = "pay"
        method = "POST"
        url = "{{base}}/payments"
        json = { amount = 2500, webhook_url = "{{catcher}}/hooks/{{kind}}" }

        [test.webhook]
        method = "post"
        path = "/hooks/{{kind}}"
        json = { "/amount" = 2500, "/type" = "{{kind}}.succeeded" }
    "#;

    fn vars_of(pairs: &[(&str, Value)]) -> Vars {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    }

    #[test]
    fn webhook_defaults_and_matching() {
        let file = TestFile::parse(WEBHOOK).unwrap();
        let w = file.tests[0].webhook.as_ref().unwrap();
        assert_eq!(w.within, 10.0);
        assert!(
            w.matches(&Method::POST, "/hooks/{{kind}}"),
            "method is not case-sensitive"
        );
        assert!(!w.matches(&Method::PUT, "/hooks/{{kind}}"));
        assert!(!w.matches(&Method::POST, "/hooks/other"));
        // Left out: any method, any path.
        let any: Webhook = toml::from_str("").unwrap();
        assert!(any.matches(&Method::DELETE, "/whatever"));
    }

    #[test]
    fn a_file_with_webhooks_gets_a_catcher_variable() {
        let file = TestFile::parse(WEBHOOK).unwrap();
        assert_eq!(file.catcher_config().unwrap().port, 0);
        let cli = vars_of(&[("base", "http://x".into()), ("kind", "payment".into())]);
        file.check_variables(&cli).unwrap();
        let used = file.tests[0].variables_used();
        assert!(
            used.contains("catcher") && used.contains("kind"),
            "{used:?}"
        );
    }

    #[test]
    fn catcher_variable_needs_a_catcher() {
        let file = TestFile::parse(
            r#"[[test]]
            name = "a"
            url = "{{catcher}}/x""#,
        )
        .unwrap();
        assert!(file.catcher_config().is_none());
        assert!(file.check_variables(&Vars::new()).is_err());
        // A [catcher] table on its own is enough.
        let file = TestFile::parse(
            "[catcher]\nport = 9999\n[[test]]\nname = \"a\"\nurl = \"{{catcher}}/x\"",
        )
        .unwrap();
        assert_eq!(file.catcher_config().unwrap().port, 9999);
        file.check_variables(&Vars::new()).unwrap();
    }

    #[test]
    fn renders_webhook_fields() {
        let file = TestFile::parse(WEBHOOK).unwrap();
        let vars = vars_of(&[
            ("base", "http://app".into()),
            ("catcher", "http://127.0.0.1:5000".into()),
            ("kind", "payment".into()),
        ]);
        let case = file.tests[0].render(&vars).unwrap();
        assert_eq!(
            case.json.as_ref().unwrap()["webhook_url"],
            "http://127.0.0.1:5000/hooks/payment"
        );
        let w = case.webhook.unwrap();
        assert_eq!(w.path.as_deref(), Some("/hooks/payment"));
        assert_eq!(w.json["/type"], "payment.succeeded");
    }

    #[test]
    fn rejects_bad_webhook_settings() {
        for (bad, why) in [
            ("within = 0", "between 0 and 600"),
            ("path = \"hooks\"", "must start with /"),
            ("json = { \"type\" = 1 }", "JSON Pointer"),
            ("method = \"BAD METHOD\"", "bad method"),
            ("staus = 1", "staus"),
        ] {
            let text =
                format!("[[test]]\nname = \"a\"\nurl = \"http://x\"\n[test.webhook]\n{bad}\n");
            let err = format!("{:#}", TestFile::parse(&text).unwrap_err());
            assert!(err.contains(why), "{bad}: {err}");
        }
    }

    #[test]
    fn rejects_empty_file() {
        assert!(TestFile::parse("").is_err());
    }
}
