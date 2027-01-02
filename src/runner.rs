//! Running test files: send each request, check the response, report.

use std::collections::{BTreeMap, HashSet};
use std::io::{self, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use axum::http::StatusCode;
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Method, Url};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::assert::Expr;
use crate::catcher::{self, Captured};
use crate::check::{Response, check};
use crate::contract::Contract;
use crate::openapi::{Seen, SeenWebhook};
use crate::script::{self, Phase, ScriptRequest, ScriptResponse};
use crate::signature;
use crate::testfile::{CATCHER_VAR, TestCase, TestFile, Webhook};
use crate::vars::Vars;

/// How many tests passed, failed or were skipped.
#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct Tally {
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
}

/// What happened to one test, as soon as it is known.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TestResult {
    /// Its place in the file, from 0.
    pub index: usize,
    pub name: String,
    pub outcome: Outcome,
    /// What its scripts printed (console.log).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub logs: Vec<String>,
    /// The request and response, for `hermetic docs`; None if nothing
    /// came back.
    #[serde(skip)]
    pub seen: Option<Box<Seen>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Outcome {
    Passed {
        ms: u64,
    },
    /// Each failure is one line, like "status: expected 200, got 404".
    Failed {
        ms: u64,
        failures: Vec<String>,
    },
    /// Not run: it needs a variable that an earlier test failed to save,
    /// or (in a Bruno collection) one that nothing sets.
    Skipped {
        needs: String,
        /// Why, when it isn't an earlier test that failed.
        #[serde(skip_serializing_if = "Option::is_none")]
        why: Option<String>,
    },
}

/// How to run: the environment and variables, and the suite options.
#[derive(Default)]
pub struct RunOptions<'a> {
    pub env: Option<&'a str>,
    /// --var values: they win over everything else.
    pub vars: Vars,
    /// Give up on each request after this long (30 s if zero).
    pub timeout: Duration,
    /// Let scripts run external commands.
    pub developer: bool,
    /// Check every response against this OpenAPI description.
    pub contract: Option<&'a Contract>,
    /// Stop at the first test that fails.
    pub bail: bool,
    /// Run everything this many times (0: once, or once per data row).
    pub iterations: usize,
    /// A data file's rows: each iteration gets the next one as variables.
    pub data: Vec<Vars>,
    /// Play responses from this cassette, or record them into it.
    pub cassette: Option<crate::cassette::Cassette>,
}

/// One file's part of a run.
#[derive(Debug, Clone)]
pub struct FileRun {
    pub path: String,
    pub notes: Vec<String>,
    pub results: Vec<TestResult>,
}

/// Everything a run of test files came to, for reports and docs.
#[derive(Debug, Clone)]
pub struct Run {
    pub tally: Tally,
    pub files: Vec<FileRun>,
    /// When it started, in milliseconds since 1970.
    pub started: i64,
    pub ms: u64,
}

impl Run {
    /// Every request that got a response, with the response.
    pub fn seen(&self) -> Vec<Seen> {
        self.files
            .iter()
            .flat_map(|f| &f.results)
            .filter_map(|r| r.seen.as_deref().cloned())
            .collect()
    }
}

/// Runs every test in every file, in order, and hands back every result
/// with what was sent and received (for reports and `hermetic docs`).
/// With a `contract`, each response is also checked against it: a test
/// whose response breaks it fails. (Values it saved still reach the tests
/// after it.) With a cassette, responses are played from it or recorded.
pub async fn run_files_seeing(paths: &[PathBuf], mut options: RunOptions<'_>) -> Result<Run> {
    match options.cassette.take() {
        Some(cassette) => crate::cassette::scope(cassette, run_all(paths, &options)).await,
        None => run_all(paths, &options).await,
    }
}

async fn run_all(paths: &[PathBuf], options: &RunOptions<'_>) -> Result<Run> {
    let env = options.env;
    let developer = options.developer;
    let contract = options.contract;
    let timeout = if options.timeout.is_zero() {
        Duration::from_secs(30)
    } else {
        options.timeout
    };
    let started_at = Instant::now();
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    // Load and check every file first, so a mistake in one fails before
    // any request is sent.
    let iterations = match (options.iterations, options.data.len()) {
        (0, 0) => 1,
        (0, rows) => rows,
        (n, _) => n,
    };
    // Each iteration's variables: its data row, then --var on top.
    let iteration_vars = |i: usize| -> Vars {
        let mut vars = options
            .data
            .get(i % options.data.len().max(1))
            .cloned()
            .unwrap_or_default();
        vars.extend(options.vars.clone());
        vars
    };
    let files = paths
        .iter()
        .map(|path| {
            let mut file = TestFile::load_any(path)?;
            file.set_developer_mode(developer);
            // Check with the first iteration's values (the rows share names).
            file.overrides(env, &iteration_vars(0))
                .and_then(|vars| file.check_variables(&vars))
                .with_context(|| format!("in {}", path.display()))?;
            Ok((path, file))
        })
        .collect::<Result<Vec<_>>>()?;
    if let Some(env) = env
        && files.iter().all(|(_, file)| file.env.is_empty())
    {
        anyhow::bail!("--env {env}: none of the files has environments ([env.NAME] tables)");
    }

    let client = Client::builder().timeout(timeout).build()?;
    let mut out = io::stdout();
    let mut total = Tally::default();
    let mut runs = Vec::new();

    let mut stopped = false;
    'run: for iteration in 0..iterations {
        if iterations > 1 {
            writeln!(out, "Iteration {} of {iterations}", iteration + 1)?;
        }
        let cli_vars = iteration_vars(iteration);
        for (path, file) in &files {
            let overrides = file.overrides(env, &cli_vars)?;
            let overrides = &overrides;
            writeln!(out, "{}", path.display())?;
            for note in &file.notes {
                writeln!(out, "  ! {note}")?;
            }
            let mut results = Vec::new();
            let mut broke = 0;
            let (mut tally, stop) =
                run_file_inner(&client, file, overrides, options.bail, |result| {
                    let mut result = result.clone();
                    if let (Some(contract), Some(seen)) = (contract, result.seen.as_deref()) {
                        let failures = contract.check(seen);
                        if !failures.is_empty() {
                            result.outcome = match result.outcome {
                                Outcome::Passed { ms } => {
                                    broke += 1;
                                    Outcome::Failed { ms, failures }
                                }
                                Outcome::Failed {
                                    ms,
                                    failures: mut had,
                                } => {
                                    had.extend(failures);
                                    Outcome::Failed { ms, failures: had }
                                }
                                other => other,
                            };
                        }
                    }
                    print_result(&mut out, &result)?;
                    results.push(result);
                    Ok(())
                })
                .await?;
            tally.passed -= broke;
            tally.failed += broke;
            runs.push(FileRun {
                path: if iterations > 1 {
                    format!("{} (iteration {})", path.display(), iteration + 1)
                } else {
                    path.display().to_string()
                },
                notes: file.notes.clone(),
                results,
            });
            total.passed += tally.passed;
            total.failed += tally.failed;
            total.skipped += tally.skipped;
            // A contract can fail a test the file run itself passed.
            if options.bail && (stop || broke > 0) {
                stopped = true;
                break 'run;
            }
        }
    }
    if stopped {
        writeln!(out, "\nStopped at the first failure (--bail).")?;
    }

    writeln!(
        out,
        "\n{} tests: {} passed, {} failed, {} skipped",
        total.passed + total.failed + total.skipped,
        total.passed,
        total.failed,
        total.skipped
    )?;
    Ok(Run {
        tally: total,
        files: runs,
        started,
        ms: started_at.elapsed().as_millis() as u64,
    })
}

/// Runs one file's tests, printing each result the way `hermetic test` does.
#[cfg(test)]
async fn run_file(
    client: &Client,
    file: &TestFile,
    cli_vars: &Vars,
    out: &mut impl Write,
) -> Result<Tally> {
    run_file_with(client, file, cli_vars, |result| print_result(out, result)).await
}

fn print_result(out: &mut impl Write, result: &TestResult) -> Result<()> {
    let name = &result.name;
    match &result.outcome {
        Outcome::Passed { ms } => writeln!(out, "  ✓ {name} ({ms} ms)")?,
        Outcome::Failed { ms, failures } => {
            writeln!(out, "  ✗ {name} ({ms} ms)")?;
            for failure in failures {
                writeln!(out, "      {failure}")?;
            }
        }
        Outcome::Skipped { needs, why: None } => writeln!(
            out,
            "  - {name} (skipped: needs {{{{{needs}}}}} from a test that did not pass)"
        )?,
        Outcome::Skipped { why: Some(why), .. } => writeln!(out, "  - {name} (skipped: {why})")?,
    }
    for line in &result.logs {
        writeln!(out, "      │ {line}")?;
    }
    Ok(())
}

/// Runs one file's tests in order, handing saved variables forward, and
/// hands each result to `on_result` as soon as it is known: the CLI prints
/// it, the desktop app sends it to the window. `cli_vars` are the values
/// that replace `[vars]` (`TestFile::overrides`: environment and --var);
/// the caller checks the file's variables first (`TestFile::check_variables`).
pub async fn run_file_with(
    client: &Client,
    file: &TestFile,
    cli_vars: &Vars,
    on_result: impl FnMut(&TestResult) -> Result<()>,
) -> Result<Tally> {
    Ok(run_file_inner(client, file, cli_vars, false, on_result)
        .await?
        .0)
}

/// [`run_file_with`], stopping after the first test that fails if `bail`.
/// Says whether it stopped.
pub async fn run_file_inner(
    client: &Client,
    file: &TestFile,
    cli_vars: &Vars,
    bail: bool,
    mut on_result: impl FnMut(&TestResult) -> Result<()>,
) -> Result<(Tally, bool)> {
    // Each file starts from its own [vars], then {{catcher}}; --var wins over
    // both, so the same file can be pointed at another server (or tell an app
    // in a container to reach the catcher at host.docker.internal).
    let mut vars = file.vars.clone();
    // A file whose tests wait for webhooks gets its own catcher. It stops
    // when `catcher` is dropped at the end of this function.
    let mut catcher = match file.catcher_config() {
        Some(cfg) => {
            let running = catcher::start(SocketAddr::new(cfg.host, cfg.port), StatusCode::OK)
                .await
                .context("could not start the webhook catcher")?;
            vars.insert(CATCHER_VAR.to_string(), Value::from(running.url()));
            Some(running)
        }
        None => None,
    };
    vars.extend(cli_vars.clone());
    // Variables that a failed or skipped test would have saved.
    let mut unavailable: HashSet<String> = HashSet::new();
    let mut tally = Tally::default();
    let scripted = file.has_scripts();

    for (index, case) in file.tests.iter().enumerate() {
        let needs = case.variables_used();
        let skip = match needs.iter().find(|name| unavailable.contains(*name)) {
            Some(name) => Some((name, None)),
            // A Bruno request may use a variable that only a script sets.
            None if file.bruno && !scripted => needs.iter().find(|name| !crate::vars::is_set(name, &vars)).map(|name| {
                (name, Some(format!(
                    "needs {{{{{name}}}}}, which nothing sets: set it with --var or in an environment"
                )))
            }),
            None => None,
        };
        if let Some((name, why)) = skip {
            tally.skipped += 1;
            on_result(&TestResult {
                index,
                name: shown_name(&case.name, &vars),
                outcome: Outcome::Skipped {
                    needs: name.to_string(),
                    why,
                },
                logs: Vec::new(),
                seen: None,
            })?;
            unavailable.extend(case.saves().cloned());
            continue;
        }

        let started = Instant::now();
        let ran = run_case(client, case, &vars, catcher.as_mut()).await;
        let ms = started.elapsed().as_millis() as u64;
        // Variables a script set are kept even when a check failed, as in
        // Bruno; `save` only counts when the test passed.
        vars.extend(ran.script_vars);
        if let Some(why) = ran.skipped {
            tally.skipped += 1;
            unavailable.extend(case.saves().cloned());
            on_result(&TestResult {
                index,
                name: shown_name(&case.name, &vars),
                outcome: Outcome::Skipped {
                    needs: String::new(),
                    why: Some(why),
                },
                logs: ran.logs,
                seen: None,
            })?;
            continue;
        }
        let failures = ran.failures;
        if failures.is_empty() {
            vars.extend(ran.saved);
        }

        let outcome = if failures.is_empty() {
            tally.passed += 1;
            Outcome::Passed { ms }
        } else {
            tally.failed += 1;
            unavailable.extend(case.saves().cloned());
            Outcome::Failed { ms, failures }
        };
        let failed = matches!(outcome, Outcome::Failed { .. });
        on_result(&TestResult {
            index,
            name: shown_name(&case.name, &vars),
            outcome,
            logs: ran.logs,
            seen: ran.seen.map(Box::new),
        })?;
        if bail && failed {
            return Ok((tally, true));
        }
    }
    Ok((tally, false))
}

