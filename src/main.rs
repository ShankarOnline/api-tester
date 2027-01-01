use std::io::{self, Write};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand};
use reqwest::Method;
use reqwest::header::{HeaderName, HeaderValue};

use hermetic::{catcher, contract, fixture, import, openapi, report, runner, signature, vars};

/// A hermetic API testing tool.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Send one HTTP request and print the response.
    Send(SendArgs),
    /// Run the tests in one or more test files.
    Test(TestArgs),
    /// Print every request sent to a local server (catch your app's webhooks).
    Catch(CatchArgs),
    /// Send recorded webhooks (from `catch --record`) to a URL again.
    Replay(ReplayArgs),
    /// Run tests and write API docs (OpenAPI 3.1) from what they sent and
    /// got back. Hand edits to the file are kept on the next run.
    Docs(DocsArgs),
    /// Turn a Postman collection or an OpenAPI 3 description into a Bruno
    /// collection (a folder of .bru files) that Hermetic and Bruno open.
    Import(ImportArgs),
}

#[derive(Args)]
struct ImportArgs {
    /// A Postman collection (v2.0 or v2.1) or an OpenAPI 3 file (JSON or
    /// YAML), and any Postman environment files to bring with it.
    #[arg(required = true)]
    files: Vec<PathBuf>,

    /// The folder to make the collection in (new, or empty). Postman
    /// environments given on their own are added to the collection here.
    #[arg(long, value_name = "DIR")]
    to: PathBuf,
}

#[derive(Args)]
struct DocsArgs {
    #[command(flatten)]
    run: TestArgs,

    /// Where to write the OpenAPI document (.yaml, or .json).
    #[arg(short, long, default_value = "openapi.yaml", value_name = "FILE")]
    out: PathBuf,

    /// Also write one HTML page that shows the docs (with Redoc).
    #[arg(long, value_name = "FILE")]
    html: Option<PathBuf>,

    /// The API's name (info.title); the collection's folder name if not given.
    #[arg(long)]
    title: Option<String>,
}

#[derive(Args)]
struct ReplayArgs {
    /// Fixture files to send, in order.
    #[arg(required = true)]
    fixtures: Vec<PathBuf>,

    /// Where to send them, like http://localhost:3000/webhooks/stripe.
    #[arg(long, value_name = "URL")]
    to: String,

    /// Sign each one again with this scheme (replacing the recorded
    /// signature), so a handler that checks signatures accepts it.
    #[arg(long, value_enum, requires = "secret_env")]
    sign: Option<signature::Scheme>,

    /// Environment variable holding the signing secret. (Not the secret
    /// itself: command lines can be seen by other users and end up in
    /// shell history.)
    #[arg(long, value_name = "VAR", requires = "sign")]
    secret_env: Option<String>,

    /// Give up on each request after this many seconds.
    #[arg(long, default_value_t = 30)]
    timeout: u64,
}

#[derive(Args)]
struct CatchArgs {
    /// Port to listen on (0 picks a free one).
    #[arg(short, long, default_value_t = 7878)]
    port: u16,

    /// Address to listen on. Use 0.0.0.0 to accept requests from other
    /// machines or from containers.
    #[arg(long, default_value = "127.0.0.1")]
    host: IpAddr,

    /// Status code to answer every request with.
    #[arg(long, default_value_t = 200, value_parser = clap::value_parser!(u16).range(100..=599))]
    status: u16,

    /// Also save every request in this folder, one fixture file each.
    #[arg(long, value_name = "DIR")]
    record: Option<PathBuf>,
}

#[derive(Args)]
struct TestArgs {
    /// Test files (.toml), REST Client files (.http, .rest), Bruno requests
    /// (.bru, .yml), or folders of a Bruno collection to run.
    #[arg(required = true)]
    files: Vec<PathBuf>,

    /// Run in this environment: its [env.NAME] table (in a Bruno
    /// collection, environments/NAME.bru; for .http files, the environment
    /// in http-client.env.json or VS Code's settings) replaces values in
    /// [vars] (base_url, for one).
    #[arg(long, value_name = "NAME")]
    env: Option<String>,

    /// Set a variable, overriding [vars] and the environment. Repeat for more.
    #[arg(long = "var", value_name = "NAME=VALUE", value_parser = vars::parse_cli_var)]
    vars: Vec<(String, serde_json::Value)>,

    /// Give up on each request after this many seconds.
    #[arg(long, default_value_t = 30)]
    timeout: u64,

    /// Developer Mode: let scripts run external commands (a script whose
    /// first line is #!, like #!python3). Scripts otherwise run sandboxed,
    /// with no files, network or processes. Use it only for collections you
    /// trust.
    #[arg(long)]
    dev: bool,

    /// Write an HTML report of the run: one page, with the request and
    /// response of each failed test (secret headers left out).
    #[arg(long, value_name = "FILE")]
    report: Option<PathBuf>,

