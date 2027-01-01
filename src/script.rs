//! Pre-request and post-response scripts, as Bruno, Postman and JetBrains
//! run them.
//!
//! JavaScript runs in QuickJS (through `rquickjs`), embedded in Hermetic.
//! QuickJS on its own has no files, network or processes, so a script can
//! only read the request, the response and the variables it is given, and
//! hand back what it changed: that is **Safe Mode**, the default. A memory
//! limit and a time limit stop a runaway script.
//!
//! One set of objects serves scripts written for any of the three tools:
//!
//! - Bruno: `bru` (`setVar`, `getVar`, `getEnvVar`, `interpolate`, …), `req`,
//!   `res`, `test()` and `expect()` (a Chai-style subset).
//! - Postman: `pm.environment`, `pm.variables`, `pm.globals`, `pm.test`,
//!   `pm.expect`, `pm.request`, `pm.response` (`code`, `json()`,
//!   `to.have.status()`). Insomnia's `insomnia.*` is the same object.
//! - JetBrains HTTP Client: `client.global`, `client.test`, `client.assert`,
//!   `client.log`, `request.variables`, `response.status`, `response.body`,
//!   `response.headers.valueOf()`.
//!
//! A script whose first line is `#!` (like `#!python3` or
//! `#!/usr/bin/env node`) is an **external command**: it is run with the
//! same input as JSON on stdin and answers with JSON on stdout. That needs
//! **Developer Mode**, which the person running Hermetic turns on (`--dev`,
//! or the app's switch); a repository can't turn it on for itself.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::vars::Vars;

/// How long a script may run before it is stopped.
const TIME_LIMIT: Duration = Duration::from_secs(5);
/// How much memory a JavaScript script may use.
const MEMORY_LIMIT: usize = 64 << 20;

/// When a script runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    /// Before the request: it may change the request and set variables.
    PreRequest,
    /// After the response: it may set variables and run tests.
    PostResponse,
    /// Bruno's `tests` block: after the response, for `test()` calls.
    Tests,
}

/// One script, and where it came from (for messages).
#[derive(Debug, Clone, PartialEq)]
pub struct Script {
    pub code: String,
    /// "the collection", "folder users", "" for the request's own.
    pub origin: String,
}

impl Script {
    pub fn new(code: impl Into<String>, origin: impl Into<String>) -> Script {
        Script {
            code: code.into(),
            origin: origin.into(),
        }
    }

    /// An external command (`#!...` on the first line), which needs
    /// Developer Mode.
    pub fn is_external(&self) -> bool {
        self.code.trim_start().starts_with("#!")
    }
}

/// The scripts of one request, in the order they run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scripts {
    /// Collection, folders, then the request.
    pub pre: Vec<Script>,
    /// The request, folders, then the collection.
    pub post: Vec<Script>,
    pub tests: Vec<Script>,
}

impl Scripts {
    pub fn is_empty(&self) -> bool {
        self.pre.is_empty() && self.post.is_empty() && self.tests.is_empty()
    }
}

/// The request as a script sees it (and may change it, before it's sent).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

/// The response as a script sees it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub ms: u64,
}

/// Everything a script is given.
#[derive(Debug, Serialize)]
pub struct Input<'a> {
    pub phase: Phase,
    /// The request's name.
    pub name: &'a str,
    pub request: &'a ScriptRequest,
    pub response: Option<&'a ScriptResponse>,
    pub vars: &'a Vars,
    /// The chosen environment, if any.
    pub env_name: Option<&'a str>,
}

/// One `test()` a script ran.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TestOutcome {
    pub name: String,
    pub ok: bool,
    #[serde(default)]
    pub error: Option<String>,
}

/// What a script hands back.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Output {
    /// Variables it set (null: unset).
    #[serde(default)]
    pub vars: BTreeMap<String, Value>,
    #[serde(default)]
    pub tests: Vec<TestOutcome>,
    /// What it printed with console.log (or client.log).
    #[serde(default)]
    pub logs: Vec<String>,
    /// The request, if it changed it.
    #[serde(default)]
    pub request: Option<ScriptRequest>,
    /// It asked for this request to be skipped (`bru.runner.skipRequest()`).
    #[serde(default)]
    pub skip: bool,
}

/// Runs one script. Safe Mode (`developer` false) refuses external
/// commands.
pub fn run(script: &Script, input: &Input, developer: bool) -> Result<Output> {
    let result = if script.is_external() {
        if !developer {
            bail!(
                "this script runs an external command ({}), which needs Developer Mode: \
                 turn it on with --dev, or in the app's collection menu, if you trust this collection",
                script.code.trim_start().lines().next().unwrap_or_default()
            );
        }
        run_external(&script.code, input)
    } else {
        run_js(&script.code, input)
    };
    result.map_err(|e| {
        if script.origin.is_empty() {
            e
        } else {
            e.context(format!("in the script of {}", script.origin))
        }
    })
}