/// A test's name with its variables filled in (a data file's rows tell
/// the iterations apart), or as written if one isn't set.
fn shown_name(name: &str, vars: &Vars) -> String {
    if name.contains("{{") {
        crate::vars::render(name, vars).unwrap_or_else(|_| name.to_string())
    } else {
        name.to_string()
    }
}

/// What running one test came to.
#[derive(Debug, Default)]
struct Ran {
    /// What went wrong; empty if it passed.
    failures: Vec<String>,
    /// Values its `save` and `save_from` picked out (kept if it passed).
    saved: Vars,
    /// Variables its scripts set (kept either way).
    script_vars: Vars,
    logs: Vec<String>,
    /// A script skipped it (`bru.runner.skipRequest()`).
    skipped: Option<String>,
    /// The request and response, if one came back.
    seen: Option<Seen>,
}

/// Runs one test: its pre-request scripts, the request, the checks, then
/// its post-response scripts and tests.
async fn run_case(
    client: &Client,
    case: &TestCase,
    vars: &Vars,
    mut catcher: Option<&mut catcher::Running>,
) -> Ran {
    let mut ran = Ran::default();
    let mut vars = vars.clone();
    let mut case = case.clone();
    if let Err(e) = pre_request(&mut case, &mut vars, &mut ran) {
        ran.failures.push(format!("{e:#}"));
        return ran;
    }
    if ran.skipped.is_some() {
        return ran;
    }
    let rendered = match case.render(&vars) {
        Ok(c) => c,
        Err(e) => {
            ran.failures.push(format!("{e:#}"));
            return ran;
        }
    };
    // Webhooks that arrived before this request cannot be the one it causes.
    if let Some(c) = catcher.as_deref_mut() {
        while c.requests.try_recv().is_ok() {}
    }
    let mut prepared = match prepare(&rendered) {
        Ok(p) => p,
        Err(e) => {
            ran.failures.push(format!("{e:#}"));
            return ran;
        }
    };
    if let Err(e) = crate::auth::before_send(client, rendered.auth.as_ref(), &mut prepared).await {
        ran.failures.push(format!("{e:#}"));
        return ran;
    }
    let sent = script_request_of(&prepared);
    let started = Instant::now();
    let response = match send_authed(client, rendered.auth.as_ref(), prepared).await {
        Ok(r) => r,
        // Could not get a response at all (DNS, refused, timeout...).
        Err(e) => {
            ran.failures.push(format!("{e:#}"));
            return ran;
        }
    };
    let ms = started.elapsed().as_millis() as u64;
    ran.failures = checks(&rendered, &response);
    let mut seen_webhook = None;
    if let Some(webhook) = &rendered.webhook {
        match catcher {
            Some(c) => {
                // Played from a cassette: the recorded webhook comes again.
                if let Some(hook) = crate::cassette::webhook_to_play() {
                    tokio::spawn(send_webhook(c.url(), hook));
                }
                let (failures, got) = wait_for_webhook(&mut c.requests, webhook).await;
                if let Some(got) = &got {
                    crate::cassette::saw_webhook(got);
                }
                ran.failures.extend(failures);
                seen_webhook = got;
            }
            None => ran
                .failures
                .push("webhook: no catcher is running".to_string()),
        }
    }
    ran.seen = Some(Seen {
        name: case.name.clone(),
        template: case.url.clone(),
        method: sent.method.clone(),
        url: sent.url.clone(),
        request_headers: sent.headers.clone(),
        request_body: sent.body.clone(),
        status: response.status,
        response_headers: header_pairs(&response.headers),
        response_body: response.body.clone(),
        webhook: seen_webhook,
        flow: crate::uml::Flow::default(),
    });
    post_response(&case, &sent, &response, ms, &mut vars, &mut ran);
    match save(&rendered, &response) {
        Ok(saved) => ran.saved = saved,
        Err(failure) => ran.failures.push(failure),
    }
    // For the diagrams (`hermetic uml`): the names of the variables this
    // test used and saved (never their values), and how it signed in.
    // `as_mut()` turns `&mut Option<Seen>` into `Option<&mut Seen>`, so
    // the Seen is changed where it is, not moved out.
    if let Some(seen) = ran.seen.as_mut() {
        use crate::auth::Auth;
        // Variables a script set are kept even when a check failed;
        // `save` only counts when the test passed (see run_file_inner).
        let mut saves: Vec<String> = ran.script_vars.keys().cloned().collect();
        if ran.failures.is_empty() {
            saves.extend(ran.saved.keys().cloned());
        }
        // The variables come from hash maps, which have no order.
        saves.sort();
        saves.dedup();
        seen.flow = crate::uml::Flow {
            uses: case.variables_used().into_iter().collect(),
            saves,
            auth: match &rendered.auth {
                Some(Auth::Digest { .. }) => Some("Digest".to_string()),
                Some(Auth::OAuth2(_)) => Some("OAuth 2".to_string()),
                Some(Auth::AwsV4(_)) => Some("AWS Signature".to_string()),
                None => None,
            },
            token: match &rendered.auth {
                Some(Auth::OAuth2(o)) => Some(crate::uml::TokenFetch {
                    url: o.access_token_url.clone(),
                    grant: if o.grant_type.is_empty() {
                        "client_credentials".to_string()
                    } else {
                        o.grant_type.clone()
                    },
                }),
                _ => None,
            },
        };
    }
    ran
}

/// Sends a recorded webhook to the catcher, as the app once did.
async fn send_webhook(catcher: String, hook: crate::cassette::Webhook) {
    let Ok(method) = Method::from_bytes(hook.method.as_bytes()) else {
        return;
    };
    let mut request = Client::new()
        .request(
            method,
            format!("{}{}", catcher.trim_end_matches('/'), hook.path),
        )
        .body(hook.body);
    for (k, v) in &hook.headers {
        if !matches!(
            k.to_ascii_lowercase().as_str(),
            "host" | "content-length" | "connection" | "transfer-encoding"
        ) {
            request = request.header(k, v);
        }
    }
    let _ = request.send().await;
}

/// The request as scripts see it before it's sent: placeholders not yet
/// filled in, as in Bruno.
fn script_request_of_case(case: &TestCase) -> ScriptRequest {
    let mut url = case.url.clone();
    if !case.query.is_empty() {
        let query: Vec<String> = case.query.iter().map(|(k, v)| format!("{k}={v}")).collect();
        url.push(if url.contains('?') { '&' } else { '?' });
        url.push_str(&query.join("&"));
    }
    let mut headers: Vec<(String, String)> = case
        .headers
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let body = match (&case.body, &case.json) {
        (Some(text), _) => Some(text.clone()),
        (None, Some(json)) => {
            if !headers
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            {
                headers.push(("Content-Type".into(), "application/json".into()));
            }
            Some(json.to_string())
        }
        _ => None,
    };
    ScriptRequest {
        method: case
            .method()
            .map(|m| m.to_string())
            .unwrap_or_else(|_| "GET".into()),
        url,
        headers,
        body,
    }
}

/// The request as it went out, for post-response scripts.
fn script_request_of(prepared: &Prepared) -> ScriptRequest {
    ScriptRequest {
        method: prepared.method.to_string(),
        url: prepared.url.to_string(),
        headers: header_pairs(&prepared.headers),
        body: prepared
            .body
            .as_deref()
            .map(|b| String::from_utf8_lossy(b).into_owned()),
    }
}

/// Takes a script's variables into `vars` (and `ran.script_vars`).
fn take_vars(out: &script::Output, vars: &mut Vars, ran: &mut Ran) {
    for (name, value) in &out.vars {
        if value.is_null() {
            vars.remove(name);
            ran.script_vars.remove(name);
        } else {
            vars.insert(name.clone(), value.clone());
            ran.script_vars.insert(name.clone(), value.clone());
        }
    }
}

/// Runs the pre-request scripts, which may set variables and change the
/// request before its placeholders are filled in.
fn pre_request(case: &mut TestCase, vars: &mut Vars, ran: &mut Ran) -> Result<()> {
    if case.scripts.pre.is_empty() {
        return Ok(());
    }
    let mut request = script_request_of_case(case);
    let original = request.clone();
    let scripts = case.scripts.pre.clone();
    for s in &scripts {
        let input = script::Input {
            phase: Phase::PreRequest,
            name: &case.name,
            request: &request,
            response: None,
            vars,
            env_name: None,
        };
        let out = script::run(s, &input, case.developer)?;
        take_vars(&out, vars, ran);
        ran.logs.extend(out.logs.iter().cloned());
        ran.failures.extend(test_failures(&out));
        if let Some(changed) = out.request {
            request = changed;
        }
        if out.skip {
            ran.skipped = Some("a script skipped it".into());
            return Ok(());
        }
    }
    if request != original {
        case.set_method(&request.method);
        if request.url != original.url {
            case.url = request.url;
            case.query.clear();
        }
        if request.headers != original.headers {
            case.headers = request.headers.into_iter().collect();
        }
        if request.body != original.body {
            case.body = request.body;
            case.json = None;
            case.form.clear();
        }
    }
    Ok(())
}

/// Runs the post-response scripts and the tests scripts; their `test()`s
/// that fail, and errors, become failures.
fn post_response(
    case: &TestCase,
    sent: &ScriptRequest,
    response: &Response,
    ms: u64,
    vars: &mut Vars,
    ran: &mut Ran,
) {
    if case.scripts.post.is_empty() && case.scripts.tests.is_empty() {
        return;
    }
    let seen = ScriptResponse {
        status: response.status,
        headers: header_pairs(&response.headers),
        body: response.body.clone(),
        ms,
    };
    let phases = case
        .scripts
        .post
        .iter()
        .map(|s| (Phase::PostResponse, s))
        .chain(case.scripts.tests.iter().map(|s| (Phase::Tests, s)));
    for (phase, s) in phases {
        let input = script::Input {
            phase,
            name: &case.name,
            request: sent,
            response: Some(&seen),
            vars,
            env_name: None,
        };
        match script::run(s, &input, case.developer) {
            Ok(out) => {
                take_vars(&out, vars, ran);
                ran.logs.extend(out.logs.iter().cloned());
                ran.failures.extend(test_failures(&out));
            }
            Err(e) => ran.failures.push(format!("{e:#}")),
        }
    }
}

fn test_failures(out: &script::Output) -> impl Iterator<Item = String> + '_ {
    out.tests.iter().filter(|t| !t.ok).map(|t| {
        format!(
            "test {:?}: {}",
            t.name,
            t.error.as_deref().unwrap_or("failed")
        )
    })
}

/// A GraphQL server answers 200 even when the query failed, with the
/// reasons under `errors`: so a `graphql` test fails on them, unless it
/// checks `errors` itself (a test of a failure).
fn graphql_errors(case: &TestCase, response: &Response) -> Option<String> {
    if !case.is_graphql {
        return None;
    }
    // A test that looks at `errors` is judging them itself: in a check
    // (`/errors/0/message`, or `/0/errors` for a subscription's first
    // result), and in the other formats an assertion, a saved value or
    // the request's own script.
    let pointer = |key: &str| {
        let key = key.strip_prefix('$').unwrap_or(key);
        let rest = match key.strip_prefix('[') {
            Some(index) => index.split_once(']').map_or(key, |(_, rest)| rest),
            None => match key.strip_prefix('/') {
                Some(first) if first.starts_with(|c: char| c.is_ascii_digit()) => {
                    first.find('/').map_or(key, |at| &first[at..])
                }
                _ => key,
            },
        };
        rest.starts_with("/errors") || rest.starts_with(".errors")
    };
    let own = |script: &&crate::script::Script| script.origin.is_empty();
    let checked = case.expect.json.keys().any(|key| pointer(key))
        || case.graphql.is_none()
            && (case.asserts.iter().any(|a| a.lhs.contains("errors"))
                || case.save_from.values().any(|from| {
                    matches!(from, crate::assert::Expr::Body(keys) if keys.iter().any(|k| k == "errors"))
                })
                || case
                    .scripts
                    .post
                    .iter()
                    .chain(&case.scripts.tests)
                    .filter(own)
                    .any(|script| script.code.contains("errors")));
    if checked {
        return None;
    }
    let body: Value = serde_json::from_str(&response.body).ok()?;
    // A subscription's body is a list of results: the first with errors.
    let errors = match &body {
        Value::Array(results) => results
            .iter()
            .find_map(|r| r.get("errors")?.as_array().filter(|e| !e.is_empty()))?,
        _ => body.get("errors")?.as_array()?,
    };
    let first = errors.first()?;
    let message = first["message"].as_str().unwrap_or("(no message)");
    Some(match errors.len() {
        1 => format!("graphql: the response has an error: {message}"),
        n => format!("graphql: the response has {n} errors; the first: {message}"),
    })
}