    /// Write the results as JUnit XML, for CI systems to show.
    #[arg(long, value_name = "FILE")]
    junit: Option<PathBuf>,

    /// Check every response against this OpenAPI description (3.0 or
    /// 3.1): its path, method and status must be documented, and a JSON
    /// body must fit the schema. A response that doesn't fails its test.
    #[arg(long, value_name = "OPENAPI")]
    contract: Option<PathBuf>,
}

#[derive(Args)]
struct SendArgs {
    /// URL to send the request to.
    url: String,

    /// HTTP method (GET, POST, PUT, ...).
    #[arg(short = 'X', long, default_value = "GET")]
    method: Method,

    /// Request header as "Name: value". Repeat for more headers.
    #[arg(short = 'H', long = "header", value_name = "HEADER", value_parser = parse_header)]
    headers: Vec<(HeaderName, HeaderValue)>,

    /// Request body.
    #[arg(short = 'd', long)]
    data: Option<String>,

    /// Give up after this many seconds.
    #[arg(long, default_value_t = 30)]
    timeout: u64,
}

#[tokio::main]
async fn main() -> Result<ExitCode> {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Send(args) => send(args).await.map(|()| ExitCode::SUCCESS),
        // Exit code 1 when any test fails, so scripts and CI can tell.
        Command::Test(args) => test(args).await,
        Command::Catch(args) => catch(args).await.map(|()| ExitCode::SUCCESS),
        Command::Docs(args) => docs(args).await,
        Command::Import(args) => import_files(args).map(|()| ExitCode::SUCCESS),
        Command::Replay(args) => replay(args).await,
    };
    match result {
        // The reader went away (e.g. `| head`): not an error for us.
        Err(e) if is_broken_pipe(&e) => Ok(ExitCode::SUCCESS),
        other => other,
    }
}

fn is_broken_pipe(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<io::Error>()
        .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
}

