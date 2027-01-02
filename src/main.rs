use std::io::{self, Write};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand};
use reqwest::Method;
use reqwest::header::{HeaderName, HeaderValue};

use hermetic::{
    catcher, contract, fixture, import, openapi, report, runner, signature, suite, uml, vars,
};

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
    /// Run tests and draw diagrams of the API from what they sent and got
    /// back: a sequence diagram of the run, a class diagram of the JSON,
    /// and an overview of the services and their endpoints. Written as
    /// Mermaid and PlantUML text, SVG pictures, and a .drawio file to
    /// open and edit. Recorded webhooks (from `catch --record`) are drawn
    /// too.
    Uml(UmlArgs),
    /// Turn a Postman collection or an OpenAPI 3 description into a Bruno
    /// collection (a folder of .bru files) that Hermetic and Bruno open.
    Import(ImportArgs),
    /// Answer requests like an API would, from recorded responses (a
    /// --cassette file) or an OpenAPI description.
    Mock(MockArgs),
    /// Look for secrets written out in a collection's files (passwords,
    /// tokens, keys), and a .env file git would commit. Exits with 1 if
    /// there are any: a check to run before committing, or in CI.
    Secrets(SecretsArgs),
    /// Keep a secret in the operating system's keychain, for
    /// {{keychain.NAME}} in requests: in no file, so never committed.
    Keychain(KeychainArgs),
    /// Read the handbook: all of Hermetic's documentation, for this
    /// version, kept inside the program, so it needs no network. With no
    /// page it lists the pages; `--out FILE` writes them all as one HTML
    /// file (print it from a browser to get a PDF).
    Manual(ManualArgs),
}

#[derive(Args)]
struct ManualArgs {
    /// The page to print, like `auth` or `test-files`.
    page: Option<String>,
    /// Write the whole handbook as one HTML file (`-` prints it).
    #[arg(short, long, value_name = "FILE", conflicts_with = "page")]
    out: Option<PathBuf>,
}

#[derive(Args)]
struct KeychainArgs {
    #[command(subcommand)]
    action: KeychainAction,
}

#[derive(Subcommand)]
enum KeychainAction {
    /// Store a secret. Its value is asked for (hidden as you type), or
    /// read from standard input: `pass show api | hermetic keychain set API_TOKEN`.
    Set {
        /// The name, as in {{keychain.NAME}}.
        name: String,
    },
    /// Remove a secret.
    Rm {
        /// The name, as in {{keychain.NAME}}.
        name: String,
    },
}

#[derive(Args)]
struct SecretsArgs {
    /// Files or folders to look in.
    #[arg(default_value = ".")]
    paths: Vec<PathBuf>,
}

#[derive(Args)]
struct MockArgs {
    /// A cassette (recorded with `hermetic test --cassette`) or an OpenAPI
    /// 3 description (YAML or JSON).
    source: PathBuf,

    /// Port to listen on.
    #[arg(short, long, default_value_t = 4010)]
    port: u16,

    /// Address to listen on. Keep 127.0.0.1 unless something in a
    /// container or on another machine must reach it.
    #[arg(long, default_value = "127.0.0.1")]
    host: IpAddr,

    /// Don't print each request.
    #[arg(short, long)]
    quiet: bool,
}

#[derive(Args)]
struct ImportArgs {
    /// A Postman (v2.0, v2.1), Insomnia (v4, v5) or Hoppscotch collection,
    /// a HAR file, or an OpenAPI 3 file (JSON or YAML), and any Postman or
    /// Hoppscotch environment files to bring with it.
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

    /// Also draw diagrams of the API into this folder, as `hermetic uml`
    /// does.
    #[arg(long, value_name = "DIR")]
    uml: Option<PathBuf>,
}

#[derive(Args)]
struct UmlArgs {
    #[command(flatten)]
    run: TestArgs,

    /// The folder to write the diagrams into (made if it isn't there).
    #[arg(short, long, default_value = "uml", value_name = "DIR")]
    out: PathBuf,

    /// The kinds of file to write: mermaid, plantuml, drawio, svg. Give
    /// several with commas, or repeat it. All four if left out.
    #[arg(long, value_name = "FORMAT", value_delimiter = ',', value_parser = parse_format)]
    format: Vec<uml::Format>,

    /// The API's name, shown in the diagrams; the collection's folder
    /// name if not given.
    #[arg(long)]
    title: Option<String>,
}