/// Runs JavaScript in a fresh QuickJS context.
pub fn run_js(code: &str, input: &Input) -> Result<Output> {
    use rquickjs::{CatchResultExt, Context, Runtime};

    let runtime = Runtime::new().context("could not start the JavaScript engine")?;
    runtime.set_memory_limit(MEMORY_LIMIT);
    runtime.set_max_stack_size(1 << 20);
    let deadline = Instant::now() + TIME_LIMIT;
    runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() > deadline)));
    let context = Context::full(&runtime).context("could not start the JavaScript engine")?;

    let input_json = serde_json::to_string(input)?;
    let source = format!(
        "globalThis.__INPUT = {};\n{PRELUDE}\n",
        Value::from(input_json)
    );
    let timed_out = || Instant::now() > deadline;
    let describe = |e: rquickjs::CaughtError| -> anyhow::Error {
        if timed_out() {
            anyhow!(
                "the script ran for more than {}s and was stopped",
                TIME_LIMIT.as_secs()
            )
        } else {
            anyhow!("{}", caught_text(&e))
        }
    };

    context.with(|ctx| -> Result<()> {
        ctx.eval::<(), _>(source.as_str())
            .catch(&ctx)
            .map_err(describe)?;
        // The script is a function body, so `return` works as it does in
        // Bruno; its errors are caught and reported as the script's.
        let wrapped = format!("__run(function () {{\n{code}\n}});");
        ctx.eval::<(), _>(wrapped.as_str())
            .catch(&ctx)
            .map_err(describe)?;
        Ok(())
    })?;
    // Promises (async tests, `await bru.sleep()`): run them to the end. A
    // job that throws is already recorded by the prelude's handlers.
    context.with(|ctx| {
        while ctx.drain_jobs().is_err() {
            if timed_out() {
                break;
            }
        }
    });
    if timed_out() {
        bail!(
            "the script ran for more than {}s and was stopped",
            TIME_LIMIT.as_secs()
        );
    }
    let output: String = context.with(|ctx| {
        ctx.eval::<String, _>("__finish()")
            .catch(&ctx)
            .map_err(describe)
    })?;
    let output: Output = serde_json::from_str(&output).context("the script's results")?;
    if let Some(error) = output.tests.iter().find(|t| t.name == SCRIPT_ERROR) {
        bail!("{}", error.error.clone().unwrap_or_default());
    }
    Ok(output)
}

/// The name the prelude gives an error thrown by the script itself.
const SCRIPT_ERROR: &str = "\u{0}script";

fn caught_text(e: &rquickjs::CaughtError) -> String {
    match e {
        rquickjs::CaughtError::Exception(ex) => {
            let message = ex.message().unwrap_or_default();
            let line = ex
                .stack()
                .and_then(|s| s.lines().next().map(str::trim).map(str::to_string))
                .unwrap_or_default();
            if line.is_empty() || message.contains(&line) {
                message
            } else {
                format!("{message} ({line})")
            }
        }
        other => other.to_string(),
    }
}

