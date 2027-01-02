//! Reports of a test run: one self-contained HTML page to attach to a CI
//! run or a pull request, and JUnit XML, which CI systems (GitHub Actions,
//! GitLab, Jenkins, Azure DevOps...) show as test results.

use std::fmt::Write as _;

use crate::dynamic::iso_utc;
use crate::openapi::Seen;
use crate::runner::{Outcome, Run, TestResult};

/// Bodies longer than this are cut short in the HTML report.
const BODY_LIMIT: usize = 20_000;

/// Headers whose values a report never shows.
pub(crate) const SECRET_HEADERS: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "cookie",
    "set-cookie",
    "x-api-key",
    "api-key",
    "x-auth-token",
];

fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            // Characters XML 1.0 can't hold at all.
            c if (c as u32) < 0x20 && !matches!(c, '\n' | '\r' | '\t') => out.push('\u{FFFD}'),
            c => out.push(c),
        }
    }
    out
}

fn header_value<'a>(name: &str, value: &'a str) -> &'a str {
    if SECRET_HEADERS.contains(&name.to_ascii_lowercase().as_str()) {
        "<redacted>"
    } else {
        value
    }
}

fn cut(body: &str) -> String {
    if body.len() <= BODY_LIMIT {
        return body.to_string();
    }
    let mut end = BODY_LIMIT;
    while !body.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n… ({} more bytes)", &body[..end], body.len() - end)
}

/// JSON bodies pretty-printed, with secret-sounding fields redacted;
/// others as they are.
fn pretty(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .filter(|v| v.is_object() || v.is_array())
        .and_then(|v| serde_json::to_string_pretty(&crate::openapi::redact(v)).ok())
        .unwrap_or_else(|| body.to_string())
}

/// The secret values an exchange sent in its headers (a Bearer token, an
/// API key...), to take out wherever they show up again, as in a response
/// that echoes the request.
fn secrets(s: &Seen) -> Vec<String> {
    let mut out = Vec::new();
    for (k, v) in &s.request_headers {
        if SECRET_HEADERS.contains(&k.to_ascii_lowercase().as_str()) {
            out.push(v.clone());
            if let Some((_, token)) = v.split_once(' ') {
                out.push(token.trim().to_string());
            }
        }
    }
    out.retain(|v| v.len() >= 6);
    // Longest first, so a token inside a longer value goes with it.
    out.sort_by_key(|v| std::cmp::Reverse(v.len()));
    out
}

fn scrub(mut text: String, secrets: &[String]) -> String {
    for secret in secrets {
        if text.contains(secret.as_str()) {
            text = text.replace(secret.as_str(), "<redacted>");
        }
    }
    text
}

fn seconds(ms: u64) -> String {
    format!("{:.3}", ms as f64 / 1000.0)
}

fn ms_of(result: &TestResult) -> u64 {
    match &result.outcome {
        Outcome::Passed { ms } | Outcome::Failed { ms, .. } => *ms,
        Outcome::Skipped { .. } => 0,
    }
}