/// A gRPC call that ended with a status other than OK fails its test,
/// unless the test looks at the `grpc-status` header itself (a test of
/// a failure).
fn grpc_failure(case: &TestCase, response: &Response) -> Option<String> {
    case.grpc.as_ref()?;
    let why = crate::grpc::failure(&response.headers)?;
    const STATUS: &str = "grpc-status";
    let checked = case
        .expect
        .headers
        .keys()
        .any(|name| name.eq_ignore_ascii_case(STATUS))
        || case
            .asserts
            .iter()
            .any(|a| a.lhs.to_ascii_lowercase().contains(STATUS))
        || case
            .scripts
            .post
            .iter()
            .chain(&case.scripts.tests)
            .filter(|script| script.origin.is_empty())
            .any(|script| script.code.contains(STATUS));
    (!checked).then(|| format!("grpc: the call failed: {why}"))
}

/// Every check on a response: the `[test.expect]` ones, then Bruno's
/// assertions.
fn checks(case: &TestCase, response: &Response) -> Vec<String> {
    let mut failures = check(&case.expect, response);
    failures.extend(case.asserts.iter().filter_map(|a| a.check(response).err()));
    failures.extend(graphql_errors(case, response));
    failures.extend(grpc_failure(case, response));
    failures
}

/// Waits for the webhook a test expects, then checks it. Others that arrive
/// meanwhile are ignored, but named if it never comes: a wrong path or method
/// is the usual reason.
/// Waits for the webhook a test expects and checks it. Also hands back
/// the webhook that arrived, for `hermetic docs`.
async fn wait_for_webhook(
    requests: &mut mpsc::Receiver<Captured>,
    webhook: &Webhook,
) -> (Vec<String>, Option<SeenWebhook>) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs_f64(webhook.within);
    let mut ignored = Vec::new();
    loop {
        match tokio::time::timeout_at(deadline, requests.recv()).await {
            Ok(Some(got)) if webhook.matches(&got.method, got.uri.path()) => {
                // The signature covers the raw bytes, so check it before the
                // body is turned into text for the other checks.
                let signature_failure = webhook.signature.as_ref().and_then(|sig| {
                    let header = got
                        .headers
                        .get(sig.scheme.header())
                        .map(|v| v.to_str().unwrap_or(""));
                    sig.secret()
                        .map_err(|e| format!("{e:#}"))
                        .and_then(|secret| {
                            sig.scheme
                                .verify(&secret, &got.body, header, signature::now())
                        })
                        .err()
                });
                let response = Response {
                    status: 0, // not checked: Webhook::expect() has no status
                    headers: got.headers,
                    body: String::from_utf8_lossy(&got.body).into_owned(),
                };
                let mut failures = check(&webhook.expect(), &response);
                failures.extend(signature_failure.map(|e| format!("signature: {e}")));
                let seen = SeenWebhook {
                    method: got.method.to_string(),
                    path: got.uri.path().to_string(),
                    headers: header_pairs(&response.headers),
                    body: response.body,
                };
                let failures = failures
                    .into_iter()
                    .map(|failure| format!("webhook {failure}"))
                    .collect();
                return (failures, Some(seen));
            }
            Ok(Some(got)) => ignored.push(format!("{} {}", got.method, got.uri.path())),
            Ok(None) => return (vec!["webhook: the catcher stopped".to_string()], None),
            Err(_elapsed) => {
                let mut failure = format!(
                    "webhook: no {} arrived within {}s",
                    webhook.describe(),
                    webhook.within
                );
                if !ignored.is_empty() {
                    let more = ignored.len().saturating_sub(5);
                    ignored.truncate(5);
                    failure += &format!(" (ignored, did not match: {}", ignored.join(", "));
                    if more > 0 {
                        failure += &format!(" and {more} more");
                    }
                    failure.push(')');
                }
                return (vec![failure], None);
            }
        }
    }
}

/// Picks the values a test saves out of its response: `save` (JSON
/// Pointers into the body) and `save_from` (Bruno expressions).
fn save(case: &TestCase, response: &Response) -> Result<Vars, String> {
    let mut saved = Vars::new();
    if !case.save.is_empty() {
        let body: Value = serde_json::from_str(&response.body)
            .map_err(|e| format!("save: body is not valid JSON ({e})"))?;
        for (name, pointer) in &case.save {
            match crate::query::lookup(&body, pointer) {
                Ok(Some(value)) => saved.insert(name.clone(), value),
                Ok(None) => return Err(format!("save {name}: {pointer} not found in response")),
                Err(e) => return Err(format!("save {name}: {e:#}")),
            };
        }
    }
    for (name, expr) in &case.save_from {
        match expr.eval(response) {
            Some(value) => saved.insert(name.clone(), value),
            None => {
                return Err(format!(
                    "save {name}: {} not found in response",
                    describe(expr)
                ));
            }
        };
    }
    Ok(saved)
}

/// An expression in words, for messages.
fn describe(expr: &Expr) -> String {
    match expr {
        Expr::Status => "res.status".to_string(),
        Expr::Header(name) => format!("res.headers[{name:?}]"),
        Expr::Body(keys) if keys.is_empty() => "res.body".to_string(),
        Expr::Body(keys) => format!("res.body.{}", keys.join(".")),
    }
}

/// A request ready to go: exactly what will be sent.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub method: Method,
    pub url: Url,
    pub headers: HeaderMap,
    pub body: Option<Vec<u8>>,
    /// For a WebSocket test: what to do once connected. `body` is then
    /// the messages to send as a JSON list, for reports and cassettes.
    pub websocket: Option<crate::websocket::Plan>,
    /// For a gRPC test: the call to make. `url` then ends with the
    /// method, and `body` is the message (or a JSON list of them).
    pub grpc: Option<crate::grpc::Plan>,
}

/// Works out the request a test (with its placeholders filled in) sends:
/// method, URL with its query, headers, body, signature.
pub fn prepare(case: &TestCase) -> Result<Prepared> {
    let mut url = match &case.grpc {
        Some(method) => crate::grpc::call_url(&case.url, method)?,
        None => Url::parse(&case.url).with_context(|| format!("bad URL {:?}", case.url))?,
    };
    if !case.query.is_empty() {
        url.query_pairs_mut().extend_pairs(&case.query);
    }
    // Work out the exact bytes to send first: a signature has to cover them.
    let mut headers = match &case.replayed {
        Some(fixture) => fixture.replay_headers()?,
        None => HeaderMap::new(),
    };
    let body: Option<Vec<u8>> = match (&case.replayed, &case.body, &case.json) {
        (Some(fixture), _, _) => Some(fixture.body_bytes()?),
        (None, None, None) if !case.form.is_empty() => {
            headers.insert(
                CONTENT_TYPE,
                HeaderValue::from_static("application/x-www-form-urlencoded"),
            );
            let mut form = url::form_urlencoded::Serializer::new(String::new());
            form.extend_pairs(&case.form);
            Some(form.finish().into_bytes())
        }
        (None, Some(text), _) => Some(text.clone().into_bytes()),
        (None, None, Some(json)) => {
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            Some(serde_json::to_vec(json)?)
        }
        (None, None, None) => None,
    };
    // `insert` replaces a header of the same name (`append` would add a
    // second one): the test's headers win over recorded ones, and a fresh
    // signature over whatever was recorded.
    for (name, value) in &case.headers {
        headers.insert(HeaderName::try_from(name)?, HeaderValue::try_from(value)?);
    }
    if let Some((user, password)) = &case.basic_auth {
        use base64::Engine;
        let token = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"));
        headers.insert(
            reqwest::header::AUTHORIZATION,
            HeaderValue::try_from(format!("Basic {token}"))?,
        );
    }
    if let Some(sign) = &case.sign {
        let bytes = body.as_deref().unwrap_or_default();
        signature::sign_into(&mut headers, sign.scheme, &sign.secret()?, bytes)?;
    }
    let websocket = crate::websocket::is_websocket(url.as_str()).then(|| crate::websocket::Plan {
        send: case
            .send
            .iter()
            .map(crate::websocket::message_text)
            .collect(),
        receive: case.receive.unwrap_or(1),
        wait: Duration::from_millis(case.wait_ms.unwrap_or(5000)),
        // GraphQL over a WebSocket is a subscription.
        subscribe: case
            .is_graphql
            .then(|| String::from_utf8_lossy(body.as_deref().unwrap_or_default()).into_owned()),
    });
    // A gRPC call: its messages are `send`, or the body as one message.
    let grpc = case.grpc.as_ref().map(|method| {
        let messages = match &body {
            _ if !case.send.is_empty() => case
                .send
                .iter()
                .map(crate::websocket::message_text)
                .collect(),
            Some(body) => vec![String::from_utf8_lossy(body).into_owned()],
            None => vec!["{}".to_string()],
        };
        crate::grpc::Plan {
            method: method.clone(),
            proto: case.proto_file.clone(),
            includes: case.proto_paths.clone(),
            messages,
            receive: case.receive,
            wait: Duration::from_millis(case.wait_ms.unwrap_or(30_000)),
        }
    });
    let body = match &websocket {
        _ if grpc.is_some() => match &grpc {
            Some(plan) if plan.messages.len() > 1 => Some(serde_json::to_vec(&plan.messages)?),
            Some(plan) => plan.messages.first().map(|m| m.clone().into_bytes()),
            None => body,
        },
        Some(plan) if body.is_some() || plan.send.is_empty() => body,
        Some(plan) => Some(serde_json::to_vec(&plan.send)?),
        None if !case.send.is_empty() || case.receive.is_some() || case.wait_ms.is_some() => {
            anyhow::bail!(
                "`send`, `receive` and `wait_ms` are for a WebSocket or gRPC test: the URL must start ws:// or wss:// (or the test have `grpc`), not {}://",
                url.scheme()
            )
        }
        None => body,
    };
    Ok(Prepared {
        method: match grpc {
            Some(_) => Method::POST,
            None => case.method()?,
        },
        url,
        headers,
        body,
        websocket: websocket.filter(|_| grpc.is_none()),
        grpc,
    })
}

/// Sends the request, and with Digest auth answers the server's 401
/// challenge by sending it again, signed.
async fn send_authed(
    client: &Client,
    auth: Option<&crate::auth::Auth>,
    prepared: Prepared,
) -> Result<Response> {
    let Some(crate::auth::Auth::Digest { username, password }) = auth else {
        return send(client, prepared).await;
    };
    let retry = prepared.clone();
    let first = send(client, prepared).await?;
    let challenge = first
        .headers
        .get_all(reqwest::header::WWW_AUTHENTICATE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.trim_start().starts_with("Digest"))
        .map(str::to_string);
    let (401, Some(challenge)) = (first.status, challenge) else {
        return Ok(first);
    };
    let mut uri = retry.url.path().to_string();
    if let Some(q) = retry.url.query() {
        uri = format!("{uri}?{q}");
    }
    let Some(answer) = crate::auth::digest_answer(
        username,
        password,
        &challenge,
        retry.method.as_str(),
        &uri,
        &crate::auth::cnonce(),
    ) else {
        return Ok(first);
    };
    let mut retry = retry;
    retry.headers.insert(
        reqwest::header::AUTHORIZATION,
        HeaderValue::try_from(answer)?,
    );
    send(client, retry).await
}

/// Sends one test's request and collects the response.
#[cfg(test)]
async fn execute(client: &Client, case: &TestCase) -> Result<Response> {
    send(client, prepare(case)?).await
}

/// Sends a request, or plays its response from the cassette in use.
async fn send(client: &Client, prepared: Prepared) -> Result<Response> {
    crate::cassette::send(prepared, |p| send_direct(client, p)).await
}

async fn send_direct(client: &Client, prepared: Prepared) -> Result<Response> {
    if let Some(plan) = &prepared.grpc {
        return crate::grpc::call(&prepared.url, &prepared.headers, plan).await;
    }
    if let Some(plan) = &prepared.websocket {
        return crate::websocket::exchange(&prepared.url, &prepared.headers, plan).await;
    }
    let mut request = client
        .request(prepared.method, prepared.url)
        .headers(prepared.headers);
    if let Some(body) = prepared.body {
        request = request.body(body);
    }
    let response = request.send().await.context("request failed")?;
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let body = response
        .text()
        .await
        .context("could not read response body")?;
    Ok(Response {
        status,
        headers,
        body,
    })
}

/// One request sent on its own (the app's Send button): what went out,
/// what came back, and how it measured up against the test's checks.
#[derive(Debug, Serialize)]
pub struct Exchange {
    pub method: String,
    pub url: String,
    pub request_headers: Vec<(String, String)>,
    pub request_body: Option<String>,
    pub status: u16,
    /// Like "OK" or "Not Found" ("" for a status without a standard name).
    pub reason: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub ms: u64,
    /// The test's checks that failed; empty if they all passed.
    pub failures: Vec<String>,
    /// Values its `save` picked out of the response.
    pub saved: BTreeMap<String, Value>,
    /// Things worth knowing, like a webhook that was not waited for.
    pub notes: Vec<String>,
    /// What its scripts printed (console.log).
    pub logs: Vec<String>,
}