/// Runs `#!command` with the input as JSON on stdin; its stdout must be
/// JSON like [`Output`] (anything it prints on stderr becomes its logs).
fn run_external(code: &str, input: &Input) -> Result<Output> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let code = code.trim_start();
    let (first, rest) = code.split_once('\n').unwrap_or((code, ""));
    let mut words = first[2..].split_whitespace();
    let mut program = words
        .next()
        .context("#! needs a command, like #!python3")?
        .to_string();
    let mut args: Vec<String> = words.map(str::to_string).collect();
    // `#!/usr/bin/env node` is `node`, so it works on Windows too.
    if program.ends_with("/env") && !args.is_empty() {
        program = args.remove(0);
    }
    let dir = std::env::temp_dir().join(format!("hermetic-script-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(format!(
        "script-{}.{}",
        rand::random::<u64>(),
        extension(&program)
    ));
    std::fs::write(&file, rest)?;
    args.push(file.display().to_string());

    let mut child = Command::new(&program)
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("could not run {program}"))?;
    let json = serde_json::to_vec(input)?;
    child.stdin.take().context("no stdin")?.write_all(&json)?;
    let deadline = Instant::now() + TIME_LIMIT * 6;
    let output = loop {
        if child.try_wait()?.is_some() {
            break child.wait_with_output()?;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = std::fs::remove_file(&file);
            bail!(
                "{program} ran for more than {}s and was stopped",
                (TIME_LIMIT * 6).as_secs()
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let _ = std::fs::remove_file(&file);
    let logs: Vec<String> = String::from_utf8_lossy(&output.stderr)
        .lines()
        .map(str::to_string)
        .collect();
    if !output.status.success() {
        bail!(
            "{program} failed ({}){}",
            output.status,
            logs.last().map(|l| format!(": {l}")).unwrap_or_default()
        );
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut result: Output = if stdout.trim().is_empty() {
        Output::default()
    } else {
        serde_json::from_str(stdout.trim()).with_context(|| {
            format!("{program} should print JSON like {{\"vars\": {{}}, \"tests\": []}} on stdout")
        })?
    };
    result.logs.splice(0..0, logs);
    Ok(result)
}

fn extension(program: &str) -> &'static str {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    match name {
        n if n.starts_with("python") => "py",
        n if n.starts_with("node") || n == "bun" || n == "deno" => "js",
        n if n.starts_with("kotlin") => "kts",
        "ruby" => "rb",
        "bash" | "sh" | "zsh" => "sh",
        "pwsh" | "powershell" => "ps1",
        _ => "txt",
    }
}

/// The objects scripts use, in JavaScript. `__INPUT` is the [`Input`] as
/// JSON; `__run` runs the script; `__finish` gives the [`Output`] as JSON.
const PRELUDE: &str = r#"
(function () {
  const input = JSON.parse(globalThis.__INPUT);
  delete globalThis.__INPUT;
  const out = { vars: {}, tests: [], logs: [], request: null, skip: false };
  const vars = Object.assign({}, input.vars);
  const pending = [];
  let changed = false;

  // A value in a message: JSON, cut short as Chai does.
  const full = (x) => {
    if (typeof x === "string") return JSON.stringify(x);
    if (x === undefined) return "undefined";
    if (typeof x === "function") return "[function]";
    try { return JSON.stringify(x); } catch (e) { return String(x); }
  };
  const show = (x) => {
    const t = full(x);
    if (t.length <= 40) return t;
    if (Array.isArray(x)) return "[ Array(" + x.length + ") ]";
    if (x && typeof x === "object") {
      const keys = Object.keys(x);
      return "{ Object (" + keys.slice(0, 3).join(", ") + (keys.length > 3 ? ", ..." : "") + ") }";
    }
    return t.slice(0, 37) + "...";
  };
  const text = (args) => args.map((a) => (typeof a === "string" ? a : full(a))).join(" ");
  const log = (...args) => { out.logs.push(text(args)); };
  globalThis.console = { log, info: log, warn: log, error: log, debug: log };

  function setVar(name, value) {
    name = String(name);
    vars[name] = value;
    out.vars[name] = value === undefined ? null : value;
  }
  function getVar(name) { return vars[String(name)]; }
  function unsetVar(name) { delete vars[String(name)]; out.vars[String(name)] = null; }
  function interpolate(s) {
    if (typeof s !== "string") return s;
    return s.replace(/\{\{\s*([^{}]+?)\s*\}\}/g, (m, n) => {
      const v = vars[n];
      return v === undefined ? m : typeof v === "string" ? v : JSON.stringify(v);
    });
  }

  // Headers are [name, value] pairs; names are not case-sensitive.
  const find = (hs, n) => hs.findIndex((h) => h[0].toLowerCase() === String(n).toLowerCase());
  const hget = (hs, n) => { const i = find(hs, n); return i < 0 ? undefined : hs[i][1]; };
  const hobj = (hs) => Object.fromEntries(hs.map((h) => [h[0].toLowerCase(), h[1]]));
  const parse = (b) => {
    if (b === null || b === undefined) return b;
    try { return JSON.parse(b); } catch (e) { return b; }
  };

  // ---- expect(): a Chai-style subset ----
  class AssertionError extends Error { constructor(m) { super(m); this.name = "AssertionError"; } }
  const type = (x) => (x === null ? "null" : Array.isArray(x) ? "array" : typeof x);
  function deepEqual(a, b) {
    if (a === b) return true;
    if (typeof a !== "object" || typeof b !== "object" || a === null || b === null) return Number.isNaN(a) && Number.isNaN(b);
    if (Array.isArray(a) !== Array.isArray(b)) return false;
    const ka = Object.keys(a), kb = Object.keys(b);
    return ka.length === kb.length && ka.every((k) => deepEqual(a[k], b[k]));
  }
  function includes(hay, needle) {
    if (typeof hay === "string") return hay.includes(String(needle));
    if (Array.isArray(hay)) return hay.some((x) => deepEqual(x, needle));
    if (hay && typeof hay === "object" && needle && typeof needle === "object")
      return Object.keys(needle).every((k) => deepEqual(hay[k], needle[k]));
    return false;
  }
  class Assertion {
    constructor(actual, message) { this._a = actual; this._m = message; this._not = false; this._deep = false; }
    _check(ok, what, expected) {
      if (this._not ? ok : !ok) {
        const e = expected === undefined ? "" : " " + show(expected);
        throw new AssertionError((this._m ? this._m + ": " : "") + "expected " + show(this._a) + (this._not ? " not " : " ") + what + e);
      }
      return this;
    }
    get to() { return this; } get be() { return this; } get been() { return this; } get is() { return this; }
    get that() { return this; } get which() { return this; } get and() { return this; } get has() { return this; }
    get have() { return this; } get with() { return this; } get at() { return this; } get of() { return this; }
    get same() { return this; } get does() { return this; } get still() { return this; } get also() { return this; }
    get not() { this._not = !this._not; return this; }
    get deep() { this._deep = true; return this; }
    get ok() { return this._check(!!this._a, "to be truthy"); }
    get true() { return this._check(this._a === true, "to be true"); }
    get false() { return this._check(this._a === false, "to be false"); }
    get null() { return this._check(this._a === null, "to be null"); }
    get undefined() { return this._check(this._a === undefined, "to be undefined"); }
    get NaN() { return this._check(Number.isNaN(this._a), "to be NaN"); }
    get exist() { return this._check(this._a !== null && this._a !== undefined, "to exist"); }
    get empty() {
      const a = this._a;
      const empty = typeof a === "string" || Array.isArray(a) ? a.length === 0 : a && typeof a === "object" ? Object.keys(a).length === 0 : false;
      return this._check(empty, "to be empty");
    }
    equal(v) { return this._check(this._deep ? deepEqual(this._a, v) : this._a === v, "to equal", v); }
    equals(v) { return this.equal(v); } eq(v) { return this.equal(v); }
    eql(v) { return this._check(deepEqual(this._a, v), "to deeply equal", v); }
    eqls(v) { return this.eql(v); }
    a(t) { return this._check(type(this._a) === String(t).toLowerCase(), "to be a", t); }
    an(t) { return this.a(t); }
    include(v) { return this._check(includes(this._a, v), "to include", v); }
    includes(v) { return this.include(v); } contain(v) { return this.include(v); } contains(v) { return this.include(v); }
    above(n) { return this._check(this._a > n, "to be above", n); } gt(n) { return this.above(n); } greaterThan(n) { return this.above(n); }
    below(n) { return this._check(this._a < n, "to be below", n); } lt(n) { return this.below(n); } lessThan(n) { return this.below(n); }
    least(n) { return this._check(this._a >= n, "to be at least", n); } gte(n) { return this.least(n); }
    most(n) { return this._check(this._a <= n, "to be at most", n); } lte(n) { return this.most(n); }
    within(lo, hi) { return this._check(this._a >= lo && this._a <= hi, "to be within " + lo + ".." + hi); }
    oneOf(list) { return this._check(list.some((x) => deepEqual(x, this._a)), "to be one of", list); }
    match(re) { return this._check(new RegExp(re).test(String(this._a)), "to match", String(re)); }
    matches(re) { return this.match(re); }
    string(s) { return this._check(String(this._a).includes(s), "to contain", s); }
    lengthOf(n) { const l = this._a == null ? undefined : this._a.length; return this._check(l === n, "to have length", n); }
    length(n) { return this.lengthOf(n); }
    instanceOf(c) { return this._check(this._a instanceof c, "to be an instance of " + (c && c.name)); }
    property(name, value) {
      const has = this._a !== null && this._a !== undefined && Object.prototype.hasOwnProperty.call(Object(this._a), name);
      if (arguments.length > 1) {
        this._check(has && deepEqual(this._a[name], value), "to have property " + JSON.stringify(name) + " of", value);
      } else {
        this._check(has, "to have property", name);
      }
      if (!this._not && has) { const next = new Assertion(this._a[name], this._m); return next; }
      return this;
    }
    keys(...ks) {
      const want = Array.isArray(ks[0]) ? ks[0] : ks;
      const have = this._a && typeof this._a === "object" ? Object.keys(this._a) : [];
      return this._check(want.every((k) => have.includes(k)), "to have keys", want);
    }
    members(list) {
      const a = Array.isArray(this._a) ? this._a : [];
      return this._check(list.length === a.length && list.every((x) => a.some((y) => deepEqual(x, y))), "to have members", list);
    }
    status(code) {
      const s = this._a && (this._a.status !== undefined ? this._a.status : this._a.code);
      return this._check(s === code, "to have status", code);
    }
    header(name, value) {
      const h = this._a && this._a.headers ? (typeof this._a.headers.get === "function" ? this._a.headers.get(name) : this._a.headers[String(name).toLowerCase()]) : undefined;
      return this._check(value === undefined ? h !== undefined : h === value, "to have header " + JSON.stringify(name), value);
    }
    throw() {
      let threw = false;
      try { this._a(); } catch (e) { threw = true; }
      return this._check(threw, "to throw");
    }
  }
  function expect(actual, message) { return new Assertion(actual, message); }
  expect.fail = (m) => { throw new AssertionError(m || "failed"); };

  function test(name, fn) {
    const done = (error) => out.tests.push(error === undefined ? { name: String(name), ok: true } : { name: String(name), ok: false, error });
    const why = (e) => String(e && e.message !== undefined ? e.message : e);
    try {
      const r = fn();
      if (r && typeof r.then === "function") pending.push(r.then(() => done(), (e) => done(why(e))));
      else done();
    } catch (e) { done(why(e)); }
  }

  // ---- the request ----
  const rq = input.request;
  const req = {
    getUrl: () => rq.url,
    setUrl: (u) => { rq.url = String(u); changed = true; },
    getMethod: () => rq.method,
    setMethod: (m) => { rq.method = String(m).toUpperCase(); changed = true; },
    getHeader: (n) => hget(rq.headers, n),
    getHeaders: () => hobj(rq.headers),
    setHeader: (n, v) => {
      const i = find(rq.headers, n);
      if (i < 0) rq.headers.push([String(n), String(v)]); else rq.headers[i] = [rq.headers[i][0], String(v)];
      changed = true;
    },
    setHeaders: (o) => { for (const k of Object.keys(o)) req.setHeader(k, o[k]); },
    deleteHeader: (n) => { const i = find(rq.headers, n); if (i >= 0) { rq.headers.splice(i, 1); changed = true; } },
    getBody: () => parse(rq.body),
    setBody: (b) => { rq.body = typeof b === "string" ? b : JSON.stringify(b); changed = true; },
    getName: () => input.name,
    get url() { return rq.url; }, set url(u) { req.setUrl(u); },
    get method() { return rq.method; }, set method(m) { req.setMethod(m); },
    get headers() { return hobj(rq.headers); },
    get body() { return parse(rq.body); }, set body(b) { req.setBody(b); },
  };

  // ---- the response ----
  const rs = input.response;
  let res;
  if (rs) {
    const body = parse(rs.body);
    // Bruno's query (ported from packages/bruno-query): a name reaches
    // into every item of an array, ".." searches at any depth, [n]
    // indexes, and [?] takes the next argument: a filter or mapper
    // function, or an object whose fields an item must have.
    const qnorm = (value) => {
      if (!Array.isArray(value)) return value;
      const values = [];
      for (const item of value) {
        const v = qnorm(item);
        if (v != null) values.push(...(Array.isArray(v) ? v : [v]));
      }
      return values.length ? values : undefined;
    };
    const qvalue = (source, prop, deep) => {
      if (typeof source !== "object" || source === null) return undefined;
      let value;
      if (Array.isArray(source)) {
        value = source.map((item) => qvalue(item, prop, deep));
      } else {
        value = source[prop];
        if (deep) {
          value = [value];
          for (const [key, item] of Object.entries(source)) {
            if (key !== prop && typeof item === "object") value.push(qvalue(item, prop, deep));
          }
        }
      }
      return qnorm(value);
    };
    const qfilter = (source, funOrObj) => {
      const fun = typeof funOrObj === "object"
        ? (item) => Object.entries(funOrObj).every(([k, v]) => item[k] === v)
        : funOrObj;
      const isArray = Array.isArray(source);
      const result = [];
      for (const item of isArray ? source : [source]) {
        if (item == null) continue;
        const value = fun(item);
        if (value === true) result.push(item);
        else if (value != null && value !== false) result.push(value);
      }
      return qnorm(isArray ? result : result[0]);
    };
    const query = (path, ...fns) => {
      const paths = String(path).replace(/\s+/g, "")
        .split(/(\.{1,2}|\[\?\]|\[\d+\])/g)
        .filter((s) => s.length > 0)
        .map((str) => {
          str = str.replace(/\[|\]/g, "");
          const index = parseInt(str);
          return isNaN(index) ? str : index;
        });
      let source = body, index = 0, lookbehind = "", funIndex = 0;
      while (source != null && index < paths.length) {
        const token = paths[index++];
        if (token === ".." || token === ".") {
          // a separator
        } else if (token === "?") {
          const fun = fns[funIndex++];
          if (fun == null) throw new Error("missing function for " + lookbehind);
          source = qfilter(source, fun);
        } else if (typeof token === "number") {
          source = qnorm(source[token]);
        } else {
          source = qvalue(source, token, lookbehind === "..");
        }
        lookbehind = token;
      }
      return source;
    };
    res = function (path, ...fns) { return query(path, ...fns); };
    Object.assign(res, {
      status: rs.status,
      headers: hobj(rs.headers),
      body,
      responseTime: rs.ms,
      getStatus: () => rs.status,
      getHeader: (n) => hget(rs.headers, n),
      getHeaders: () => hobj(rs.headers),
      getBody: () => body,
      getResponseTime: () => rs.ms,
    });
  }

  // ---- Bruno ----
  const bru = {
    setVar, getVar, hasVar: (n) => String(n) in vars, deleteVar: unsetVar,
    setEnvVar: setVar, getEnvVar: getVar,
    getCollectionVar: getVar, getFolderVar: getVar, getRequestVar: getVar,
    getGlobalEnvVar: getVar, setGlobalEnvVar: setVar,
    getProcessEnv: (n) => vars["process.env." + n],
    getEnvName: () => input.env_name,
    interpolate,
    sleep: () => Promise.resolve(),
    setNextRequest: () => {},
    runner: { skipRequest: () => { out.skip = true; }, stopExecution: () => {}, setNextRequest: () => {} },
  };

  // ---- Postman ----
  const scope = {
    get: getVar, set: setVar, has: (n) => String(n) in vars, unset: unsetVar,
    replaceIn: interpolate, toObject: () => Object.assign({}, vars),
  };
  const pm = {
    environment: scope, variables: scope, globals: scope, collectionVariables: scope, iterationData: scope,
    test, expect,
    info: { requestName: input.name, eventName: input.phase === "pre-request" ? "prerequest" : "test" },
    request: {
      get url() { return rq.url; },
      get method() { return rq.method; },
      headers: {
        get: (n) => hget(rq.headers, n),
        has: (n) => find(rq.headers, n) >= 0,
        add: (h) => req.setHeader(h.key, h.value),
        upsert: (h) => req.setHeader(h.key, h.value),
        remove: (n) => req.deleteHeader(n),
      },
      body: { get raw() { return rq.body; } },
    },
    sendRequest: () => { throw new Error("pm.sendRequest can't reach the network from a script"); },
  };
  if (rs) {
    pm.response = {
      code: rs.status,
      responseTime: rs.ms,
      json: () => JSON.parse(rs.body),
      text: () => rs.body,
      headers: { get: (n) => hget(rs.headers, n), has: (n) => find(rs.headers, n) >= 0 },
      to: {
        have: {
          status: (n) => { if (rs.status !== n) throw new AssertionError("expected response to have status code " + n + " but got " + rs.status); },
          header: (n, v) => {
            const h = hget(rs.headers, n);
            if (h === undefined || (v !== undefined && h !== v)) throw new AssertionError("expected response to have header " + n + (v === undefined ? "" : " " + v));
          },
          jsonBody: (p) => { const b = JSON.parse(rs.body); if (p !== undefined && !(p in b)) throw new AssertionError("expected the JSON body to have " + p); },
        },
        be: {
          get ok() { if (rs.status < 200 || rs.status > 299) throw new AssertionError("expected a 2xx response but got " + rs.status); return true; },
          get json() { JSON.parse(rs.body); return true; },
        },
      },
    };
    pm.response.to.be.success = undefined;
  }

  // ---- JetBrains HTTP Client ----
  const client = {
    global: { set: setVar, get: getVar, isEmpty: () => Object.keys(vars).length === 0, clear: unsetVar, clearAll: () => { for (const k of Object.keys(vars)) unsetVar(k); } },
    test,
    assert: (cond, message) => { if (!cond) throw new AssertionError(message || "assertion failed"); },
    log: (...a) => log(...a),
    exit: () => { throw { __exit: true }; },
  };
  const request = {
    variables: { set: setVar, get: getVar },
    environment: { get: getVar },
    get method() { return rq.method; },
    url: { tryGetSubstituted: () => interpolate(rq.url), getRaw: () => rq.url },
    headers: {
      findByName: (n) => { const v = hget(rq.headers, n); return v === undefined ? null : { name: n, value: () => v, getRawValue: () => v, tryGetSubstitutedValue: () => interpolate(v) }; },
      all: () => rq.headers.map((h) => ({ name: h[0], value: () => h[1] })),
    },
    body: { getRaw: () => rq.body, tryGetSubstituted: () => interpolate(rq.body) },
  };
  let response;
  if (rs) {
    const mime = (hget(rs.headers, "content-type") || "").split(";")[0].trim();
    response = {
      status: rs.status,
      body: parse(rs.body),
      headers: {
        valueOf: (n) => { const v = hget(rs.headers, n); return v === undefined ? null : v; },
        valuesOf: (n) => rs.headers.filter((h) => h[0].toLowerCase() === String(n).toLowerCase()).map((h) => h[1]),
      },
      contentType: { mimeType: mime, charset: "utf-8" },
    };
  }

  // Insomnia's script API is modelled on Postman's.
  Object.assign(globalThis, { bru, req, res, pm, insomnia: pm, client, request, response, test, expect, AssertionError });

  globalThis.__run = function (script) {
    try {
      const r = script();
      if (r && typeof r.then === "function") pending.push(r.then(() => {}, (e) => fail(e)));
    } catch (e) {
      fail(e);
    }
  };
  function fail(e) {
    if (e && e.__exit) return;
    const message = e && e.message !== undefined ? (e.name && e.name !== "Error" ? e.name + ": " : "") + e.message : String(e);
    out.tests.push({ name: "\u0000script", ok: false, error: message });
  }
  globalThis.__finish = function () {
    if (changed) out.request = rq;
    return JSON.stringify(out);
  };
})();
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> ScriptRequest {
        ScriptRequest {
            method: "POST".into(),
            url: "{{host}}/users".into(),
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: Some(r#"{"name":"ada"}"#.into()),
        }
    }

    fn response() -> ScriptResponse {
        ScriptResponse {
            status: 201,
            headers: vec![(
                "Content-Type".into(),
                "application/json; charset=utf-8".into(),
            )],
            body: r#"{"id":42,"name":"ada","tags":["a","b"],"items":[{"id":7}]}"#.into(),
            ms: 12,
        }
    }

    fn run_with(code: &str, phase: Phase, with_response: bool) -> Result<Output> {
        let req = request();
        let res = response();
        let mut vars = Vars::new();
        vars.insert("host".into(), Value::from("http://api.test"));
        vars.insert("process.env.TOKEN".into(), Value::from("t0k"));
        let input = Input {
            phase,
            name: "Create user",
            request: &req,
            response: with_response.then_some(&res),
            vars: &vars,
            env_name: Some("local"),
        };
        run(&Script::new(code, ""), &input, false)
    }

    #[test]
    fn bruno_pre_request() {
        let out = run_with(
            r#"
            bru.setVar("stamp", 123);
            req.setHeader("Authorization", "Bearer " + bru.getProcessEnv("TOKEN"));
            req.setUrl(bru.interpolate(req.getUrl()) + "?x=1");
            const body = req.getBody();
            body.team = "core";
            req.setBody(body);
            console.log("sending", req.getMethod(), { n: 1 });
            "#,
            Phase::PreRequest,
            false,
        )
        .unwrap();
        assert_eq!(out.vars["stamp"], 123);
        let r = out.request.unwrap();
        assert_eq!(r.url, "http://api.test/users?x=1");
        assert_eq!(r.headers[1], ("Authorization".into(), "Bearer t0k".into()));
        assert_eq!(r.body.as_deref(), Some(r#"{"name":"ada","team":"core"}"#));
        assert_eq!(out.logs, ["sending POST {\"n\":1}"]);
    }

    #[test]
    fn bruno_tests_and_expect() {
        let out = run_with(
            r#"
            test("status", () => expect(res.getStatus()).to.equal(201));
            test("body", () => {
              expect(res.body).to.have.property("name", "ada");
              expect(res.body.tags).to.include("b").and.have.lengthOf(2);
              expect(res("items[0].id")).to.eql(7);
              expect(res.body.id).to.be.a("number").and.above(40);
            });
            test("fails", () => expect(res.body.name).to.not.equal("ada"));
            test("async", async () => { await bru.sleep(10); expect(1).to.be.ok; });
            bru.setVar("userId", res.body.id);
            "#,
            Phase::Tests,
            true,
        )
        .unwrap();
        let results: Vec<(&str, bool)> =
            out.tests.iter().map(|t| (t.name.as_str(), t.ok)).collect();
        assert_eq!(
            results,
            [
                ("status", true),
                ("body", true),
                ("fails", false),
                ("async", true)
            ]
        );
        assert_eq!(
            out.tests[2].error.as_deref(),
            Some("expected \"ada\" not to equal \"ada\"")
        );
        assert_eq!(out.vars["userId"], 42);
        let out = run_with(
            "test('big', () => expect(res.body).to.have.property('nope'));",
            Phase::Tests,
            true,
        )
        .unwrap();
        assert_eq!(
            out.tests[0].error.as_deref(),
            Some("expected { Object (id, name, tags, ...) } to have property \"nope\"")
        );
    }

    #[test]
    fn postman_and_jetbrains() {
        let out = run_with(
            r#"
            pm.test("created", () => pm.response.to.have.status(201));
            pm.test("json", () => pm.expect(pm.response.json().name).to.eql("ada"));
            pm.environment.set("id", pm.response.json().id);
            client.test("jb", () => client.assert(response.status === 201, "status"));
            client.global.set("ct", response.contentType.mimeType);
            client.test("header", () => client.assert(response.headers.valueOf("content-type").startsWith("application/json")));
            "#,
            Phase::PostResponse,
            true,
        )
        .unwrap();
        assert!(out.tests.iter().all(|t| t.ok), "{:?}", out.tests);
        assert_eq!(out.tests.len(), 4);
        assert_eq!(out.vars["id"], 42);
        assert_eq!(out.vars["ct"], "application/json");
    }

    #[test]
    fn res_queries_like_brunos() {
        let out = run_with(
            r#"
            test("deep", () => expect(res("..id")).to.eql([42, 7]));
            test("index", () => expect(res("items[0].id")).to.equal(7));
            test("filter", () => expect(res("items[?].id", (i) => i.id > 5)).to.eql([7]));
            test("object filter", () => expect(res("items[?]", { id: 7 })).to.eql([{ id: 7 }]));
            test("mapper", () => expect(res("tags[?]", (t) => t + "!")).to.eql(["a!", "b!"]));
            test("missing", () => expect(res("nope.deeper")).to.equal(undefined));
            "#,
            Phase::PostResponse,
            true,
        )
        .unwrap();
        assert!(out.tests.iter().all(|t| t.ok), "{:?}", out.tests);
        assert_eq!(out.tests.len(), 6);
    }

    #[test]
    fn insomnia_scripts() {
        let out = run_with(
            r#"
            insomnia.test("created", () => insomnia.expect(insomnia.response.code).to.equal(201));
            insomnia.environment.set("name", insomnia.response.json().name);
            "#,
            Phase::PostResponse,
            true,
        )
        .unwrap();
        assert!(out.tests.iter().all(|t| t.ok), "{:?}", out.tests);
        assert_eq!(out.vars["name"], "ada");
    }

    #[test]
    fn errors_and_limits() {
        let err = run_with("nope();", Phase::PreRequest, false).unwrap_err();
        assert!(
            format!("{err:#}").contains("nope is not defined"),
            "{err:#}"
        );
        let err = run_with("throw new Error('bad token');", Phase::PreRequest, false).unwrap_err();
        assert_eq!(format!("{err:#}"), "bad token");
        let err = run_with("while (true) {}", Phase::PreRequest, false).unwrap_err();
        assert!(format!("{err:#}").contains("was stopped"), "{err:#}");
        // No way out of the sandbox.
        let out = run_with(
            "test('no require', () => expect(typeof require).to.equal('undefined'));\
             test('no std', () => expect(typeof std).to.equal('undefined'));\
             test('no fetch', () => expect(typeof fetch).to.equal('undefined'));",
            Phase::Tests,
            true,
        )
        .unwrap();
        assert!(out.tests.iter().all(|t| t.ok), "{:?}", out.tests);
        // `return` ends the script early, as in Bruno.
        let out = run_with(
            "bru.setVar('a', 1); return; bru.setVar('b', 2);",
            Phase::PreRequest,
            false,
        )
        .unwrap();
        assert!(!out.vars.contains_key("b"));
    }

    #[test]
    fn external_commands_need_developer_mode() {
        let err = run_with("#!python3\nprint('{}')", Phase::PreRequest, false).unwrap_err();
        assert!(
            format!("{err:#}").contains("needs Developer Mode"),
            "{err:#}"
        );
        if std::process::Command::new("sh")
            .arg("-c")
            .arg("true")
            .status()
            .is_ok()
        {
            let req = request();
            let vars = Vars::new();
            let input = Input {
                phase: Phase::PreRequest,
                name: "x",
                request: &req,
                response: None,
                vars: &vars,
                env_name: None,
            };
            let script = Script::new(
                "#!sh\nread -r input\necho hello >&2\necho '{\"vars\": {\"from_sh\": 1}}'",
                "",
            );
            let out = run(&script, &input, true).unwrap();
            assert_eq!(out.vars["from_sh"], 1);
            assert_eq!(out.logs, ["hello"]);
        }
    }
}