/// Reads a `--format` value.
fn parse_format(name: &str) -> Result<uml::Format, String> {
    uml::Format::parse(name)
        .ok_or_else(|| format!("{name:?} is not one of mermaid, plantuml, drawio, svg"))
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
    /// (.bru, .yml), or folders of a Bruno collection to run; or one suite
    /// file (NAME.suite.toml) that lists them with the options below.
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

    /// Stop at the first test that fails.
    #[arg(long)]
    bail: bool,

    /// Run everything this many times.
    #[arg(long, value_name = "N")]
    iterations: Option<usize>,

    /// A data file (CSV with a header row, or a JSON array of objects):
    /// everything runs once per row, with the row's values as variables.
    #[arg(long, value_name = "FILE")]
    data: Option<PathBuf>,

    /// Recorded responses: play them from FILE instead of calling the API
    /// (offline, the same every time), or, if FILE doesn't exist yet,
    /// call the API and record them into it.
    #[arg(long, value_name = "FILE")]
    cassette: Option<PathBuf>,

    /// With --cassette: call the API and record the cassette again.
    #[arg(long, requires = "cassette")]
    record: bool,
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

    /// Print only part of a JSON response: a JSONPath (`$.items[*].id`),
    /// a JSON Pointer (`/items/0/id`) or a query like `..items.id`.
    #[arg(short, long, value_name = "QUERY")]
    filter: Option<String>,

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
        Command::Uml(args) => draw(args).await,
        Command::Import(args) => import_files(args).map(|()| ExitCode::SUCCESS),
        Command::Replay(args) => replay(args).await,
        Command::Mock(args) => mock(args).await.map(|()| ExitCode::SUCCESS),
        Command::Secrets(args) => secrets(args),
        Command::Keychain(args) => keychain(args),
        Command::Manual(args) => manual(&args).map(|()| ExitCode::SUCCESS),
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
async fn run_tests(mut args: TestArgs) -> Result<runner::Run> {
    // A suite file gives what to run and its options; the command line's
    // options win.
    let mut suite_vars = hermetic::vars::Vars::new();
    if args.files.iter().any(|f| suite::is_suite(f)) {
        if args.files.len() > 1 {
            anyhow::bail!("run one suite file at a time, on its own");
        }
        let s = suite::Suite::load(&args.files[0])?;
        if !s.name.is_empty() {
            writeln!(io::stdout(), "Suite: {}\n", s.name)?;
        }
        args.files = s.run;
        args.env = args.env.or(s.env);
        args.bail |= s.bail;
        args.iterations = args
            .iterations
            .or((s.iterations > 0).then_some(s.iterations));
        args.data = args.data.or(s.data);
        args.cassette = args.cassette.or(s.cassette);
        args.contract = args.contract.or(s.contract);
        suite_vars = s.vars;
    }
    let contract = args
        .contract
        .as_deref()
        .map(contract::Contract::load)
        .transpose()?;
    let data = args
        .data
        .as_deref()
        .map(suite::load_data)
        .transpose()?
        .unwrap_or_default();
    let cassette = args
        .cassette
        .as_deref()
        .map(|path| hermetic::cassette::Cassette::open(path, args.record))
        .transpose()?;
    if let Some(c) = &cassette {
        let what = match c.mode {
            hermetic::cassette::Mode::Replay => "Playing responses from",
            hermetic::cassette::Mode::Record => "Recording responses into",
        };
        writeln!(io::stdout(), "{what} {}\n", c.path.display())?;
    }
    suite_vars.extend(args.vars);
    // A .env file git would commit: say so, once.
    let mut warned = Vec::new();
    for path in &args.files {
        let dir = if path.is_dir() {
            path.as_path()
        } else {
            path.parent().unwrap_or(std::path::Path::new("."))
        };
        let dir = if dir.as_os_str().is_empty() {
            std::path::Path::new(".")
        } else {
            dir
        };
        if let Some(env) = hermetic::secrets::unignored_env(dir)
            && !warned.contains(&env)
        {
            eprintln!(
                "Warning: {} isn't ignored by git, so its secrets would be committed: add .env to .gitignore",
                env.display()
            );
            warned.push(env);
        }
    }
    let run = runner::run_files_seeing(
        &args.files,
        runner::RunOptions {
            env: args.env.as_deref(),
            vars: suite_vars,
            timeout: Duration::from_secs(args.timeout),
            developer: args.dev,
            contract: contract.as_ref(),
            bail: args.bail,
            iterations: args.iterations.unwrap_or(0),
            data,
            cassette,
        },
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

/// `hermetic mock`: serves answers from a cassette or an OpenAPI file.
async fn mock(args: MockArgs) -> Result<()> {
    let source = hermetic::mock::Source::load(&args.source)?;
    let what = match &source {
        hermetic::mock::Source::Cassette(_) => "recorded responses",
        hermetic::mock::Source::OpenApi(_) => "operations",
    };
    let addr = SocketAddr::new(args.host, args.port);
    println!(
        "Mock of {} ({} {what}) on http://{addr} (Ctrl+C stops it)",
        args.source.display(),
        source.size()
    );
    hermetic::mock::serve(hermetic::mock::Mock::new(source), addr, !args.quiet).await
}

/// `hermetic keychain`: stores or removes a secret in the OS keychain.
/// The value never comes from an argument, which would leave it in the
/// shell's history and the process list.
fn keychain(args: KeychainArgs) -> Result<ExitCode> {
    use std::io::{IsTerminal, Read};
    match args.action {
        KeychainAction::Set { name } => {
            let value = if io::stdin().is_terminal() {
                rpassword::prompt_password(format!("Value for {name} (hidden): "))?
            } else {
                let mut text = String::new();
                io::stdin().read_to_string(&mut text)?;
                text.trim_end_matches(['\r', '\n']).to_string()
            };
            hermetic::keychain::set(&name, &value)?;
            writeln!(
                io::stdout(),
                "Stored. Use it as {{{{keychain.{name}}}}} in a request."
            )?;
            Ok(ExitCode::SUCCESS)
        }
        KeychainAction::Rm { name } => {
            if hermetic::keychain::remove(&name)? {
                writeln!(io::stdout(), "Removed {name}.")?;
                Ok(ExitCode::SUCCESS)
            } else {
                writeln!(io::stdout(), "The keychain has no {name}.")?;
                Ok(ExitCode::FAILURE)
            }
        }
    }
}

/// `hermetic manual`: the handbook that is compiled into the program.
fn manual(args: &ManualArgs) -> Result<()> {
    use hermetic::manual;
    let mut out = io::stdout().lock();
    if let Some(file) = &args.out {
        let html = manual::single_file();
        if file.as_os_str() == "-" {
            out.write_all(html.as_bytes())?;
            return Ok(());
        }
        std::fs::write(file, html)
            .with_context(|| format!("could not write {}", file.display()))?;
        writeln!(
            out,
            "Wrote {} ({} pages). Open it in a browser; print it there for a PDF.",
            file.display(),
            manual::contents().len()
        )?;
        return Ok(());
    }
    if let Some(name) = &args.page {
        let text = manual::text(name).with_context(|| {
            format!("there is no page \"{name}\": `hermetic manual` lists the pages")
        })?;
        out.write_all(text.as_bytes())?;
        return Ok(());
    }
    writeln!(
        out,
        "The Hermetic handbook, version {}:\n",
        env!("CARGO_PKG_VERSION")
    )?;
    for entry in manual::contents() {
        writeln!(
            out,
            "  {:<20} {}",
            manual::short_name(entry.id),
            entry.title
        )?;
    }
    writeln!(
        out,
        "\nhermetic manual PAGE        prints a page (try: hermetic manual readme | less)\n\
         hermetic manual --out FILE  writes every page as one HTML file"
    )?;
    Ok(())
}

/// `hermetic secrets`: lists what looks like a secret written out.
fn secrets(args: SecretsArgs) -> Result<ExitCode> {
    let mut out = io::stdout();
    let mut count = 0;
    for path in &args.paths {
        if !path.exists() {
            anyhow::bail!("{} doesn't exist", path.display());
        }
        for (file, found) in hermetic::secrets::scan_tree(path) {
            writeln!(out, "{}:{}: {}", file.display(), found.line, found.what)?;
            count += 1;
        }
        let dir = if path.is_dir() {
            path.as_path()
        } else {
            path.parent().unwrap_or(std::path::Path::new("."))
        };
        if let Some(env) = hermetic::secrets::unignored_env(dir) {
            writeln!(
                out,
                "{}: not ignored by git (add .env to .gitignore)",
                env.display()
            )?;
            count += 1;
        }
    }
    if count == 0 {
        writeln!(out, "No secrets written out.")?;
        return Ok(ExitCode::SUCCESS);
    }
    writeln!(
        out,
        "\n{count} to look at. Keep a secret out of git by putting it in a .env file (NAME=value) and writing {{{{process.env.NAME}}}} in its place."
    )?;
    Ok(ExitCode::FAILURE)
}

/// `hermetic import`: makes a Bruno collection from other tools' files.
fn import_files(args: ImportArgs) -> Result<()> {
    let mut collection: Option<import::Collection> = None;
    let mut envs = Vec::new();
    for path in &args.files {
        let (kind, doc) = import::read(path)?;
        if import::is_environment(&kind) {
            envs.extend(import::environments(&kind, &doc));
            continue;
        }
        let made = import::collection(&kind, &doc, path)?;
        if collection.is_some() {
            anyhow::bail!(
                "give one collection, HAR or OpenAPI file at a time (and any environments)"
            );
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
    if let Some(dir) = &args.uml {
        let diagrams = uml::build(&title, Some(&done), &[]);
        let files = diagrams.write(dir, &uml::Format::ALL)?;
        writeln!(out, "Wrote {} diagrams in {}", files.len(), dir.display())?;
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

/// `hermetic uml`: runs the tests, then draws what they saw.
async fn draw(mut args: UmlArgs) -> Result<ExitCode> {
    let first = args.run.files[0].clone();
    // Recorded webhooks among the paths are drawn as they are; the rest
    // are tests to run.
    let (tests, fixtures) = uml::split_fixtures(&args.run.files)?;
    let run = if tests.is_empty() {
        None
    } else {
        args.run.files = tests;
        Some(run_tests(args.run).await?)
    };
    let title = args.title.unwrap_or_else(|| openapi::title_for(&first));
    // `as_ref()` lends the run (`Option<&Run>`) and leaves it here, to
    // count its failures below.
    let diagrams = uml::build(&title, run.as_ref(), &fixtures);
    if diagrams.is_empty() {
        anyhow::bail!("no request got a response, so there is nothing to draw");
    }
    let formats = if args.format.is_empty() {
        uml::Format::ALL.to_vec()
    } else {
        args.format
    };
    let files = diagrams.write(&args.out, &formats)?;
    let mut out = io::stdout();
    writeln!(out, "\nWrote {} diagrams of {title}:", files.len())?;
    for file in &files {
        writeln!(out, "  {}", file.display())?;
    }
    if diagrams.classes.classes.is_empty() {
        writeln!(
            out,
            "No class diagram: no request or response had a JSON object in it."
        )?;
    }
    if let Some(run) = &run
        && run.tally.failed > 0
    {
        writeln!(
            out,
            "{} tests failed; their responses are in the diagrams too.",
            run.tally.failed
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
    if let Some(query) = &args.filter {
        // Just the part asked for, for a script or a pipe to read.
        let status = response.status();
        let body = response
            .text()
            .await
            .context("could not read response body")?;
        let found = hermetic::query::filter(&body, query)
            .with_context(|| format!("in the {status} response"))?;
        match found {
            serde_json::Value::String(text) => writeln!(out, "{text}")?,
            other => writeln!(out, "{}", serde_json::to_string_pretty(&other)?)?,
        }
        return Ok(());
    }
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
    fn parses_uml_options() {
        let cli = Cli::try_parse_from([
            "hermetic",
            "uml",
            "shop",
            "fixtures",
            "--cassette",
            "shop.json",
            "--format",
            "mermaid,SVG",
            "--format",
            "drawio",
            "-o",
            "docs/uml",
        ])
        .unwrap();
        let Command::Uml(args) = cli.command else {
            panic!("expected the uml command");
        };
        assert_eq!(args.run.files.len(), 2);
        assert_eq!(args.run.cassette, Some(PathBuf::from("shop.json")));
        assert_eq!(
            args.format,
            [uml::Format::Mermaid, uml::Format::Svg, uml::Format::Drawio]
        );
        assert_eq!(args.out, PathBuf::from("docs/uml"));
        // The folder is `uml` and every format is written, if not said.
        let cli = Cli::try_parse_from(["hermetic", "uml", "shop"]).unwrap();
        let Command::Uml(args) = cli.command else {
            panic!("expected the uml command");
        };
        assert_eq!(args.out, PathBuf::from("uml"));
        assert!(args.format.is_empty());
        assert!(Cli::try_parse_from(["hermetic", "uml", "shop", "--format", "png"]).is_err());
        // `hermetic docs --uml DIR` draws them too.
        let cli = Cli::try_parse_from(["hermetic", "docs", "shop", "--uml", "d"]).unwrap();
        let Command::Docs(args) = cli.command else {
            panic!("expected the docs command");
        };
        assert_eq!(args.uml, Some(PathBuf::from("d")));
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