/// Sends one test's request with these variables and checks the response.
/// Err means there was no response at all (or the test can't be sent).
pub async fn send_one(client: &Client, case: &TestCase, vars: &Vars) -> Result<Exchange> {
    let mut ran = Ran::default();
    let mut vars = vars.clone();
    let mut scripted = case.clone();
    pre_request(&mut scripted, &mut vars, &mut ran)?;
    if let Some(why) = &ran.skipped {
        anyhow::bail!("not sent: {why}");
    }
    let case = scripted.render(&vars)?;
    let mut prepared = prepare(&case)?;
    crate::auth::before_send(client, case.auth.as_ref(), &mut prepared).await?;
    let sent = script_request_of(&prepared);
    let method = prepared.method.to_string();
    let url = prepared.url.to_string();
    let request_headers = header_pairs(&prepared.headers);
    let request_body = prepared
        .body
        .as_deref()
        .map(|b| String::from_utf8_lossy(b).into_owned());
    let started = Instant::now();
    let response = send_authed(client, case.auth.as_ref(), prepared).await?;
    let ms = started.elapsed().as_millis() as u64;

    let mut failures = std::mem::take(&mut ran.failures);
    failures.extend(checks(&case, &response));
    post_response(&scripted, &sent, &response, ms, &mut vars, &mut ran);
    failures.append(&mut ran.failures);
    let mut saved: BTreeMap<String, Value> = ran.script_vars.clone().into_iter().collect();
    match save(&case, &response) {
        Ok(more) => saved.extend(more),
        Err(failure) => failures.push(failure),
    }
    let mut notes = Vec::new();
    if let Some(webhook) = &case.webhook {
        notes.push(format!(
            "This test also waits for a {}: run the whole file to check it.",
            webhook.describe()
        ));
    }
    Ok(Exchange {
        method,
        url,
        request_headers,
        request_body,
        status: response.status,
        reason: reqwest::StatusCode::from_u16(response.status)
            .ok()
            .and_then(|s| s.canonical_reason())
            .unwrap_or_default()
            .to_string(),
        headers: header_pairs(&response.headers),
        body: response.body,
        ms,
        failures,
        saved,
        notes,
        logs: ran.logs,
    })
}