/// One page showing the whole run: a summary, then each file's tests,
/// failures open with the request and response that failed.
pub fn html(run: &Run) -> String {
    let t = &run.tally;
    let total = t.passed + t.failed + t.skipped;
    let verdict = if t.failed > 0 { "failed" } else { "passed" };
    let mut body = String::new();
    for file in &run.files {
        let failed = file
            .results
            .iter()
            .filter(|r| matches!(r.outcome, Outcome::Failed { .. }))
            .count();
        let _ = write!(
            body,
            "<section><h2><span class=\"path\">{}</span><span class=\"count\">{} tests{}</span></h2>",
            esc(&file.path),
            file.results.len(),
            if failed > 0 {
                format!(", <b class=\"bad\">{failed} failed</b>")
            } else {
                String::new()
            }
        );
        for note in &file.notes {
            let _ = write!(body, "<p class=\"note\">! {}</p>", esc(note));
        }
        for result in &file.results {
            body.push_str(&test_html(result));
        }
        body.push_str("</section>");
    }
    // A picture of the run: who was called, in order. It is drawn by
    // Hermetic itself (see `uml`), so the page still needs nothing else,
    // and it shows no more than the rest of the page does.
    if let Some(svg) = crate::uml::build("the tests", Some(run), &[]).sequence_svg() {
        let _ = write!(
            body,
            "<section><h2><span>Sequence diagram</span></h2><details><summary>\
             <span class=\"name\">Who was called, in order</span></summary>\
             <div class=\"diagram\">{svg}</div></details></section>"
        );
    }
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Hermetic: {total} tests {verdict}</title>
<style>
:root {{ --bg: #fff; --fg: #1d1d27; --muted: #5d6070; --line: #e3e4ea; --tint: #f5f6f9; --good: #0f7b4a; --bad: #c42b2b; --skip: #8a6d00; --mono: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; color-scheme: light dark; }}
@media (prefers-color-scheme: dark) {{ :root {{ --bg: #16161d; --fg: #e8e8ef; --muted: #9a9cab; --line: #2c2d38; --tint: #1f2029; --good: #4ccf8f; --bad: #ff7a7a; --skip: #e5c24f; }} }}
* {{ box-sizing: border-box; }}
body {{ margin: 0; background: var(--bg); color: var(--fg); font: 15px/1.5 system-ui, -apple-system, "Segoe UI", sans-serif; }}
main {{ max-width: 1040px; margin: 0 auto; padding: 32px 24px 64px; }}
header h1 {{ margin: 0 0 4px; font-size: 24px; }}
header p {{ margin: 0; color: var(--muted); }}
.summary {{ display: flex; gap: 12px; margin: 20px 0 28px; flex-wrap: wrap; }}
.stat {{ border: 1px solid var(--line); border-radius: 10px; padding: 10px 16px; min-width: 110px; }}
.stat b {{ display: block; font-size: 22px; }}
.stat span {{ color: var(--muted); font-size: 13px; }}
.good {{ color: var(--good); }} .bad {{ color: var(--bad); }} .skip {{ color: var(--skip); }}
section {{ margin: 0 0 28px; }}
h2 {{ display: flex; justify-content: space-between; gap: 12px; font-size: 15px; margin: 0 0 8px; padding-bottom: 6px; border-bottom: 1px solid var(--line); }}
h2 .path {{ font-family: var(--mono); word-break: break-all; }}
h2 .count {{ color: var(--muted); font-weight: normal; white-space: nowrap; }}
.note {{ color: var(--skip); margin: 4px 0; font-size: 13px; }}
details {{ border-bottom: 1px solid var(--line); }}
summary {{ display: flex; gap: 10px; align-items: baseline; padding: 7px 4px; cursor: pointer; list-style: none; }}
summary::-webkit-details-marker {{ display: none; }}
summary .mark {{ width: 1.2em; font-weight: bold; }}
summary .name {{ flex: 1; }}
summary .req {{ font-family: var(--mono); font-size: 12.5px; color: var(--muted); max-width: 45%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }}
summary .ms {{ color: var(--muted); font-size: 13px; white-space: nowrap; }}
.detail {{ padding: 4px 4px 14px 30px; }}
.detail h3 {{ font-size: 12px; text-transform: uppercase; letter-spacing: .05em; color: var(--muted); margin: 12px 0 4px; }}
ul.failures {{ margin: 0; padding-left: 18px; color: var(--bad); font-family: var(--mono); font-size: 13px; }}
pre {{ margin: 0; padding: 10px 12px; background: var(--tint); border-radius: 8px; font: 12.5px/1.5 var(--mono); white-space: pre-wrap; word-break: break-word; max-height: 420px; overflow: auto; }}
.diagram {{ padding: 8px 4px 14px; overflow: auto; }}
.diagram svg {{ max-width: 100%; height: auto; border-radius: 8px; }}
footer {{ margin-top: 40px; color: var(--muted); font-size: 13px; }}
</style>
</head>
<body>
<main>
<header>
<h1 class="{verdict_class}">{headline}</h1>
<p>{date} · {secs} s · Hermetic {version}</p>
</header>
<div class="summary">
<div class="stat"><b>{total}</b><span>tests</span></div>
<div class="stat"><b class="good">{passed}</b><span>passed</span></div>
<div class="stat"><b class="bad">{failed}</b><span>failed</span></div>
<div class="stat"><b class="skip">{skipped}</b><span>skipped</span></div>
</div>
{body}
<footer>Secret headers (Authorization, cookies, API keys) are not shown. Bodies over {limit} KB are cut short.</footer>
</main>
</body>
</html>
"#,
        verdict_class = if t.failed > 0 { "bad" } else { "good" },
        headline = if t.failed > 0 {
            format!("✗ {} of {total} tests failed", t.failed)
        } else {
            format!("✓ All {} tests passed", t.passed)
        },
        date = iso_utc(run.started),
        secs = seconds(run.ms),
        version = env!("CARGO_PKG_VERSION"),
        passed = t.passed,
        failed = t.failed,
        skipped = t.skipped,
        limit = BODY_LIMIT / 1000,
    )
}

fn test_html(result: &TestResult) -> String {
    let (mark, class, open) = match &result.outcome {
        Outcome::Passed { .. } => ("✓", "good", false),
        Outcome::Failed { .. } => ("✗", "bad", true),
        Outcome::Skipped { .. } => ("–", "skip", false),
    };
    let request = result
        .seen
        .as_deref()
        .map(|s| format!("{} {} → {}", s.method, s.url, s.status))
        .unwrap_or_default();
    let mut out = format!(
        "<details{}><summary><span class=\"mark {class}\">{mark}</span><span class=\"name\">{}</span><span class=\"req\">{}</span><span class=\"ms\">{}</span></summary><div class=\"detail\">",
        if open { " open" } else { "" },
        esc(&result.name),
        esc(&request),
        match &result.outcome {
            Outcome::Skipped { .. } => "skipped".to_string(),
            _ => format!("{} ms", ms_of(result)),
        }
    );
    match &result.outcome {
        Outcome::Failed { failures, .. } => {
            out.push_str("<h3>Failures</h3><ul class=\"failures\">");
            for f in failures {
                let _ = write!(out, "<li>{}</li>", esc(f));
            }
            out.push_str("</ul>");
        }
        Outcome::Skipped { needs, why } => {
            let why = why
                .clone()
                .unwrap_or_else(|| format!("needs {{{{{needs}}}}} from a test that did not pass"));
            let _ = write!(out, "<p class=\"skip\">Skipped: {}</p>", esc(&why));
        }
        Outcome::Passed { .. } => {}
    }
    if !result.logs.is_empty() {
        let _ = write!(
            out,
            "<h3>Console</h3><pre>{}</pre>",
            esc(&result.logs.join("\n"))
        );
    }
    if let Some(seen) = result.seen.as_deref() {
        out.push_str(&exchange_html(seen));
    }
    out.push_str("</div></details>");
    out
}

fn exchange_html(s: &Seen) -> String {
    let mut request = format!("{} {}\n", s.method, s.url);
    for (k, v) in &s.request_headers {
        let _ = writeln!(request, "{k}: {}", header_value(k, v));
    }
    if let Some(body) = s.request_body.as_deref().filter(|b| !b.is_empty()) {
        let _ = write!(request, "\n{}", cut(&pretty(body)));
    }
    let mut response = format!("{}\n", s.status);
    for (k, v) in &s.response_headers {
        let _ = writeln!(response, "{k}: {}", header_value(k, v));
    }
    if !s.response_body.is_empty() {
        let _ = write!(response, "\n{}", cut(&pretty(&s.response_body)));
    }
    let secrets = secrets(s);
    format!(
        "<h3>Request</h3><pre>{}</pre><h3>Response</h3><pre>{}</pre>",
        esc(&scrub(request.trim_end().to_string(), &secrets)),
        esc(&scrub(response.trim_end().to_string(), &secrets))
    )
}

/// JUnit XML: a test suite per file, a test case per test.
pub fn junit(run: &Run) -> String {
    let t = &run.tally;
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let _ = writeln!(
        out,
        "<testsuites name=\"hermetic\" tests=\"{}\" failures=\"{}\" skipped=\"{}\" errors=\"0\" time=\"{}\" timestamp=\"{}\">",
        t.passed + t.failed + t.skipped,
        t.failed,
        t.skipped,
        seconds(run.ms),
        iso_utc(run.started)
    );
    for file in &run.files {
        let count = |f: fn(&Outcome) -> bool| file.results.iter().filter(|r| f(&r.outcome)).count();
        let failed = count(|o| matches!(o, Outcome::Failed { .. }));
        let skipped = count(|o| matches!(o, Outcome::Skipped { .. }));
        let time: u64 = file.results.iter().map(ms_of).sum();
        let _ = writeln!(
            out,
            "  <testsuite name=\"{}\" tests=\"{}\" failures=\"{failed}\" skipped=\"{skipped}\" errors=\"0\" time=\"{}\">",
            esc(&file.path),
            file.results.len(),
            seconds(time)
        );
        for result in &file.results {
            let _ = write!(
                out,
                "    <testcase name=\"{}\" classname=\"{}\" time=\"{}\"",
                esc(&result.name),
                esc(&file.path),
                seconds(ms_of(result))
            );
            let mut inner = String::new();
            match &result.outcome {
                Outcome::Failed { failures, .. } => {
                    let _ = writeln!(
                        inner,
                        "      <failure message=\"{}\" type=\"check\">{}</failure>",
                        esc(failures.first().map_or("failed", String::as_str)),
                        esc(&failures.join("\n"))
                    );
                }
                Outcome::Skipped { needs, why } => {
                    let why = why
                        .clone()
                        .unwrap_or_else(|| format!("needs {{{{{needs}}}}}"));
                    let _ = writeln!(inner, "      <skipped message=\"{}\"/>", esc(&why));
                }
                Outcome::Passed { .. } => {}
            }
            if !result.logs.is_empty() {
                let _ = writeln!(
                    inner,
                    "      <system-out>{}</system-out>",
                    esc(&result.logs.join("\n"))
                );
            }
            if inner.is_empty() {
                out.push_str("/>\n");
            } else {
                out.push_str(">\n");
                out.push_str(&inner);
                out.push_str("    </testcase>\n");
            }
        }
        out.push_str("  </testsuite>\n");
    }
    out.push_str("</testsuites>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::{FileRun, Tally};

    fn run() -> Run {
        let seen = Seen {
            name: "Create".into(),
            template: "/users".into(),
            method: "POST".into(),
            url: "http://h/users".into(),
            request_headers: vec![
                ("Authorization".into(), "Bearer s3cret".into()),
                ("Content-Type".into(), "application/json".into()),
            ],
            request_body: Some(r#"{"name":"<Ada>"}"#.into()),
            status: 500,
            response_headers: vec![("set-cookie".into(), "sid=abc".into())],
            response_body: r#"{"echo":"Bearer s3cret","password":"hunter2"}"#.into(),
            webhook: None,
            flow: Default::default(),
        };
        Run {
            tally: Tally {
                passed: 1,
                failed: 1,
                skipped: 1,
            },
            files: vec![FileRun {
                path: "api/users.toml".into(),
                notes: vec![],
                results: vec![
                    TestResult {
                        index: 0,
                        name: "List".into(),
                        outcome: Outcome::Passed { ms: 12 },
                        logs: vec![],
                        seen: None,
                    },
                    TestResult {
                        index: 1,
                        name: "Create & check".into(),
                        outcome: Outcome::Failed {
                            ms: 30,
                            failures: vec!["status: expected 201, got 500".into()],
                        },
                        logs: vec!["made <it>".into()],
                        seen: Some(Box::new(seen)),
                    },
                    TestResult {
                        index: 2,
                        name: "Get".into(),
                        outcome: Outcome::Skipped {
                            needs: "user_id".into(),
                            why: None,
                        },
                        logs: vec![],
                        seen: None,
                    },
                ],
            }],
            started: 1_798_783_749_000,
            ms: 1234,
        }
    }

    #[test]
    fn html_report() {
        let page = html(&run());
        assert!(page.contains("<title>Hermetic: 3 tests failed</title>"));
        assert!(page.contains("✗ 1 of 3 tests failed"));
        assert!(page.contains("2027-01-01T"));
        assert!(page.contains("Create &amp; check"));
        assert!(page.contains("<details open>"));
        assert!(page.contains("status: expected 201, got 500"));
        assert!(page.contains("&quot;name&quot;: &quot;&lt;Ada&gt;&quot;"));
        assert!(page.contains("made &lt;it&gt;"));
        assert!(page.contains("needs {{user_id}}"));
        assert!(!page.contains("s3cret"));
        assert!(!page.contains("sid=abc"));
        assert!(!page.contains("hunter2"));
        // The run as a sequence diagram, drawn into the page itself.
        assert!(page.contains("<svg xmlns=\"http://www.w3.org/2000/svg\""));
        assert!(page.contains(">POST /users (Bearer)</text>"));
        assert!(page.contains(">500 Internal Server Error</text>"));
    }

    #[test]
    fn junit_report() {
        let xml = junit(&run());
        assert!(xml.contains(r#"<testsuites name="hermetic" tests="3" failures="1" skipped="1" errors="0" time="1.234""#));
        assert!(xml.contains(r#"<testsuite name="api/users.toml" tests="3" failures="1" skipped="1" errors="0" time="0.042">"#));
        assert!(xml.contains(r#"<testcase name="List" classname="api/users.toml" time="0.012"/>"#));
        assert!(xml.contains(r#"<failure message="status: expected 201, got 500" type="check">"#));
        assert!(xml.contains("<system-out>made &lt;it&gt;</system-out>"));
        assert!(xml.contains(r#"<skipped message="needs {{user_id}}"/>"#));
    }
}