/// `hermetic test`: runs the tests, prints the results and writes any
/// reports asked for.
async fn test(args: TestArgs) -> Result<ExitCode> {
    let run = run_tests(args).await?;
    Ok(if run.tally.failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Runs the tests `args` name and writes the reports it asks for.
async fn run_tests(args: TestArgs) -> Result<runner::Run> {
    let contract = args
        .contract
        .as_deref()
        .map(contract::Contract::load)
        .transpose()?;
    let run = runner::run_files_seeing(
        &args.files,
        args.env.as_deref(),
        &args.vars.into_iter().collect(),
        Duration::from_secs(args.timeout),
        args.dev,
        contract.as_ref(),
    )
    .await?;
    let mut out = io::stdout();
    if let Some(path) = &args.report {
        std::fs::write(path, report::html(&run))
            .with_context(|| format!("could not write {}", path.display()))?;
        writeln!(out, "Report: {}", path.display())?;
    }
    if let Some(path) = &args.junit {
        std::fs::write(path, report::junit(&run))
            .with_context(|| format!("could not write {}", path.display()))?;
        writeln!(out, "JUnit XML: {}", path.display())?;
    }
    Ok(run)
}

/// `hermetic import`: makes a Bruno collection from other tools' files.
fn import_files(args: ImportArgs) -> Result<()> {
    let mut collection: Option<import::Collection> = None;
    let mut envs = Vec::new();
    for path in &args.files {
        let (kind, doc) = import::read(path)?;
        let made = match kind {
            import::Kind::PostmanEnvironment => {
                envs.push(import::postman_environment(&doc));
                continue;
            }
            import::Kind::PostmanCollection => import::postman(&doc),
            import::Kind::OpenApi => import::openapi(&doc),
        };
        if collection.is_some() {
            anyhow::bail!("give one collection or OpenAPI file at a time (and any environments)");
        }
        collection = Some(made);
    }
    let Some(mut collection) = collection else {
        // Only environments: they join the collection already there.
        let n = import::write_envs(&envs, &args.to)?;
        writeln!(
            io::stdout(),
            "Added {n} environments to {}",
            args.to.display()
        )?;
        return Ok(());
    };
    collection.envs.extend(envs);
    let written = import::write(&collection, &args.to)?;
    let mut out = io::stdout();
    writeln!(
        out,
        "Made {:?} in {}: {} requests, {} folders, {} environments",
        collection.name,
        args.to.display(),
        written.requests,
        written.folders,
        written.environments
    )?;
    for note in &collection.notes {
        writeln!(out, "  ! {note}")?;
    }
    writeln!(out, "Run it with: hermetic test {}", args.to.display())?;
    Ok(())
}

/// `hermetic docs`: runs the tests, then describes what they saw.
async fn docs(args: DocsArgs) -> Result<ExitCode> {
    let first = args.run.files[0].clone();
    let done = run_tests(args.run).await?;
    let (tally, seen) = (&done.tally, done.seen());
    if seen.is_empty() {
        anyhow::bail!("no request got a response, so there is nothing to describe");
    }
    let title = args.title.unwrap_or_else(|| openapi::title_for(&first));
    let written = openapi::write(&args.out, &seen, &title)?;
    let mut out = io::stdout();
    writeln!(
        out,
        "\nWrote {}: {} paths, {} operations, from {} responses{}",
        args.out.display(),
        written.paths,
        written.operations,
        seen.len(),
        if written.merged {
            " (hand edits kept)"
        } else {
            ""
        }
    )?;
    writeln!(
        out,
        "Commit {} with it: the next run uses it to tell your edits from generated text.",
        written.record.display()
    )?;
    if let Some(page) = &args.html {
        std::fs::write(page, openapi::html(&written.doc))
            .with_context(|| format!("could not write {}", page.display()))?;
        writeln!(out, "Wrote {} (open it in a browser)", page.display())?;
    }
    if tally.failed > 0 {
        writeln!(
            out,
            "{} tests failed; their responses are in the docs too.",
            tally.failed
        )?;
    }
    Ok(ExitCode::SUCCESS)
}

async fn catch(args: CatchArgs) -> Result<()> {
    // The range check above means this cannot fail; `?` keeps it honest anyway.
    let status = axum::http::StatusCode::from_u16(args.status)?;
    catcher::run(
        SocketAddr::new(args.host, args.port),
        status,
        args.record.as_deref(),
    )
    .await
}

/// Sends each fixture and prints the answer's status. Exit code 1 if any
/// answer is not a success (2xx), so a script can tell.
async fn replay(args: ReplayArgs) -> Result<ExitCode> {
    // Load them all first, so a broken file fails before anything is sent.
    let fixtures = args
        .fixtures
        .iter()
        .map(|path| Ok((path, fixture::Fixture::load(path)?)))
        .collect::<Result<Vec<_>>>()?;
    let secret = match &args.secret_env {
        Some(name) => Some(signature::secret_from_env(name)?),
        None => None,
    };
    let sign = args.sign.zip(secret.as_deref());
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(args.timeout))
        .build()?;

    let mut out = io::stdout().lock();
    let mut all_ok = true;
    for (path, fixture) in fixtures {
        let method = fixture.method()?;
        let response = fixture
            .request(&client, &args.to, sign)?
            .send()
            .await
            .with_context(|| format!("sending {} to {} failed", path.display(), args.to))?;
        let status = response.status();
        all_ok &= status.is_success();
        writeln!(out, "{status}  {method} {}  <- {}", args.to, path.display())?;
    }
    Ok(if all_ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

async fn send(args: SendArgs) -> Result<()> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(args.timeout))
        .build()?;

    let mut request = client.request(args.method, &args.url);
    for (name, value) in args.headers {
        request = request.header(name, value);
    }
    if let Some(body) = args.data {
        request = request.body(body);
    }

    let response = request
        .send()
        .await
        .with_context(|| format!("request to {} failed", args.url))?;

    // writeln! returns an error instead of panicking like println! does.
    let mut out = io::stdout().lock();
    writeln!(out, "{:?} {}", response.version(), response.status())?;
    for (name, value) in response.headers() {
        writeln!(
            out,
            "{name}: {}",
            value.to_str().unwrap_or("<non-text value>")
        )?;
    }
    writeln!(out)?;

    let body = response
        .text()
        .await
        .context("could not read response body")?;
    writeln!(out, "{body}")?;
    Ok(())
}

/// Turns "Content-Type: application/json" into a header name and value.
fn parse_header(s: &str) -> Result<(HeaderName, HeaderValue), String> {
    let (name, value) = s
        .split_once(':')
        .ok_or_else(|| format!("expected \"Name: value\", got {s:?}"))?;
    let name = HeaderName::try_from(name.trim()).map_err(|e| format!("bad header name: {e}"))?;
    let value =
        HeaderValue::try_from(value.trim()).map_err(|e| format!("bad header value: {e}"))?;
    Ok((name, value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_header() {
        let (name, value) = parse_header("Content-Type:  application/json ").unwrap();
        assert_eq!(name, "content-type");
        assert_eq!(value, "application/json");
    }

    #[test]
    fn header_value_may_contain_colons() {
        let (_, value) = parse_header("X-Time: 12:30").unwrap();
        assert_eq!(value, "12:30");
    }

    #[test]
    fn rejects_header_without_colon() {
        assert!(parse_header("no-colon-here").is_err());
    }

    #[test]
    fn parses_method_and_repeated_headers() {
        let cli = Cli::try_parse_from([
            "hermetic",
            "send",
            "https://example.com",
            "-X",
            "POST",
            "-H",
            "A: 1",
            "-H",
            "B: 2",
            "-d",
            "hi",
        ])
        .unwrap();
        let Command::Send(args) = cli.command else {
            panic!("expected the send command");
        };
        assert_eq!(args.method, Method::POST);
        assert_eq!(args.headers.len(), 2);
        assert_eq!(args.data.as_deref(), Some("hi"));
    }
}