fn header_pairs(headers: &HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|(name, value)| {
            (
                name.to_string(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// A tiny HTTP server on localhost. `respond` gets the request path and
    /// returns a JSON body. Localhost works inside the Nix sandbox, so these
    /// tests stay hermetic.
    async fn serve(respond: fn(&str) -> String) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]);
                let path = request.split_whitespace().nth(1).unwrap_or("/");
                let body = respond(path);
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
                // Read until the client hangs up, so the reply is not cut off.
                while matches!(socket.read(&mut buf).await, Ok(n) if n > 0) {}
            }
        });
        format!("http://{addr}")
    }

    /// Answers with what it was sent: method, path, the Authorization
    /// header and the body.
    async fn serve_echo() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut data = Vec::new();
                let mut buf = [0u8; 4096];
                // Read the head, then as much body as Content-Length says.
                let (head, body) = loop {
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    data.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&data).into_owned();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let len = head
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if body.len() >= len || n == 0 {
                            break (head.to_string(), body.to_string());
                        }
                    } else if n == 0 {
                        break (text, String::new());
                    }
                };
                let mut words = head.split_whitespace();
                let method = words.next().unwrap_or_default();
                let path = words.next().unwrap_or_default();
                let auth = head
                    .lines()
                    .find_map(|l| {
                        l.split_once(':')
                            .filter(|(n, _)| n.eq_ignore_ascii_case("authorization"))
                            .map(|(_, v)| v.trim().to_string())
                    })
                    .unwrap_or_default();
                let reply_body = serde_json::json!({
                    "id": 7, "method": method, "path": path, "auth": auth, "body": body
                })
                .to_string();
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{reply_body}",
                    reply_body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
                while matches!(socket.read(&mut buf).await, Ok(n) if n > 0) {}
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn runs_a_bruno_collection() {
        let url = serve_echo().await;
        let dir = std::env::temp_dir().join(format!("hermetic-bruno-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let files = [
            ("bruno.json", r#"{ "version": "1", "name": "run", "type": "collection" }"#.to_string()),
            (".env", "TOKEN=s3cret\n".to_string()),
            ("collection.bru", "auth {\n  mode: bearer\n}\n\nauth:bearer {\n  token: {{process.env.TOKEN}}\n}\n".to_string()),
            ("environments/local.bru", format!("vars {{\n  host: {url}\n}}\n")),
            ("1 Create.bru", "meta {\n  name: Create\n  seq: 1\n}\n\npost {\n  url: {{host}}/users\n  body: json\n  auth: inherit\n}\n\nbody:json {\n  {\"n\": 1}\n}\n\nvars:post-response {\n  user_id: res.body.id\n}\n\nassert {\n  res.status: eq 200\n  res.body.method: eq POST\n  res.body.auth: eq \"Bearer s3cret\"\n  res.body.body: eq '{\"n\": 1}'\n}\n".to_string()),
            ("2 Get.bru", "meta {\n  name: Get\n  seq: 2\n}\n\nget {\n  url: {{host}}/users/:id?x=1\n  body: none\n  auth: none\n}\n\nparams:path {\n  id: {{user_id}}\n}\n\nassert {\n  res.body.path: eq /users/7?x=1\n  res.body.auth: isEmpty\n}\n".to_string()),
            ("3 Form.bru", "meta {\n  name: Form\n  seq: 3\n}\n\npost {\n  url: {{host}}/login\n  body: formUrlEncoded\n  auth: basic\n}\n\nauth:basic {\n  username: ada\n  password: {{process.env.TOKEN}}\n}\n\nbody:form-urlencoded {\n  a: 1\n  b: x y\n}\n\nassert {\n  res.body.body: eq a=1&b=x+y\n  res.body.auth: eq \"Basic YWRhOnMzY3JldA==\"\n}\n".to_string()),
            ("4 Wrong.bru", "meta {\n  name: Wrong\n  seq: 4\n}\n\nget {\n  url: {{host}}/x\n}\n\nassert {\n  res.status: eq 201\n}\n".to_string()),
        ];
        for (path, text) in &files {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let file = TestFile::load_any(&dir).unwrap();
        let overrides = file.overrides(Some("local"), &Vars::new()).unwrap();
        file.check_variables(&overrides).unwrap();
        let mut out = Vec::new();
        let tally = run_file(&Client::new(), &file, &overrides, &mut out)
            .await
            .unwrap();
        let out = String::from_utf8(out).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((tally.passed, tally.failed), (3, 1), "{out}");
        assert!(
            out.contains("res.status: expected eq 201, got 200"),
            "{out}"
        );
    }

    #[tokio::test]
    async fn scripts_run_around_the_request() {
        let url = serve_echo().await;
        // TOML: a pre-request script signs in and changes the request; a
        // post-response script tests the response and saves a value.
        let toml = r#"
[[test]]
name = "Create"
method = "POST"
url = "{{base}}/users"
json = { name = "ada" }
script.pre = """
bru.setVar("token", "t-" + 1);
req.setHeader("Authorization", "Bearer {{token}}");
const body = req.getBody(); body.team = "core"; req.setBody(body);
console.log("creating", body.name);
"""
script.post = """
test("sent the token", () => expect(res.body.auth).to.equal("Bearer t-1"));
test("sent the team", () => expect(JSON.parse(res.body.body).team).to.equal("core"));
test("fails", () => expect(res.status).to.equal(201));
bru.setVar("made", res.body.id);
"""

[[test]]
name = "Get"
url = "{{base}}/users/{{made}}"
expect.json = { "/path" = "/users/7" }
"#;
        let (tally, out) = run(toml, &url).await;
        assert_eq!((tally.passed, tally.failed), (1, 1), "{out}");
        assert!(
            out.contains("test \"fails\": expected 200 to equal 201"),
            "{out}"
        );
        assert!(out.contains("│ creating ada"), "{out}");

        // Bruno: the collection's and folder's scripts run around the
        // request's own, in Bruno's order.
        let dir =
            std::env::temp_dir().join(format!("hermetic-bruno-scripts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let files = [
            ("bruno.json", r#"{ "version": "1", "name": "s", "type": "collection" }"#.to_string()),
            ("collection.bru", "script:pre-request {\n  bru.setVar(\"order\", \"collection\");\n}\n\nscript:post-response {\n  bru.setVar(\"after\", bru.getVar(\"after\") + \",collection\");\n}\n".to_string()),
            ("environments/local.bru", format!("vars {{\n  host: {url}\n}}\n")),
            ("users/folder.bru", "meta {\n  name: users\n}\n\nscript:pre-request {\n  bru.setVar(\"order\", bru.getVar(\"order\") + \",folder\");\n}\n".to_string()),
            ("users/1 Make.bru", "meta {\n  name: Make\n  seq: 1\n}\n\npost {\n  url: {{host}}/make\n  body: json\n}\n\nbody:json {\n  {\"order\": \"{{order}}\"}\n}\n\nscript:pre-request {\n  bru.setVar(\"order\", bru.getVar(\"order\") + \",request\");\n}\n\nscript:post-response {\n  bru.setVar(\"after\", \"request\");\n}\n\nvars:post-response {\n  upper: res.body.method.toLowerCase()\n}\n\ntests {\n  test(\"order\", () => expect(JSON.parse(res.body.body).order).to.equal(\"collection,folder,request\"));\n}\n".to_string()),
            ("users/2 Check.bru", "meta {\n  name: Check\n  seq: 2\n}\n\nget {\n  url: {{host}}/{{after}}/{{upper}}\n}\n\nassert {\n  res.body.path: eq /request,collection/post\n}\n".to_string()),
        ];
        for (path, text) in &files {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let file = TestFile::load_any(&dir).unwrap();
        let overrides = file.overrides(Some("local"), &Vars::new()).unwrap();
        let mut out = Vec::new();
        let tally = run_file(&Client::new(), &file, &overrides, &mut out)
            .await
            .unwrap();
        let out = String::from_utf8(out).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((tally.passed, tally.failed), (2, 0), "{out}");
    }

    #[tokio::test]
    async fn oauth2_and_digest_auth() {
        use axum::Router;
        use axum::extract::State;
        use axum::http::HeaderMap as Headers;
        use axum::routing::{get, post};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        const CHALLENGE: &str = r#"Digest realm="test", qop="auth", nonce="abc123", opaque="xyz""#;
        let tokens = Arc::new(AtomicUsize::new(0));
        async fn token(State(n): State<Arc<AtomicUsize>>, body: String) -> (StatusCode, String) {
            n.fetch_add(1, Ordering::SeqCst);
            if body.contains("grant_type=client_credentials") && body.contains("client_secret=s3") {
                (
                    StatusCode::OK,
                    r#"{"access_token":"tok123","expires_in":3600}"#.into(),
                )
            } else {
                (
                    StatusCode::UNAUTHORIZED,
                    r#"{"error":"invalid_client"}"#.into(),
                )
            }
        }
        async fn me(headers: Headers) -> StatusCode {
            match headers.get("authorization").and_then(|v| v.to_str().ok()) {
                Some("Bearer tok123") => StatusCode::OK,
                _ => StatusCode::UNAUTHORIZED,
            }
        }
        async fn digest(headers: Headers) -> (StatusCode, [(&'static str, &'static str); 1]) {
            let sent = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            let cnonce = sent
                .split("cnonce=\"")
                .nth(1)
                .and_then(|c| c.split('"').next())
                .unwrap_or("");
            let want =
                crate::auth::digest_answer("ada", "pw", CHALLENGE, "GET", "/digest?x=1", cnonce);
            if !cnonce.is_empty() && want.as_deref() == Some(sent) {
                (StatusCode::OK, [("x-ok", "1")])
            } else {
                (StatusCode::UNAUTHORIZED, [("www-authenticate", CHALLENGE)])
            }
        }
        async fn aws(headers: Headers) -> StatusCode {
            let sent = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            let signed = sent.starts_with("AWS4-HMAC-SHA256 Credential=AKID/")
                && sent.contains("/eu-west-2/execute-api/aws4_request")
                && headers.contains_key("x-amz-date");
            if signed {
                StatusCode::OK
            } else {
                StatusCode::FORBIDDEN
            }
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new()
            .route("/token", post(token))
            .route("/me", get(me))
            .route("/aws", get(aws))
            .route("/digest", get(digest))
            .with_state(tokens.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let dir = std::env::temp_dir().join(format!("hermetic-auth-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let oauth = "auth {\n  mode: oauth2\n}\n\nauth:oauth2 {\n  grant_type: client_credentials\n  access_token_url: {{host}}/token\n  client_id: app\n  client_secret: {{secret}}\n}\n";
        let files = [
            ("bruno.json", r#"{ "version": "1", "name": "a", "type": "collection" }"#.to_string()),
            ("collection.bru", oauth.to_string()),
            ("1 Me.bru", "meta {\n  name: Me\n  seq: 1\n}\n\nget {\n  url: {{host}}/me\n  auth: inherit\n}\n\nassert {\n  res.status: eq 200\n}\n".to_string()),
            ("2 Again.bru", "meta {\n  name: Again\n  seq: 2\n}\n\nget {\n  url: {{host}}/me\n  auth: inherit\n}\n\nassert {\n  res.status: eq 200\n}\n".to_string()),
            ("3 Digest.bru", "meta {\n  name: Digest\n  seq: 3\n}\n\nget {\n  url: {{host}}/digest?x=1\n  auth: digest\n}\n\nauth:digest {\n  username: ada\n  password: pw\n}\n\nassert {\n  res.status: eq 200\n  res.headers.x-ok: eq \"1\"\n}\n".to_string()),
        ];
        for (path, text) in &files {
            std::fs::write(dir.join(path), text).unwrap_or_else(|_| {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(dir.join(path), text).unwrap();
            });
        }
        let file = TestFile::load_any(&dir).unwrap();
        assert!(file.notes.is_empty(), "{:?}", file.notes);
        let vars: Vars = [
            ("host".to_string(), Value::from(url.clone())),
            ("secret".to_string(), Value::from("s3")),
        ]
        .into();
        let mut out = Vec::new();
        let tally = run_file(&Client::new(), &file, &vars, &mut out)
            .await
            .unwrap();
        let out = String::from_utf8(out).unwrap();
        assert_eq!((tally.passed, tally.failed), (3, 0), "{out}");
        // The token was fetched once for both requests.
        assert_eq!(tokens.load(Ordering::SeqCst), 1);

        // The same in a Hermetic collection: the collection's [auth] for
        // the tests without their own.
        let toml = std::env::temp_dir().join(format!("hermetic-auth-toml-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&toml);
        std::fs::create_dir_all(&toml).unwrap();
        std::fs::write(
            toml.join("hermetic.toml"),
            "[auth.oauth2]\naccess_token_url = \"{{host}}/token\"\nclient_id = \"app\"\nclient_secret = \"{{secret}}\"\n",
        )
        .unwrap();
        std::fs::write(
            toml.join("auth.toml"),
            r#"
[[test]]
name = "Me"
url = "{{host}}/me"
expect.status = 200

[[test]]
name = "Digest"
url = "{{host}}/digest?x=1"
auth.digest = { username = "ada", password = "pw" }
expect.status = 200
expect.headers = { x-ok = "1" }

[[test]]
name = "AWS"
url = "{{host}}/aws"
expect.status = 200

[test.auth.aws]
access_key_id = "AKID"
secret_access_key = "{{secret}}"
service = "execute-api"
region = "eu-west-2"

[[test]]
name = "Bearer"
url = "{{host}}/me"
auth.bearer = "tok123"
expect.status = 200
"#,
        )
        .unwrap();
        let toml_file = TestFile::load_any(&toml).unwrap();
        let mut out = Vec::new();
        let tally = run_file(&Client::new(), &toml_file, &vars, &mut out)
            .await
            .unwrap();
        let out = String::from_utf8(out).unwrap();
        assert_eq!((tally.passed, tally.failed), (4, 0), "{out}");

        // And in a .http file: REST Client's Digest and AWS headers, and
        // JetBrains' OAuth 2 settings in an environment.
        let http = std::env::temp_dir().join(format!("hermetic-auth-http-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&http);
        std::fs::create_dir_all(&http).unwrap();
        std::fs::write(
            http.join("http-client.env.json"),
            format!(
                r#"{{"local": {{"host": "{url}", "secret": "s3", "Security": {{"Auth": {{"my-app": {{
                    "Type": "OAuth2", "Grant Type": "Client Credentials",
                    "Token URL": "{{{{host}}}}/token", "Client ID": "app",
                    "Client Secret": "{{{{secret}}}}", "Client Credentials": "in body"}}}}}}}}}}"#
            ),
        )
        .unwrap();
        std::fs::write(
            http.join("auth.http"),
            "# @assert res.status eq 200\nGET {{host}}/me\nAuthorization: Bearer {{$auth.token(\"my-app\")}}\n\n###\n# @assert res.status eq 200\n# @assert res.headers.x-ok eq \"1\"\nGET {{host}}/digest?x=1\nAuthorization: Digest ada pw\n\n###\n# @assert res.status eq 200\nGET {{host}}/aws\nAuthorization: AWS AKID {{secret}} region:eu-west-2 service:execute-api\n",
        )
        .unwrap();
        let http_file = TestFile::load_any(&http.join("auth.http")).unwrap();
        assert!(http_file.notes.is_empty(), "{:?}", http_file.notes);
        // Without an environment, it says which one has the settings.
        let err = http_file
            .check_variables(&Vars::new())
            .unwrap_err()
            .to_string();
        assert!(err.contains("--env local"), "{err}");
        let overrides = http_file.overrides(Some("local"), &Vars::new()).unwrap();
        http_file.check_variables(&overrides).unwrap();
        let mut out = Vec::new();
        let tally = run_file(&Client::new(), &http_file, &overrides, &mut out)
            .await
            .unwrap();
        let out = String::from_utf8(out).unwrap();
        assert_eq!((tally.passed, tally.failed), (3, 0), "{out}");
        std::fs::remove_dir_all(&toml).unwrap();
        std::fs::remove_dir_all(&http).unwrap();

        // A wrong secret fails with what the token URL said.
        let vars: Vars = [
            ("host".to_string(), Value::from(url)),
            ("secret".to_string(), Value::from("nope")),
        ]
        .into();
        let mut out = Vec::new();
        run_file(&Client::new(), &file, &vars, &mut out)
            .await
            .unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(
            out.contains("got 401: {\"error\":\"invalid_client\"}"),
            "{out}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn oauth2_sign_in_with_pkce_then_refresh() {
        use axum::Router;
        use axum::extract::{Query, State};
        use axum::http::HeaderMap as Headers;
        use axum::response::Redirect;
        use axum::routing::{get, post};
        use sha2::{Digest, Sha256};
        use std::collections::HashMap;
        use std::sync::{Arc, Mutex};

        #[derive(Default)]
        struct Server {
            challenge: String,
            sign_ins: usize,
            refreshes: usize,
        }
        type S = State<Arc<Mutex<Server>>>;
        async fn authorize(State(s): S, Query(q): Query<HashMap<String, String>>) -> Redirect {
            let mut s = s.lock().unwrap();
            s.sign_ins += 1;
            assert_eq!(q["response_type"], "code");
            assert_eq!(q["code_challenge_method"], "S256");
            s.challenge = q["code_challenge"].clone();
            Redirect::to(&format!(
                "{}?code=c0de&state={}",
                q["redirect_uri"], q["state"]
            ))
        }
        async fn token(State(s): S, body: String) -> (StatusCode, String) {
            let form: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes())
                .into_owned()
                .collect();
            let mut s = s.lock().unwrap();
            match form["grant_type"].as_str() {
                "authorization_code" => {
                    use base64::Engine;
                    let verifier = &form["code_verifier"];
                    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
                        .encode(Sha256::digest(verifier.as_bytes()));
                    if form["code"] == "c0de" && challenge == s.challenge {
                        // Runs out at once, so the next run refreshes.
                        return (
                            StatusCode::OK,
                            r#"{"access_token":"first","expires_in":1,"refresh_token":"r1"}"#
                                .into(),
                        );
                    }
                }
                "refresh_token" if form["refresh_token"] == "r1" => {
                    s.refreshes += 1;
                    return (
                        StatusCode::OK,
                        r#"{"access_token":"second","expires_in":3600}"#.into(),
                    );
                }
                _ => {}
            }
            (
                StatusCode::BAD_REQUEST,
                r#"{"error":"invalid_grant"}"#.into(),
            )
        }
        async fn me(headers: Headers) -> StatusCode {
            match headers.get("authorization").and_then(|v| v.to_str().ok()) {
                Some("Bearer first" | "Bearer second") => StatusCode::OK,
                _ => StatusCode::UNAUTHORIZED,
            }
        }
        let server = Arc::new(Mutex::new(Server::default()));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new()
            .route("/authorize", get(authorize))
            .route("/token", post(token))
            .route("/me", get(me))
            .with_state(server.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        // A free port for the callback.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();

        let dir = std::env::temp_dir().join(format!("hermetic-pkce-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        *crate::auth::TOKEN_FILE.lock().unwrap() = Some(dir.join("tokens.json"));
        // The "browser" follows the redirect back to Hermetic.
        *crate::auth::OPEN_BROWSER.lock().unwrap() = Some(|url| {
            let url = url.to_string();
            tokio::spawn(async move { reqwest::get(url).await.map(|_| ()).unwrap() });
            Ok(())
        });
        std::fs::write(
            dir.join("t.bru"),
            format!(
                "meta {{\n  name: Me\n  seq: 1\n}}\n\nget {{\n  url: {url}/me\n  auth: oauth2\n}}\n\nauth:oauth2 {{\n  grant_type: authorization_code\n  authorization_url: {url}/authorize\n  callback_url: http://127.0.0.1:{port}/callback\n  access_token_url: {url}/token\n  client_id: app\n  pkce: true\n}}\n\nassert {{\n  res.status: eq 200\n}}\n"
            ),
        )
        .unwrap();
        std::fs::write(
            dir.join("bruno.json"),
            r#"{ "version": "1", "name": "a", "type": "collection" }"#,
        )
        .unwrap();
        let file = TestFile::load_any(&dir).unwrap();
        let run = || async {
            let mut out = Vec::new();
            let tally = run_file(&Client::new(), &file, &Vars::new(), &mut out)
                .await
                .unwrap();
            let out = String::from_utf8(out).unwrap();
            assert_eq!((tally.passed, tally.failed), (1, 0), "{out}");
        };
        run().await;
        assert_eq!(server.lock().unwrap().sign_ins, 1);
        let saved = std::fs::read_to_string(dir.join("tokens.json")).unwrap();
        assert!(
            saved.contains("\"first\"") && saved.contains("\"r1\""),
            "{saved}"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join("tokens.json"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        // A later run: the token in memory is gone, the saved one has run
        // out, so it's refreshed without signing in again.
        crate::auth::forget_tokens();
        run().await;
        let s = server.lock().unwrap();
        assert_eq!((s.sign_ins, s.refreshes), (1, 1));
        drop(s);
        *crate::auth::OPEN_BROWSER.lock().unwrap() = None;
        *crate::auth::TOKEN_FILE.lock().unwrap() = None;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Answers with the path it was asked for, plus an id.
    fn echo_path(path: &str) -> String {
        format!(r#"{{"id":7,"path":"{path}"}}"#)
    }

    fn one_test(toml: &str) -> TestCase {
        TestFile::parse(toml).unwrap().tests.remove(0)
    }

    /// Runs a test file with `{{base}}` set to `base`; returns the tally and output.
    async fn run(toml: &str, base: &str) -> (Tally, String) {
        let file = TestFile::parse(toml).unwrap();
        let cli_vars = Vars::from([("base".to_string(), Value::from(base))]);
        file.check_variables(&cli_vars).unwrap();
        let mut out = Vec::new();
        let tally = run_file(&Client::new(), &file, &cli_vars, &mut out)
            .await
            .unwrap();
        (tally, String::from_utf8(out).unwrap())
    }

    #[tokio::test]
    async fn environments_pick_the_base_url_and_paths_join_it() {
        let url = serve(echo_path).await;
        let file = TestFile::parse(&format!(
            r#"
            [vars]
            base_url = "http://wrong.invalid"
            [env.local]
            base_url = "{url}/v1/"
            [[test]]
            name = "user"
            url = "/users/7"
            query = {{ fields = "name email", page = "{{{{page}}}}" }}
            [test.expect]
            json = {{ "/path" = "/v1/users/7?fields=name+email&page=2" }}
            "#
        ))
        .unwrap();
        let cli = Vars::from([("page".to_string(), Value::from(2))]);
        let overrides = file.overrides(Some("local"), &cli).unwrap();
        file.check_variables(&overrides).unwrap();
        let mut out = Vec::new();
        let tally = run_file(&Client::new(), &file, &overrides, &mut out)
            .await
            .unwrap();
        assert_eq!(tally.passed, 1, "{}", String::from_utf8_lossy(&out));

        let err = format!("{:#}", file.overrides(Some("prod"), &cli).unwrap_err());
        assert!(
            err.contains("no environment \"prod\" (this file has: local)"),
            "{err}"
        );
    }

    #[test]
    fn a_path_without_base_url_is_explained_before_running() {
        let file = TestFile::parse("[[test]]\nname = \"t\"\nurl = \"/health\"").unwrap();
        let err = format!("{:#}", file.check_variables(&Vars::new()).unwrap_err());
        assert!(err.contains("set base_url"), "{err}");
    }

    #[tokio::test]
    async fn send_one_shows_the_request_the_response_and_the_checks() {
        let url = serve(echo_path).await;
        let case = one_test(
            r#"
            [[test]]
            name = "create"
            method = "post"
            url = "/things"
            headers = { x-trace = "{{trace}}" }
            json = { n = 1 }
            save = { thing_id = "/id", missing = "/nope" }
            [test.expect]
            status = 201
            "#,
        );
        let vars = Vars::from([
            ("base_url".to_string(), Value::from(url.clone())),
            ("trace".to_string(), Value::from("t-1")),
        ]);
        let exchange = send_one(&Client::new(), &case, &vars).await.unwrap();
        assert_eq!(exchange.method, "POST");
        assert_eq!(exchange.url, format!("{url}/things"));
        assert!(
            exchange
                .request_headers
                .contains(&("x-trace".into(), "t-1".into()))
        );
        assert_eq!(exchange.request_body.as_deref(), Some(r#"{"n":1}"#));
        assert_eq!(exchange.status, 200);
        assert_eq!(
            exchange.failures,
            [
                "status: expected 201, got 200",
                "save missing: /nope not found in response"
            ]
        );
        assert!(exchange.body.contains("/things"));
    }

    #[tokio::test]
    async fn results_arrive_one_by_one_as_data() {
        let url = serve(|_| r#"{"id":7}"#.to_string()).await;
        let file = TestFile::parse(
            r#"
            [[test]]
            name = "ok"
            url = "{{base}}/a"
            save = { id = "/id" }
            [test.expect]
            status = 200

            [[test]]
            name = "wrong status"
            url = "{{base}}/b"
            save = { other = "/id" }
            [test.expect]
            status = 201

            [[test]]
            name = "needs other"
            url = "{{base}}/{{other}}"
            "#,
        )
        .unwrap();
        let cli_vars = Vars::from([("base".to_string(), Value::from(url))]);
        file.check_variables(&cli_vars).unwrap();
        let mut results = Vec::new();
        let tally = run_file_with(&Client::new(), &file, &cli_vars, |r| {
            results.push(r.clone());
            Ok(())
        })
        .await
        .unwrap();

        let shape: Vec<_> = results
            .iter()
            .map(|r| (r.index, r.name.as_str(), &r.outcome))
            .collect();
        assert!(matches!(shape[0], (0, "ok", Outcome::Passed { .. })));
        let Outcome::Failed { failures, .. } = &results[1].outcome else {
            panic!("{:?}", results[1])
        };
        assert_eq!((results[1].index, failures.len()), (1, 1), "{failures:?}");
        assert!(failures[0].contains("201"), "{failures:?}");
        assert_eq!(
            results[2].outcome,
            Outcome::Skipped {
                needs: "other".into(),
                why: None
            }
        );
        let json = serde_json::to_value(&results[2]).unwrap();
        assert_eq!(json["outcome"]["kind"], "skipped");
        assert_eq!(
            tally,
            Tally {
                passed: 1,
                failed: 1,
                skipped: 1
            }
        );
    }

    #[tokio::test]
    async fn passing_test_against_local_server() {
        let url = serve(|_| r#"{"id":7,"name":"alice"}"#.to_string()).await;
        let case = one_test(&format!(
            r#"
            [[test]]
            name = "get user"
            url = "{url}/users/7"
            [test.expect]
            status = 200
            headers = {{ content-type = "application/json" }}
            json = {{ "/id" = 7, "/name" = "alice" }}
            "#
        ));
        let response = execute(&Client::new(), &case).await.unwrap();
        assert_eq!(check(&case.expect, &response), Vec::<String>::new());
    }

    #[tokio::test]
    async fn failing_test_against_local_server() {
        let url = serve(|_| r#"{"id":7}"#.to_string()).await;
        let case = one_test(&format!(
            r#"
            [[test]]
            name = "create user"
            method = "POST"
            url = "{url}/users"
            json = {{ name = "bob" }}
            [test.expect]
            status = 201
            json = {{ "/id" = 8 }}
            "#
        ));
        let response = execute(&Client::new(), &case).await.unwrap();
        assert_eq!(
            check(&case.expect, &response),
            [
                "status: expected 201, got 200",
                "json /id: expected 8, got 7"
            ]
        );
    }

    #[tokio::test]
    async fn unreachable_server_is_an_error() {
        // Bind a port, then free it, so nothing is listening there.
        let addr = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap()
            .local_addr()
            .unwrap();
        let case = one_test(&format!("[[test]]\nname = \"x\"\nurl = \"http://{addr}\""));
        assert!(execute(&Client::new(), &case).await.is_err());
    }

    #[tokio::test]
    async fn saved_value_is_used_by_later_test() {
        let base = serve(echo_path).await;
        let (tally, output) = run(
            r#"
            [[test]]
            name = "create"
            method = "POST"
            url = "{{base}}/users"
            save = { user_id = "/id" }

            [[test]]
            name = "fetch"
            url = "{{base}}/users/{{user_id}}"
            expect.json = { "/path" = "/users/7", "/id" = "{{user_id}}" }
            "#,
            &base,
        )
        .await;
        assert_eq!(
            tally,
            Tally {
                passed: 2,
                failed: 0,
                skipped: 0
            },
            "{output}"
        );
    }

    /// WebSocket requests, GraphQL subscriptions and GraphQL's `errors`
    /// rule, in Bruno, OpenCollection and `.http` files.
    #[tokio::test]
    async fn websocket_and_graphql_in_every_format() {
        use axum::Router;
        use axum::routing::post;
        async fn graphql(body: String) -> &'static str {
            if body.contains("fail") {
                r#"{"errors":[{"message":"Not signed in"}]}"#
            } else {
                r#"{"data":{"ok":true}}"#
            }
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let http = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new().route("/graphql", post(graphql));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let vars: Vars = [
            ("ws", crate::websocket::tests::serve_echo().await),
            (
                "gql",
                crate::websocket::tests::serve_graphql("graphql-transport-ws").await,
            ),
            ("http", http),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), Value::from(v)))
        .collect();
        let root = std::env::temp_dir().join(format!("hermetic-ws-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |path: &str, text: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        async fn run_dir(dir: &std::path::Path, vars: &Vars) -> (Tally, String, Vec<String>) {
            let file = TestFile::load_any(dir).unwrap();
            let mut out = Vec::new();
            let tally = run_file(&Client::new(), &file, vars, &mut out)
                .await
                .unwrap();
            (tally, String::from_utf8(out).unwrap(), file.notes)
        }

        // Bruno: a `ws` request with two messages, a subscription, and
        // GraphQL requests whose response has errors.
        write(
            "bru/bruno.json",
            r#"{ "version": "1", "name": "w", "type": "collection" }"#,
        );
        write(
            "bru/1 Chat.bru",
            "meta {\n  name: Chat\n  type: ws\n  seq: 1\n}\n\nws {\n  url: {{ws}}/chat\n  body: ws\n  auth: none\n}\n\nheaders {\n  x-room: lobby\n}\n\nbody:ws {\n  name: message 1\n  type: json\n  content: '''\n    {\n      \"join\": \"{{room}}\"\n    }\n  '''\n}\n\nbody:ws {\n  name: message 2\n  type: text\n  content: '''\n    hello\n  '''\n}\n\nvars:pre-request {\n  room: lobby\n}\n\nassert {\n  res.status: eq 101\n  res.body[0].echo.join: eq lobby\n  res.body[1].echo: eq hello\n}\n",
        );
        write(
            "bru/2 Count.bru",
            "meta {\n  name: Count\n  type: graphql\n  seq: 2\n}\n\npost {\n  url: {{gql}}/graphql\n  body: graphql\n  auth: none\n  receive: 2\n}\n\nbody:graphql {\n  subscription($to: Int) { count(to: $to) }\n}\n\nbody:graphql:vars {\n  {\"to\": 3}\n}\n\nassert {\n  res.body[1].data.count: eq 2\n}\n",
        );
        let query = |seq: u8, name: &str, query: &str, assert: &str| {
            format!(
                "meta {{\n  name: {name}\n  type: graphql\n  seq: {seq}\n}}\n\npost {{\n  url: {{{{http}}}}/graphql\n  body: graphql\n  auth: none\n}}\n\nbody:graphql {{\n  {query}\n}}\n\nassert {{\n  {assert}\n}}\n"
            )
        };
        write(
            "bru/3 Fine.bru",
            &query(3, "Fine", "{ ok }", "res.body.data.ok: eq true"),
        );
        write(
            "bru/4 Errors.bru",
            &query(4, "Errors", "{ fail }", "res.status: eq 200"),
        );
        write(
            "bru/5 Meant.bru",
            &query(
                5,
                "Meant",
                "{ fail }",
                "res.body.errors[0].message: eq Not signed in",
            ),
        );
        let (tally, out, notes) = run_dir(&root.join("bru"), &vars).await;
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!((tally.passed, tally.failed), (4, 1), "{out}");
        assert!(
            out.contains("✗ Errors")
                && out.contains("graphql: the response has an error: Not signed in"),
            "{out}"
        );

        // OpenCollection YAML: the same WebSocket request.
        write(
            "yml/opencollection.yml",
            "opencollection: 1.0.0\ninfo:\n  name: w\n",
        );
        write(
            "yml/Chat.yml",
            "info:\n  name: Chat\n  type: websocket\n  seq: 1\n\nwebsocket:\n  url: \"{{ws}}\"\n  message:\n    - title: one\n      message:\n        type: text\n        data: hello\n    - title: two\n      message:\n        type: json\n        data: |-\n          {\n            \"n\": 1\n          }\n  auth: inherit\n\nruntime:\n  assertions:\n    - expression: res.body[0].echo\n      operator: eq\n      value: hello\n    - expression: res.body[1].echo.n\n      operator: eq\n      value: \"1\"\n\nsettings:\n  timeout: 0\n  keepAliveInterval: 0\n",
        );
        write(
            "yml/One.yml",
            "info:\n  name: One\n  type: websocket\n  seq: 2\n\nwebsocket:\n  url: \"{{ws}}\"\n  message:\n    type: text\n    data: only\n\nruntime:\n  assertions:\n    - expression: res.body[0].echo\n      operator: eq\n      value: only\n",
        );
        let (tally, out, notes) = run_dir(&root.join("yml"), &vars).await;
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!((tally.passed, tally.failed), (2, 0), "{out}");

        // A .http file: JetBrains' WEBSOCKET and GRAPHQL requests.
        write(
            "http/ws.http",
            "# @assert res.status eq 101\n# @assert res.body[0].echo eq hello\n# @assert res.body[1].echo.n eq 1\nWEBSOCKET {{ws}}/chat\n\nhello\n=== wait-for-server\n{\n  \"n\": 1\n}\n\n### Count\n# @receive 2\n# @assert res.body[1].data.count eq 2\nGRAPHQL {{gql}}\n\nsubscription($to: Int) { count(to: $to) }\n\n{\"to\": 3}\n\n### Errors\nGRAPHQL {{http}}/graphql\n\n{ fail }\n\n### Meant\n# @assert res.body.errors[0].message eq Not signed in\nPOST {{http}}/graphql\nX-Request-Type: GraphQL\n\n{ fail }\n",
        );
        let (tally, out, notes) = run_dir(&root.join("http/ws.http"), &vars).await;
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!((tally.passed, tally.failed), (3, 1), "{out}");
        assert!(
            out.contains("✗ Errors") && out.contains("graphql: the response has an error"),
            "{out}"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn grpc_in_every_format() {
        let vars: Vars = [(
            "grpc".to_string(),
            Value::from(crate::grpc::tests::serve().await),
        )]
        .into_iter()
        .collect();
        let root = std::env::temp_dir().join(format!("hermetic-grpc-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |path: &str, text: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        async fn run_at(path: &std::path::Path, vars: &Vars) -> (Tally, String, Vec<String>) {
            let file = TestFile::load_any(path).unwrap();
            let mut out = Vec::new();
            let tally = run_file(&Client::new(), &file, vars, &mut out)
                .await
                .unwrap();
            (tally, String::from_utf8(out).unwrap(), file.notes)
        }
        for dir in ["toml", "bru", "yml", "http"] {
            write(
                &format!("{dir}/protos/hello.proto"),
                crate::grpc::tests::PROTO,
            );
            write(
                &format!("{dir}/protos/names.proto"),
                crate::grpc::tests::NAMES,
            );
        }

        // A .toml file: one message, streams both ways, asking the server
        // what the service is, and a call that fails.
        write(
            "toml/grpc.toml",
            r#"
            [[test]]
            name = "hello"
            url = "{{grpc}}"
            grpc = "hello.Greeter/SayHello"
            proto = "protos/hello.proto"
            headers = { x-token = "t0k" }
            json = { name = "Ada", title = "DR" }
            expect.status = 200
            expect.json = { "/message" = "Hello Dr Ada", "/seenToken" = "t0k", "/count" = 0 }
            save = { greeting = "/message" }

            [[test]]
            name = "the server streams"
            url = "{{grpc}}"
            grpc = "hello.Greeter/LotsOfReplies"
            proto = "protos/hello.proto"
            json = { name = "{{greeting}}", times = 3 }
            expect.json = { "/0/message" = "Hello Hello Dr Ada", "/2/count" = 3 }

            [[test]]
            name = "the first two"
            url = "{{grpc}}"
            grpc = "hello.Greeter/LotsOfReplies"
            proto = "protos/hello.proto"
            json = { name = "Ada", times = 3 }
            receive = 2
            expect.json = { "/1/count" = 2 }
            expect.body_contains = "Hello Ada"

            [[test]]
            name = "the client streams"
            url = "{{grpc}}"
            grpc = "hello.Greeter/LotsOfGreetings"
            proto = "protos/hello.proto"
            send = [{ name = "Ada" }, { name = "Grace" }]
            expect.json = { "/message" = "Hello Ada and Grace", "/count" = 2 }

            [[test]]
            name = "no proto file"
            url = "{{grpc}}"
            grpc = "/hello.Greeter/SayHello"
            json = { name = "Ada" }
            expect.json = { "/message" = "Hello Ada" }

            [[test]]
            name = "a failed call"
            url = "{{grpc}}"
            grpc = "hello.Greeter/SayHello"
            proto = "protos/hello.proto"
            json = { name = "nobody" }

            [[test]]
            name = "a failed call, meant"
            url = "{{grpc}}"
            grpc = "hello.Greeter/SayHello"
            proto = "protos/hello.proto"
            json = { name = "nobody" }
            expect.headers = { grpc-status = "5" }

            [[test]]
            name = "a wrong message"
            url = "{{grpc}}"
            grpc = "hello.Greeter/SayHello"
            proto = "protos/hello.proto"
            json = { nme = "Ada" }
            "#,
        );
        let (tally, out, notes) = run_at(&root.join("toml/grpc.toml"), &vars).await;
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!((tally.passed, tally.failed), (6, 2), "{out}");
        assert!(
            out.contains("grpc: the call failed: NOT_FOUND (5): no such person: nobody"),
            "{out}"
        );
        assert!(
            out.contains("message 1 doesn't fit hello.HelloRequest"),
            "{out}"
        );

        // Bruno: metadata, two messages, the .proto file from the
        // collection's folder; and one that asks the server.
        write(
            "bru/bruno.json",
            r#"{ "version": "1", "name": "g", "type": "collection" }"#,
        );
        write(
            "bru/calls/1 Greetings.bru",
            "meta {\n  name: Greetings\n  type: grpc\n  seq: 1\n}\n\ngrpc {\n  url: {{grpc}}\n  method: /hello.Greeter/LotsOfGreetings\n  body: grpc\n  auth: none\n  methodType: client-streaming\n  protoPath: protos/hello.proto\n}\n\nmetadata {\n  x-token: {{token}}\n}\n\nbody:grpc {\n  name: message 1\n  content: '''\n    {\n      \"name\": \"{{who}}\"\n    }\n  '''\n}\n\nbody:grpc {\n  name: message 2\n  content: '''\n    {\"name\": \"Grace\"}\n  '''\n}\n\nvars:pre-request {\n  who: Ada\n  token: t0k\n}\n\nvars:post-response {\n  said: res.body.message\n}\n\nassert {\n  res.status: eq 200\n  res.body.message: eq Hello Ada and Grace\n  res.body.seenToken: eq t0k\n}\n\ntests {\n  test(\"two were greeted\", function () {\n    expect(res.getBody().count).to.equal(2);\n  });\n}\n",
        );
        write(
            "bru/calls/2 Asked.bru",
            "meta {\n  name: Asked\n  type: grpc\n  seq: 2\n}\n\ngrpc {\n  url: {{grpc}}\n  method: hello.Greeter/SayHello\n  body: grpc\n  auth: none\n}\n\nbody:grpc {\n  name: message 1\n  content: '''\n    {\"name\": \"{{said}}\"}\n  '''\n}\n\nassert {\n  res.body.message: eq Hello Hello Ada and Grace\n}\n",
        );
        write(
            "bru/calls/3 Nobody.bru",
            "meta {\n  name: Nobody\n  type: grpc\n  seq: 3\n}\n\ngrpc {\n  url: {{grpc}}\n  method: hello.Greeter/SayHello\n  body: grpc\n  auth: none\n}\n\nbody:grpc {\n  name: message 1\n  content: '''\n    {\"name\": \"nobody\"}\n  '''\n}\n",
        );
        let (tally, out, notes) = run_at(&root.join("bru"), &vars).await;
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!((tally.passed, tally.failed), (2, 1), "{out}");
        assert!(
            out.contains("✗ calls / Nobody") && out.contains("NOT_FOUND (5)"),
            "{out}"
        );

        // OpenCollection YAML.
        write(
            "yml/opencollection.yml",
            "opencollection: 1.0.0\ninfo:\n  name: g\n",
        );
        write(
            "yml/Replies.yml",
            "info:\n  name: Replies\n  type: grpc\n  seq: 1\n\ngrpc:\n  url: \"{{grpc}}\"\n  method: /hello.Greeter/LotsOfReplies\n  methodType: server-streaming\n  protoFilePath: protos/hello.proto\n  metadata:\n    - name: x-token\n      value: t0k\n  message:\n    - title: message 1\n      message: |-\n        {\n          \"name\": \"Ada\",\n          \"times\": 2\n        }\n\nruntime:\n  assertions:\n    - expression: res.body[1].count\n      operator: eq\n      value: \"2\"\n    - expression: res.body[0].seenToken\n      operator: eq\n      value: t0k\n",
        );
        let (tally, out, notes) = run_at(&root.join("yml"), &vars).await;
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!((tally.passed, tally.failed), (1, 0), "{out}");

        // A .http file: JetBrains' GRPC requests.
        write(
            "http/grpc.http",
            "# @proto protos/hello.proto\n# @assert res.body.message eq Hello Ada\n# @assert res.body.seenToken eq t0k\nGRPC {{grpc}}/hello.Greeter/SayHello\nx-token: t0k\n\n{\n  \"name\": \"Ada\"\n}\n\n### Many\n# @assert res.body.count eq 2\nGRPC {{grpc}}/hello.Greeter/LotsOfGreetings\n\n{\"name\": \"Ada\"}\n===\n{\"name\": \"Grace\"}\n\n### Nobody\nGRPC {{grpc}}/hello.Greeter/SayHello\n\n{\"name\": \"nobody\"}\n",
        );
        let (tally, out, notes) = run_at(&root.join("http/grpc.http"), &vars).await;
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!((tally.passed, tally.failed), (2, 1), "{out}");
        assert!(
            out.contains("✗ Nobody") && out.contains("NOT_FOUND (5)"),
            "{out}"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn graphql_subscription_in_a_file() {
        let base = crate::websocket::tests::serve_graphql("graphql-ws").await;
        let (tally, output) = run(
            r#"
            [[test]]
            name = "count"
            url = "{{base}}/graphql"
            graphql = "subscription($to: Int) { count(to: $to) }"
            variables = { to = 3 }
            receive = 3
            expect.status = 101
            expect.json = { "/0/data/count" = 1, "$[2].data.count" = 3 }
            save = { last = "/2/data/count" }

            [[test]]
            name = "an error fails it"
            url = "{{base}}/graphql"
            graphql = "subscription { fail }"

            [[test]]
            name = "unless it is what's checked"
            url = "{{base}}/graphql"
            graphql = "subscription { fail }"
            expect.json = { "/0/errors/0/message" = "Not signed in" }

            [[test]]
            name = "too few"
            url = "{{base}}/graphql"
            graphql = "subscription($to: Int) { count(to: $to) }"
            variables = { to = "{{last}}" }
            receive = 5
            "#,
            &base,
        )
        .await;
        assert_eq!((tally.passed, tally.failed), (2, 2), "{output}");
        assert!(
            output.contains("graphql: the response has an error: Not signed in"),
            "{output}"
        );
        assert!(output.contains("ended after 3 of 5 result(s)"), "{output}");
    }

    #[tokio::test]
    async fn websocket_test_in_a_file() {
        let base = crate::websocket::tests::serve_echo().await;
        let (tally, output) = run(
            r#"
            [vars]
            room = "lobby"

            [[test]]
            name = "chat"
            url = "{{base}}/chat"
            send = ["hello", { join = "{{room}}" }]
            receive = 2
            expect.status = 101
            expect.json = { "/0/echo" = "hello", "$[1].echo.join" = "lobby" }
            save = { joined = "/1/echo/join" }

            [[test]]
            name = "uses {{joined}}"
            url = "{{base}}"
            send = ["{{joined}}"]
            expect.body_contains = "lobby"

            [[test]]
            name = "closed early"
            url = "{{base}}"
            send = ["bye"]

            [[test]]
            name = "not a websocket"
            url = "http://127.0.0.1:1/"
            send = ["x"]
            "#,
            &base,
        )
        .await;
        assert_eq!(
            tally,
            Tally {
                passed: 2,
                failed: 2,
                skipped: 0
            },
            "{output}"
        );
        assert!(output.contains("closed after 0 of 1"), "{output}");
        assert!(output.contains("must start ws:// or wss://"), "{output}");
    }

    #[tokio::test]
    async fn graphql_errors_fail_the_test() {
        fn respond(path: &str) -> String {
            match path {
                "/bad" => r#"{"data":null,"errors":[{"message":"no field x"}]}"#.into(),
                _ => r#"{"data":{"users":[{"id":1}]}}"#.into(),
            }
        }
        let base = serve(respond).await;
        let (tally, output) = run(
            r#"
            [[test]]
            name = "works"
            url = "{{base}}/graphql"
            graphql = "{ users { id } }"
            expect.json = { "$.data.users[*].id" = [1] }

            [[test]]
            name = "errors"
            url = "{{base}}/bad"
            graphql = "{ x }"

            [[test]]
            name = "errors, as expected"
            url = "{{base}}/bad"
            graphql = "{ x }"
            expect.json = { "/errors/0/message" = "no field x" }
            "#,
            &base,
        )
        .await;
        assert_eq!(
            tally,
            Tally {
                passed: 2,
                failed: 1,
                skipped: 0
            },
            "{output}"
        );
        assert!(
            output.contains("graphql: the response has an error: no field x"),
            "{output}"
        );
    }

    #[tokio::test]
    async fn test_needing_a_value_from_a_failed_test_is_skipped() {
        let base = serve(echo_path).await;
        let (tally, output) = run(
            r#"
            [[test]]
            name = "create"
            url = "{{base}}/users"
            expect.status = 201
            save = { user_id = "/id" }

            [[test]]
            name = "fetch"
            url = "{{base}}/users/{{user_id}}"

            [[test]]
            name = "independent"
            url = "{{base}}/health"
            "#,
            &base,
        )
        .await;
        assert_eq!(
            tally,
            Tally {
                passed: 1,
                failed: 1,
                skipped: 1
            },
            "{output}"
        );
        assert!(
            output.contains("  - fetch (skipped: needs {{user_id}} from a test that did not pass)"),
            "{output}"
        );
    }

    #[tokio::test]
    async fn missing_save_value_fails_the_test() {
        let base = serve(echo_path).await;
        let (tally, output) = run(
            r#"
            [[test]]
            name = "create"
            url = "{{base}}/users"
            save = { token = "/token" }
            "#,
            &base,
        )
        .await;
        assert_eq!(tally.failed, 1, "{output}");
        assert!(
            output.contains("save token: /token not found in response"),
            "{output}"
        );
    }

    /// Writes files into a new temporary folder, for a run.
    fn temp_files(name: &str, files: &[(&str, String)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hermetic-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (path, text) in files {
            std::fs::write(dir.join(path), text).unwrap();
        }
        dir
    }

    #[tokio::test]
    async fn data_rows_and_bail() {
        let url = serve_echo().await;
        let dir = temp_files(
            "data",
            &[(
                "t.toml",
                r#"
[[test]]
name = "first"
url = "{{base}}/u/{{user}}"
expect.json = { "/path" = "/u/{{user}}" }

[[test]]
name = "only ada"
url = "{{base}}/only/{{user}}"
expect.json = { "/path" = "/only/ada" }

[[test]]
name = "after"
url = "{{base}}/after"
"#
                .to_string(),
            )],
        );
        let files = [dir.join("t.toml")];
        let data = vec![
            Vars::from([("user".to_string(), Value::from("ada"))]),
            Vars::from([("user".to_string(), Value::from("bob"))]),
        ];
        let options = |bail| RunOptions {
            vars: Vars::from([("base".to_string(), Value::from(url.clone()))]),
            data: data.clone(),
            bail,
            ..Default::default()
        };
        let run = run_files_seeing(&files, options(false)).await.unwrap();
        assert_eq!((run.tally.passed, run.tally.failed), (5, 1));
        assert_eq!(run.files.len(), 2);
        assert!(run.files[1].path.ends_with("(iteration 2)"));
        let run = run_files_seeing(&files, options(true)).await.unwrap();
        assert_eq!((run.tally.passed, run.tally.failed), (4, 1));
        // Three iterations over two rows: ada, bob, ada.
        let run = run_files_seeing(
            &files,
            RunOptions {
                iterations: 3,
                ..options(false)
            },
        )
        .await
        .unwrap();
        assert_eq!((run.tally.passed, run.tally.failed), (8, 1));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn cassettes_record_then_play_offline() {
        let app = fake_app().await;
        let file = pay_file(
            "payment.succeeded",
            r#"path = "/hooks/payments"
            within = 5
            json = { "/type" = "payment.succeeded" }"#,
        );
        let dir = temp_files("cassette", &[("pay.toml", file)]);
        let files = [dir.join("pay.toml")];
        let tape = dir.join("tapes/pay.json");
        let run_with = |base: String, record: bool| {
            let cassette = crate::cassette::Cassette::open(&tape, record).unwrap();
            let files = files.clone();
            async move {
                run_files_seeing(
                    &files,
                    RunOptions {
                        vars: Vars::from([("base".to_string(), Value::from(base))]),
                        cassette: Some(cassette),
                        ..Default::default()
                    },
                )
                .await
                .unwrap()
            }
        };
        // Recorded against the app...
        let run = run_with(app.clone(), false).await;
        assert_eq!((run.tally.passed, run.tally.failed), (2, 0));
        let text = std::fs::read_to_string(&tape).unwrap();
        assert!(text.contains("\"hermetic_cassette\": 1"), "{text}");
        assert!(text.contains("payment.succeeded"), "{text}");
        // ...then played with nothing there: the responses and the webhook
        // come from the cassette.
        let run = run_with("http://127.0.0.1:9".to_string(), false).await;
        assert_eq!(
            (run.tally.passed, run.tally.failed),
            (2, 0),
            "{:?}",
            run.files
        );
        // A request it doesn't have fails, saying so.
        std::fs::write(
            &files[0],
            "[[test]]\nname = \"new\"\nurl = \"{{base}}/new\"\n",
        )
        .unwrap();
        let run = run_with("http://127.0.0.1:9".to_string(), false).await;
        let Outcome::Failed { failures, .. } = &run.files[0].results[0].outcome else {
            panic!("{:?}", run.files)
        };
        assert!(
            failures[0].contains("isn't in the cassette"),
            "{failures:?}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn a_run_notes_what_the_diagrams_need() {
        use crate::uml;
        let app = fake_app().await;
        let file = pay_file(
            "payment.succeeded",
            r#"path = "/hooks/payments"
            within = 5"#,
        );
        let dir = temp_files("uml", &[("pay.toml", file)]);
        let files = [dir.join("pay.toml")];
        let tape = dir.join("tapes/pay.json");
        let run_with = |record: bool| {
            let cassette = crate::cassette::Cassette::open(&tape, record).unwrap();
            let (files, app) = (files.clone(), app.clone());
            async move {
                run_files_seeing(
                    &files,
                    RunOptions {
                        vars: Vars::from([("base".to_string(), Value::from(app))]),
                        cassette: Some(cassette),
                        ..Default::default()
                    },
                )
                .await
                .unwrap()
            }
        };
        let run = run_with(true).await;
        assert_eq!((run.tally.passed, run.tally.failed), (2, 0));
        // The names of the variables a test saved and used, not their values.
        let seen = run.seen();
        assert_eq!(seen[0].flow.saves, ["payment"]);
        assert!(seen[0].flow.uses.contains(&"catcher".to_string()));
        assert!(seen[1].flow.saves.is_empty());
        assert!(seen[1].flow.uses.contains(&"payment".to_string()));
        assert_eq!(seen[0].flow.auth, None);

        let text = |run: &Run| {
            let d = uml::build("Pay", Some(run), &[]);
            format!(
                "{}{}{}",
                uml::mermaid::sequence(&d),
                uml::mermaid::classes(&d),
                uml::plantuml::components(&d)
            )
        };
        let drawn = text(&run);
        for line in [
            "p1->>p2: POST /pay",
            "p2-->>p1: 201 Created",
            // The app calling back, then the saved value going on.
            "p2->>p3: POST /hooks/payments",
            "Note over p1: saves payment",
            "Note over p1: uses payment (saved by pay)",
            "p1->>p2: GET /pay/{payment}",
            "    class PaymentWebhook {",
            "s0 ..> catcher : POST /hooks/payments",
        ] {
            assert!(drawn.contains(line), "no {line:?} in\n{drawn}");
        }
        // Played from the cassette, with nothing sent: the same diagrams.
        let played = run_with(false).await;
        assert_eq!((played.tally.passed, played.tally.failed), (2, 0));
        assert_eq!(text(&played), drawn);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // --- Waiting for webhooks ---------------------------------------------

    /// A fake app. POST /pay answers 201 {"id":42} and sends every webhook in
    /// the request's `send` list ({url, body}): before answering, or with
    /// `later_ms`, that long after, like a real payment provider.
    async fn fake_app() -> String {
        use axum::{Json, Router, routing::post};

        async fn pay(Json(req): Json<Value>) -> (StatusCode, Json<Value>) {
            let hooks: Vec<(String, Value)> = req["send"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|h| (h["url"].as_str().unwrap().to_string(), h["body"].clone()))
                .collect();
            let send = async move {
                let client = Client::new();
                for (url, body) in hooks {
                    client.post(url).json(&body).send().await.unwrap();
                }
            };
            match req["later_ms"].as_u64() {
                Some(ms) => {
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(ms)).await;
                        send.await;
                    });
                }
                None => send.await,
            }
            (StatusCode::CREATED, Json(serde_json::json!({ "id": 42 })))
        }

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = Router::new().route("/pay", post(pay));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}")
    }

    /// One test that calls /pay, asking for a noise webhook and then a
    /// payment one, both 100 ms after answering. `webhook` is the body of its
    /// [test.webhook] table.
    fn pay_file(payment_type: &str, webhook: &str) -> String {
        format!(
            r#"
            [[test]]
            name = "pay"
            method = "POST"
            url = "{{{{base}}}}/pay"
            save = {{ payment = "/id" }}
            [test.expect]
            status = 201
            [test.json]
            later_ms = 100
            [[test.json.send]]
            url = "{{{{catcher}}}}/hooks/other"
            body = {{ type = "noise" }}
            [[test.json.send]]
            url = "{{{{catcher}}}}/hooks/payments"
            body = {{ type = "{payment_type}", id = 42 }}
            [test.webhook]
            {webhook}

            [[test]]
            name = "uses the saved id"
            url = "{{{{base}}}}/pay/{{{{payment}}}}"
            "#
        )
    }

    #[tokio::test]
    async fn waits_for_the_matching_webhook() {
        let app = fake_app().await;
        let file = pay_file(
            "payment.succeeded",
            r#"method = "post"
            path = "/hooks/payments"
            within = 5
            headers = { content-type = "application/json" }
            json = { "/type" = "payment.succeeded", "/id" = 42 }"#,
        );
        let (tally, output) = run(&file, &app).await;
        assert!(output.contains("✓ pay"), "{output}");
        // The second test ran rather than being skipped, so the save worked.
        assert_eq!(
            tally,
            Tally {
                passed: 2,
                failed: 0,
                skipped: 0
            },
            "{output}"
        );
    }

    #[tokio::test]
    async fn checks_the_webhook_content() {
        let app = fake_app().await;
        let file = pay_file(
            "payment.failed",
            r#"path = "/hooks/payments"
            json = { "/type" = "payment.succeeded" }"#,
        );
        let (tally, output) = run(&file, &app).await;
        assert!(
            output.contains(
                r#"webhook json /type: expected "payment.succeeded", got "payment.failed""#
            ),
            "{output}"
        );
        // Its save is not used, so the test after it is skipped.
        assert_eq!(
            tally,
            Tally {
                passed: 0,
                failed: 1,
                skipped: 1
            },
            "{output}"
        );
    }

    #[tokio::test]
    async fn names_the_webhooks_it_ignored_when_none_match() {
        let app = fake_app().await;
        let file = pay_file(
            "payment.succeeded",
            r#"method = "POST"
            path = "/hooks/refunds"
            within = 0.5"#,
        );
        let started = Instant::now();
        let (_, output) = run(&file, &app).await;
        assert!(
            output.contains(
                "webhook: no POST /hooks/refunds arrived within 0.5s \
                 (ignored, did not match: POST /hooks/other, POST /hooks/payments)"
            ),
            "{output}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "waited too long"
        );
    }

    #[tokio::test]
    async fn an_earlier_webhook_does_not_count() {
        let app = fake_app().await;
        // The first test makes the app send a webhook (before it answers);
        // the second sends nothing, so must not see that one.
        let file = r#"
            [[test]]
            name = "first"
            method = "POST"
            url = "{{base}}/pay"
            json = { send = [{ url = "{{catcher}}/hooks/payments", body = {} }] }

            [[test]]
            name = "second"
            method = "POST"
            url = "{{base}}/pay"
            json = {}
            [test.webhook]
            within = 0.3
        "#;
        let (tally, output) = run(file, &app).await;
        assert_eq!(
            tally,
            Tally {
                passed: 1,
                failed: 1,
                skipped: 0
            },
            "{output}"
        );
        assert!(
            output.contains("webhook: no webhook arrived within 0.3s"),
            "{output}"
        );
    }

    // --- Replaying recorded webhooks --------------------------------------

    #[tokio::test]
    async fn replay_sample_passes_offline() {
        // Sends the recorded fixture to the file's own catcher, then checks
        // that what arrived matches the recording (plus the added header).
        let file = TestFile::load(std::path::Path::new("samples/replay.toml")).unwrap();
        let mut out = Vec::new();
        let tally = run_file(&Client::new(), &file, &Vars::new(), &mut out)
            .await
            .unwrap();
        let output = String::from_utf8(out).unwrap();
        assert_eq!(
            tally,
            Tally {
                passed: 1,
                failed: 0,
                skipped: 0
            },
            "{output}"
        );
    }

    #[tokio::test]
    async fn test_headers_replace_recorded_ones() {
        let dir = crate::fixture::tests::temp_dir();
        std::fs::write(
            dir.join("hook.toml"),
            "method = \"POST\"\npath = \"/\"\nbody = \"{}\"\n\
             [headers]\nx-signature = \"old\"\nhost = \"elsewhere:1\"",
        )
        .unwrap();
        let text = r#"
            [[test]]
            name = "re-signed"
            replay = "hook.toml"
            url = "{{catcher}}/in"
            headers = { x-signature = "new" }
            [test.webhook]
            headers = { x-signature = "new" }
        "#;
        let file = TestFile::parse_in(text, &dir).unwrap();
        let mut out = Vec::new();
        let tally = run_file(&Client::new(), &file, &Vars::new(), &mut out)
            .await
            .unwrap();
        let output = String::from_utf8(out).unwrap();
        // Had both been sent, the check would see the first ("old") and fail.
        assert_eq!(tally.passed, 1, "{output}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    // --- Signatures -------------------------------------------------------

    #[tokio::test]
    async fn signatures_sample_passes_offline() {
        let file = TestFile::load(std::path::Path::new("samples/signatures.toml")).unwrap();
        file.check_variables(&Vars::new()).unwrap();
        let mut out = Vec::new();
        let tally = run_file(&Client::new(), &file, &Vars::new(), &mut out)
            .await
            .unwrap();
        let output = String::from_utf8(out).unwrap();
        assert_eq!(
            tally,
            Tally {
                passed: 2,
                failed: 0,
                skipped: 0
            },
            "{output}"
        );
    }

    /// Sends a signed (or unsigned) request to the catcher and checks its
    /// signature; returns the output.
    async fn sign_then_verify(sign: &str, verify: &str) -> String {
        let text = format!(
            r#"
            [[test]]
            name = "t"
            method = "POST"
            url = "{{{{catcher}}}}/hook"
            body = "{{\"a\":1}}"
            {sign}
            [test.webhook]
            signature = {verify}
            "#
        );
        let (_, output) = run(&text, "http://unused").await;
        output
    }

    #[tokio::test]
    async fn wrong_secret_fails_with_a_clear_message() {
        let output = sign_then_verify(
            r#"sign = { scheme = "stripe", secret = "right" }"#,
            r#"{ scheme = "stripe", secret = "wrong" }"#,
        )
        .await;
        assert!(
            output.contains(
                "webhook signature: stripe-signature does not match the body signed with this secret"
            ),
            "{output}"
        );
    }

    #[tokio::test]
    async fn unsigned_webhook_fails() {
        let output = sign_then_verify("", r#"{ scheme = "github", secret = "s" }"#).await;
        assert!(
            output.contains("webhook signature: no x-hub-signature-256 header"),
            "{output}"
        );
    }

    #[tokio::test]
    async fn shopify_round_trip_passes() {
        let output = sign_then_verify(
            r#"sign = { scheme = "shopify", secret = "s" }"#,
            r#"{ scheme = "shopify", secret = "s" }"#,
        )
        .await;
        assert!(output.contains("✓ t"), "{output}");
    }

    #[test]
    fn unset_secret_env_fails_before_running() {
        let file = TestFile::parse(
            r#"[[test]]
            name = "t"
            url = "http://x"
            sign = { scheme = "github", secret_env = "HERMETIC_SURELY_UNSET" }"#,
        )
        .unwrap();
        let err = format!("{:#}", file.check_variables(&Vars::new()).unwrap_err());
        assert!(err.contains("HERMETIC_SURELY_UNSET is not set"), "{err}");
    }
}
