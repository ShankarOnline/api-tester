//! The handbook: all of Hermetic's documentation, inside the program.
//!
//! The Markdown files of this repository (the README, `docs/`, and the
//! principles, security, roadmap and third-party pages) are compiled in,
//! so the desktop app's Help screen and `hermetic manual` show them with
//! no network, and always for the version that is running. So are the
//! pictures they show (screenshots and diagrams, in `docs/images` and
//! `docs/diagrams`): in HTML each one is written into the page itself, as
//! a `data:` address, so a page needs no other file.
//!
//! [`page`] gives one page as HTML for the app; [`single_file`] gives the
//! whole handbook as one HTML file to keep, share or print to PDF;
//! [`text`] gives a page to print in a terminal.

use std::collections::{BTreeSet, HashMap};

use base64::Engine;
use pulldown_cmark::{CowStr, Event, HeadingLevel, Options, Parser, Tag, TagEnd, html};
use serde::Serialize;

const REPO: &str = "https://github.com/ShankarOnline/hermetic";

/// One page: its path in the repository (its id), its title in lists,
/// and its Markdown.
struct Source {
    id: &'static str,
    title: &'static str,
    markdown: &'static str,
}

macro_rules! page {
    ($id:literal, $title:literal) => {
        Source {
            id: $id,
            title: $title,
            markdown: include_str!(concat!("../", $id)),
        }
    };
}

/// The handbook, in reading order.
const PAGES: &[Source] = &[
    page!("README.md", "Getting started"),
    page!("docs/user-guide.md", "User guide"),
    page!("docs/test-files.md", "Writing tests"),
    page!("docs/bruno.md", "Bruno collections"),
    page!("docs/http.md", ".http files"),
    page!("docs/grpc.md", "gRPC"),
    page!("docs/scripts.md", "Scripts"),
    page!("docs/auth.md", "Auth"),
    page!("docs/secrets.md", "Keeping secrets out of git"),
    page!("docs/import.md", "Importing from other tools"),
    page!("docs/suites.md", "Suites, recordings and mocks"),
    page!("docs/ci.md", "Reports, contracts and CI"),
    page!("docs/api-docs.md", "API docs from tests"),
    page!("docs/uml.md", "Diagrams of your API"),
    page!("docs/git.md", "Git in the app"),
    page!("docs/stability.md", "What stays the same"),
    page!("SECURITY.md", "Security and checking a download"),
    page!("docs/code-signing-policy.md", "Code signing policy"),
    page!("COPYING.md", "Licence"),
    page!("PRINCIPLES.md", "Principles"),
    page!("ROADMAP.md", "Roadmap"),
    page!("THIRD_PARTY.md", "Third-party notices"),
];

/// A picture a page shows: its path in the repository and its bytes.
struct Picture {
    path: &'static str,
    bytes: &'static [u8],
}

macro_rules! picture {
    ($path:literal) => {
        Picture {
            path: $path,
            bytes: include_bytes!(concat!("../", $path)),
        }
    };
}

/// The pictures compiled in. A page names one by its path from the page,
/// like `![The Tests screen](images/tests-run.png)`; a picture that isn't
/// listed here is left out of the page, and its words (the alt text) stand
/// for it. The diagrams are drawn from the `.puml` files beside them, by
/// `docs/diagrams/render.sh`; the screenshots are of the app itself. The
/// three `uml-` diagrams are drawn by Hermetic, with `hermetic uml` (see
/// `docs/uml.md`), which writes the `.puml` beside each as well.
const PICTURES: &[Picture] = &[
    picture!("docs/diagrams/overview.svg"),
    picture!("docs/images/first-launch.png"),
    picture!("docs/diagrams/send-request.svg"),
    picture!("docs/images/request-editor-new.png"),
    picture!("docs/images/first-request.png"),
    picture!("docs/images/curl-added.png"),
    picture!("docs/images/checks.png"),
    picture!("docs/images/check-failed.png"),
    picture!("docs/images/variables.png"),
    picture!("docs/images/base-url.png"),
    picture!("docs/diagrams/variables.svg"),
    picture!("docs/images/tests-run.png"),
    picture!("docs/diagrams/run-tests.svg"),
    picture!("docs/images/collections-empty.png"),
    picture!("docs/images/collection.png"),
    picture!("docs/images/collection-run.png"),
    picture!("docs/images/collection-settings.png"),
    picture!("docs/images/auth.png"),
    picture!("docs/diagrams/oauth2.svg"),
    picture!("docs/diagrams/webhook.svg"),
    picture!("docs/images/webhooks-waiting.png"),
    picture!("docs/images/webhook-caught.png"),
    picture!("docs/images/fixtures.png"),
    picture!("docs/images/webhook-replay.png"),
    picture!("docs/diagrams/import.svg"),
    picture!("docs/images/import-done.png"),
    picture!("docs/images/curl-paste.png"),
    picture!("docs/diagrams/cassette.svg"),
    picture!("docs/diagrams/mock.svg"),
    picture!("docs/diagrams/uml-sequence.svg"),
    picture!("docs/diagrams/uml-classes.svg"),
    picture!("docs/diagrams/uml-components.svg"),
    picture!("docs/images/help.png"),
    picture!("docs/images/menu-help.png"),
];

/// A picture as an address that holds the picture itself
/// (`data:image/png;base64,...`), so the HTML needs no other file. None
/// if no such picture is compiled in.
fn picture_data(path: &str) -> Option<String> {
    let picture = PICTURES.iter().find(|p| p.path == path)?;
    let kind = if path.ends_with(".svg") {
        "image/svg+xml"
    } else {
        "image/png"
    };
    let data = base64::engine::general_purpose::STANDARD.encode(picture.bytes);
    Some(format!("data:{kind};base64,{data}"))
}

/// A page in the list of contents.
#[derive(Debug, Serialize, PartialEq)]
pub struct Entry {
    pub id: &'static str,
    pub title: &'static str,
}

/// A page, ready to show.
#[derive(Debug, Serialize)]
pub struct Page {
    pub id: &'static str,
    pub title: &'static str,
    /// The page as HTML. Links to other pages are `doc:<id>#<heading>`;
    /// links into the repository go to GitHub.
    pub html: String,
    /// Its sections, for a list beside the page.
    pub headings: Vec<Heading>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Heading {
    pub level: u8,
    pub id: String,
    pub text: String,
}

/// A place where a search found its words.
#[derive(Debug, Serialize, PartialEq)]
pub struct Hit {
    pub id: &'static str,
    pub title: &'static str,
    /// The section it is in: its id and text (empty at the top of a page).
    pub heading: String,
    pub heading_text: String,
    /// The line, as plain text.
    pub line: String,
}

/// The pages, in reading order.
pub fn contents() -> Vec<Entry> {
    PAGES
        .iter()
        .map(|p| Entry {
            id: p.id,
            title: p.title,
        })
        .collect()
}

/// One page as HTML, for the app. None if there's no such page.
pub fn page(id: &str) -> Option<Page> {
    let source = PAGES.iter().find(|p| p.id == id)?;
    let (html, headings) = render(source, Links::App);
    Some(Page {
        id: source.id,
        title: source.title,
        html,
        headings,
    })
}

/// Where a page is on the web (the newest version of it), for a reader
/// who would sooner read it there. None if there's no such page.
pub fn online(id: &str) -> Option<String> {
    let page = PAGES.iter().find(|p| p.id == id)?;
    Some(format!("{REPO}/blob/main/{}", page.id))
}

/// A page's short name, for the command line: "docs/test-files.md" is
/// "test-files", "README.md" is "readme".
pub fn short_name(id: &str) -> String {
    let file = id.rsplit('/').next().unwrap_or(id);
    file.trim_end_matches(".md")
        .to_lowercase()
        .replace('_', "-")
}

/// A page as it was written (Markdown, which reads well as plain text),
/// by its id or its short name in any case. None if there's no such page.
pub fn markdown(name: &str) -> Option<&'static str> {
    let wanted = name.to_lowercase().replace('_', "-");
    PAGES
        .iter()
        .find(|p| p.id.eq_ignore_ascii_case(name) || short_name(p.id) == wanted)
        .map(|p| p.markdown)
}

/// A page to print in a terminal: its Markdown, with each picture as a
/// line of words, `[Picture: its alt text]`, since a terminal can't show
/// it. None if there's no such page.
pub fn text(name: &str) -> Option<String> {
    let markdown = markdown(name)?;
    let mut out = String::with_capacity(markdown.len());
    let mut at = 0;
    let mut events = Parser::new_ext(markdown, Options::ENABLE_TABLES).into_offset_iter();
    while let Some((event, range)) = events.next() {
        if !matches!(event, Event::Start(Tag::Image { .. })) {
            continue;
        }
        let mut alt = String::new();
        for (inner, _) in events.by_ref() {
            match inner {
                Event::End(TagEnd::Image) => break,
                Event::Text(t) | Event::Code(t) => alt.push_str(&t),
                _ => {}
            }
        }
        out.push_str(&markdown[at..range.start]);
        if alt.trim().is_empty() {
            out.push_str("[Picture]");
        } else {
            out.push_str(&format!("[Picture: {}]", alt.trim()));
        }
        at = range.end;
    }
    out.push_str(&markdown[at..]);
    Some(out)
}

/// How links are written.
#[derive(Clone, Copy, PartialEq)]
enum Links {
    /// For the app: `doc:<page>#<heading>`, handled by the Help screen.
    App,
    /// For one file holding every page: `#<page>--<heading>`.
    SingleFile,
}

/// A heading's id, as GitHub makes them: lower case, spaces as hyphens,
/// punctuation dropped.
fn slug(text: &str) -> String {
    text.trim()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            '-' | '_' => Some(c),
            c if c.is_alphanumeric() => Some(c.to_ascii_lowercase()),
            _ => None,
        })
        .collect()
}

/// A page's id as part of an HTML id: "docs/test-files.md" is
/// "docs-test-files".
fn page_anchor(id: &str) -> String {
    slug(&id.trim_end_matches(".md").replace('/', "-"))
}

/// A path written in the page `from` (so, from that page's folder) as a
/// path from the repository's top: `images/a.png` in `docs/guide.md` is
/// `docs/images/a.png`.
fn from_top(from: &str, path: &str) -> String {
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

/// Where a link in `from` goes: another page of the handbook, a file of
/// the repository (on GitHub), or the address as written.
fn link(from: &str, dest: &str, links: Links) -> String {
    let anchor_in = |page: &str, heading: &str| match (links, heading.is_empty()) {
        (Links::App, true) => format!("doc:{page}"),
        (Links::App, false) => format!("doc:{page}#{heading}"),
        (Links::SingleFile, true) => format!("#{}", page_anchor(page)),
        (Links::SingleFile, false) => format!("#{}--{heading}", page_anchor(page)),
    };
    if let Some(heading) = dest.strip_prefix('#') {
        return match links {
            Links::App => dest.to_string(),
            Links::SingleFile => anchor_in(from, heading),
        };
    }
    if dest.contains("://") || dest.starts_with("mailto:") {
        return dest.to_string();
    }
    let (path, heading) = dest.split_once('#').unwrap_or((dest, ""));
    let target = from_top(from, path);
    if PAGES.iter().any(|p| p.id == target) {
        return anchor_in(&target, heading);
    }
    let kind = if path.ends_with('/') || !target.contains('.') {
        "tree"
    } else {
        "blob"
    };
    let heading = if heading.is_empty() {
        String::new()
    } else {
        format!("#{heading}")
    };
    format!("{REPO}/{kind}/main/{target}{heading}")
}

/// A page's Markdown, read: what it is made of, with an id on each
/// heading (after `prefix`), and the list of its headings.
fn parse(source: &Source, prefix: &str) -> (Vec<Event<'static>>, Vec<Heading>) {
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    let mut events: Vec<Event> = Parser::new_ext(source.markdown, options).collect();

    // Each heading's text gives its id; a second "Example" is "example-1".
    let mut headings = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut i = 0;
    while i < events.len() {
        if let Event::Start(Tag::Heading { level, .. }) = &events[i] {
            let level = *level;
            let mut text = String::new();
            let mut end = i + 1;
            while end < events.len() && !matches!(events[end], Event::End(TagEnd::Heading(_))) {
                if let Event::Text(t) | Event::Code(t) = &events[end] {
                    text.push_str(t);
                }
                end += 1;
            }
            let base = slug(&text);
            let count = seen.entry(base.clone()).or_insert(0);
            let id = if *count == 0 {
                base
            } else {
                format!("{base}-{count}")
            };
            *count += 1;
            if let Event::Start(Tag::Heading { id: slot, .. }) = &mut events[i] {
                *slot = Some(CowStr::from(format!("{prefix}{id}")));
            }
            headings.push(Heading {
                level: match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    _ => 4,
                },
                id,
                text,
            });
            i = end;
        }
        i += 1;
    }
    (events, headings)
}

/// A page's Markdown as HTML, with ids on its headings, its links pointed
/// the right way and its pictures written into it. Raw HTML in the
/// Markdown is dropped.
fn render(source: &Source, links: Links) -> (String, Vec<Heading>) {
    let prefix = match links {
        Links::App => String::new(),
        Links::SingleFile => format!("{}--", page_anchor(source.id)),
    };
    let (events, headings) = parse(source, &prefix);
    // Inside a picture that isn't compiled in: its end is dropped too.
    let mut missing = false;
    let events = events.into_iter().filter_map(|event| match event {
        Event::Start(Tag::Link {
            link_type,
            dest_url,
            title,
            id,
        }) => Some(Event::Start(Tag::Link {
            link_type,
            dest_url: CowStr::from(link(source.id, &dest_url, links)),
            title,
            id,
        })),
        // The pages are ours, but nothing in them needs raw HTML: a
        // block of it (the README's logo) goes, and a stray tag is text.
        Event::Html(_) => None,
        Event::InlineHtml(text) => Some(Event::Text(text)),
        // A picture that is compiled in goes into the page itself; for
        // any other, its alt text stands for it.
        Event::Start(Tag::Image {
            link_type,
            dest_url,
            title,
            id,
        }) => match picture_data(&from_top(source.id, &dest_url)) {
            Some(data) => Some(Event::Start(Tag::Image {
                link_type,
                dest_url: CowStr::from(data),
                title,
                id,
            })),
            None => {
                missing = true;
                None
            }
        },
        Event::End(TagEnd::Image) if missing => {
            missing = false;
            None
        }
        other => Some(other),
    });
    let mut out = String::new();
    html::push_html(&mut out, events);
    (out, headings)
}

/// Every web address the handbook links to. The app opens one of these
/// in the browser, and no other address a page might ask for.
pub fn external_links() -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for source in PAGES {
        for event in Parser::new_ext(source.markdown, Options::ENABLE_TABLES) {
            if let Event::Start(Tag::Link { dest_url, .. }) = event {
                let to = link(source.id, &dest_url, Links::App);
                if to.starts_with("https://") || to.starts_with("http://") {
                    found.insert(to);
                }
            }
        }
    }
    found
}

/// Finds lines with every word of `query` (any case), in reading order:
/// at most `limit` of them.
pub fn search(query: &str, limit: usize) -> Vec<Hit> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut hits = Vec::new();
    if words.is_empty() {
        return hits;
    }
    for source in PAGES {
        let (_, headings) = parse(source, "");
        let mut headings = headings.iter();
        let mut here: Option<&Heading> = None;
        let mut fenced = false;
        for line in source.markdown.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("```") {
                fenced = !fenced;
                continue;
            }
            // Headings come in the order `render` found them.
            if !fenced && trimmed.starts_with('#') {
                here = headings.next().or(here);
            }
            let lower = trimmed.to_lowercase();
            if trimmed.is_empty() || !words.iter().all(|w| lower.contains(w.as_str())) {
                continue;
            }
            hits.push(Hit {
                id: source.id,
                title: source.title,
                heading: here.map(|h| h.id.clone()).unwrap_or_default(),
                heading_text: here.map(|h| h.text.clone()).unwrap_or_default(),
                line: plain(trimmed),
            });
            if hits.len() >= limit {
                return hits;
            }
        }
    }
    hits
}

/// A Markdown line without its marks, for a search result.
fn plain(line: &str) -> String {
    let mut out = String::new();
    for event in Parser::new_ext(
        line.trim_start_matches(['#', '|', '-', '>', ' ']),
        Options::empty(),
    ) {
        match event {
            Event::Text(t) | Event::Code(t) | Event::InlineHtml(t) | Event::Html(t) => {
                out.push_str(&t)
            }
            Event::SoftBreak | Event::HardBreak => out.push(' '),
            _ => {}
        }
    }
    let out = out.replace('|', " ");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The whole handbook as one HTML file: a list of contents, then every
/// page. It needs nothing else (no network, no other file), so it can be
/// kept, sent, or printed to PDF from a browser.
pub fn single_file() -> String {
    let version = env!("CARGO_PKG_VERSION");
    let mut toc = String::new();
    let mut body = String::new();
    for source in PAGES {
        let anchor = page_anchor(source.id);
        let (html, headings) = render(source, Links::SingleFile);
        toc.push_str(&format!(
            "<li><a href=\"#{anchor}\">{}</a>",
            escape(source.title)
        ));
        let sections: Vec<&Heading> = headings.iter().filter(|h| h.level == 2).collect();
        if !sections.is_empty() {
            toc.push_str("<ul>");
            for h in sections {
                toc.push_str(&format!(
                    "<li><a href=\"#{anchor}--{}\">{}</a></li>",
                    h.id,
                    escape(&h.text)
                ));
            }
            toc.push_str("</ul>");
        }
        toc.push_str("</li>\n");
        body.push_str(&format!(
            "<section class=\"page\" id=\"{anchor}\">\n<p class=\"where\">{}</p>\n{html}</section>\n",
            escape(source.title)
        ));
    }
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Hermetic {version}: the handbook</title>
<style>
:root {{ color-scheme: light dark; --ink: #1d2433; --muted: #5b6475; --line: #d9dde5; --tint: #f3f4f8; --accent: #4f46e5; }}
@media (prefers-color-scheme: dark) {{ :root {{ --ink: #e6e8ee; --muted: #9aa3b5; --line: #343a48; --tint: #1f2430; --accent: #a5b4fc; }} body {{ background: #14171f; }} }}
body {{ margin: 0 auto; max-width: 860px; padding: 32px 24px 80px; color: var(--ink); font: 16px/1.6 system-ui, -apple-system, "Segoe UI", sans-serif; }}
h1, h2, h3, h4 {{ line-height: 1.25; margin: 1.6em 0 .5em; }}
h1 {{ font-size: 30px; }} h2 {{ font-size: 22px; border-bottom: 1px solid var(--line); padding-bottom: 4px; }} h3 {{ font-size: 18px; }}
a {{ color: var(--accent); }}
code {{ font: 14px ui-monospace, "Cascadia Mono", Consolas, monospace; background: var(--tint); padding: 1px 4px; border-radius: 4px; }}
pre {{ background: var(--tint); padding: 12px 14px; border-radius: 8px; overflow-x: auto; }}
pre code {{ background: none; padding: 0; }}
table {{ border-collapse: collapse; width: 100%; margin: 1em 0; }}
th, td {{ border: 1px solid var(--line); padding: 6px 10px; text-align: left; vertical-align: top; }}
blockquote {{ margin: 1em 0; padding: 2px 16px; border-left: 4px solid var(--line); color: var(--muted); }}
img {{ display: block; max-width: 100%; height: auto; margin: 1em auto; border: 1px solid var(--line); border-radius: 6px; background: #fff; }}
.cover {{ border-bottom: 2px solid var(--line); margin-bottom: 24px; }}
.cover p {{ color: var(--muted); }}
nav ul {{ padding-left: 20px; }} nav > ol > li {{ margin: 6px 0; font-weight: 600; }} nav li li {{ font-weight: 400; }}
.page {{ border-top: 2px solid var(--line); margin-top: 48px; }}
.where {{ color: var(--muted); font-size: 13px; text-transform: uppercase; letter-spacing: .06em; margin: 12px 0 0; }}
@media print {{ .screen {{ display: none; }} body {{ max-width: none; padding: 0; font-size: 11pt; }} .page {{ break-before: page; border: none; }} a {{ color: inherit; text-decoration: none; }} pre {{ white-space: pre-wrap; }} img {{ break-inside: avoid; max-height: 9in; }} }}
</style>
</head>
<body>
<header class="cover">
<h1>Hermetic: the handbook</h1>
<p>Version {version}. Everything in Hermetic's documentation, in one file.<span class="screen"> To make a PDF, print this page from your browser.</span></p>
</header>
<nav aria-label="Contents">
<h2>Contents</h2>
<ol>
{toc}</ol>
</nav>
{body}</body>
</html>
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_renders_with_its_sections() {
        let list = contents();
        assert_eq!(list[0].title, "Getting started");
        assert!(list.len() >= 17);
        for entry in &list {
            let page = page(entry.id).unwrap();
            assert!(page.html.contains("<h1"), "{}", entry.id);
            assert!(!page.headings.is_empty(), "{}", entry.id);
            // Nothing raw gets through: a picture is one compiled in,
            // written into the page. No link is left relative.
            for src in page.html.split("<img src=\"").skip(1) {
                assert!(src.starts_with("data:image/"), "{}", entry.id);
            }
            assert_eq!(
                page.html.matches("<img").count(),
                page.html.matches("<img src=\"data:image/").count(),
                "{}",
                entry.id
            );
            for href in page.html.split("href=\"").skip(1) {
                let href = href.split('"').next().unwrap();
                assert!(
                    href.starts_with("doc:")
                        || href.starts_with('#')
                        || href.starts_with("https://")
                        || href.starts_with("http://"),
                    "{}: {href}",
                    entry.id
                );
            }
        }
        assert!(page("docs/nope.md").is_none());
        assert!(page("../Cargo.toml").is_none());
    }

    #[test]
    fn links_between_pages_land_on_a_heading() {
        // Every doc: link names a page, and its heading exists there.
        for entry in contents() {
            let html = page(entry.id).unwrap().html;
            for href in html.split("href=\"doc:").skip(1) {
                let href = href.split('"').next().unwrap();
                let (id, heading) = href.split_once('#').unwrap_or((href, ""));
                let target = page(id).unwrap_or_else(|| panic!("{}: no page {id}", entry.id));
                assert!(
                    heading.is_empty() || target.headings.iter().any(|h| h.id == heading),
                    "{}: {id} has no section #{heading}",
                    entry.id
                );
            }
        }
    }

    #[test]
    fn links_are_rewritten() {
        let app = |from, to| link(from, to, Links::App);
        assert_eq!(app("README.md", "docs/auth.md"), "doc:docs/auth.md");
        assert_eq!(
            app("docs/stability.md", "test-files.md#variables"),
            "doc:docs/test-files.md#variables"
        );
        assert_eq!(app("docs/auth.md", "../SECURITY.md"), "doc:SECURITY.md");
        assert_eq!(app("docs/auth.md", "#pkce"), "#pkce");
        assert_eq!(
            app("docs/stability.md", "../tests/compat"),
            format!("{REPO}/tree/main/tests/compat")
        );
        assert_eq!(
            app("README.md", "deny.toml"),
            format!("{REPO}/blob/main/deny.toml")
        );
        assert_eq!(app("README.md", "https://nixos.org"), "https://nixos.org");
        let one = |from, to| link(from, to, Links::SingleFile);
        assert_eq!(one("README.md", "docs/auth.md#pkce"), "#docs-auth--pkce");
        assert_eq!(one("docs/auth.md", "#pkce"), "#docs-auth--pkce");
        assert_eq!(
            slug("Collections: a folder of test files"),
            "collections-a-folder-of-test-files"
        );
        assert_eq!(slug("`[test.expect]`"), "testexpect");
    }

    #[test]
    fn pictures_are_inside_the_page() {
        let source = |id: &'static str, markdown: &'static str| Source {
            id,
            title: "Test",
            markdown,
        };
        // A picture's path is from its page; it becomes the picture itself.
        let page = source(
            "docs/user-guide.md",
            "# A\n\n![How a *request* goes](diagrams/send-request.svg)\n",
        );
        for links in [Links::App, Links::SingleFile] {
            let (html, _) = render(&page, links);
            assert!(
                html.contains("<img src=\"data:image/svg+xml;base64,"),
                "{html}"
            );
            assert!(html.contains("alt=\"How a request goes\""), "{html}");
            assert!(!html.contains("diagrams/send-request.svg"), "{html}");
        }
        assert!(
            picture_data("docs/diagrams/send-request.svg")
                .unwrap()
                .len()
                > 1000
        );
        // The same words from another folder name no picture: the alt
        // text stands for it, and nothing points outside the page.
        for markdown in [
            "# A\n\n![A missing picture](diagrams/send-request.svg)\n",
            "# A\n\n![A missing picture](https://example.com/a.png) and more\n",
        ] {
            let (html, _) = render(&source("README.md", markdown), Links::App);
            assert!(!html.contains("<img"), "{html}");
            assert!(html.contains("A missing picture"), "{html}");
        }
        assert_eq!(picture_data("Cargo.toml"), None);
        assert_eq!(picture_data("docs/user-guide.md"), None);
    }

    #[test]
    fn every_picture_is_used_and_every_one_used_is_there() {
        // What the pages show...
        let mut used = BTreeSet::new();
        for source in PAGES {
            for event in Parser::new_ext(source.markdown, Options::ENABLE_TABLES) {
                if let Event::Start(Tag::Image { dest_url, .. }) = event {
                    let path = from_top(source.id, &dest_url);
                    assert!(
                        picture_data(&path).is_some(),
                        "{}: the picture {path} is not in PICTURES",
                        source.id
                    );
                    used.insert(path);
                }
            }
        }
        // ...is what is compiled in, and what is in the folders.
        let listed: BTreeSet<String> = PICTURES.iter().map(|p| p.path.to_string()).collect();
        assert_eq!(used, listed);
        let mut on_disk = BTreeSet::new();
        for dir in ["docs/images", "docs/diagrams"] {
            let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
            for entry in std::fs::read_dir(folder).unwrap() {
                let name = entry.unwrap().file_name().to_string_lossy().into_owned();
                if name.ends_with(".png") || name.ends_with(".svg") {
                    on_disk.insert(format!("{dir}/{name}"));
                }
            }
        }
        assert_eq!(on_disk, listed);
        // Each diagram has the text it is drawn from beside it.
        for path in listed.iter().filter(|p| p.ends_with(".svg")) {
            let text = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(path.replace(".svg", ".puml"));
            assert!(text.exists(), "{path} has no .puml");
        }
        // Small enough to carry in every copy of the program.
        for picture in PICTURES {
            assert!(
                picture.bytes.len() <= 200 * 1024,
                "{} is {} bytes",
                picture.path,
                picture.bytes.len()
            );
        }
    }

    #[test]
    fn a_terminal_gets_words_for_pictures() {
        let page = text("user-guide").unwrap();
        assert!(page.starts_with("# "));
        assert!(page.contains("[Picture: "), "no pictures in the user guide");
        assert!(!page.contains("!["), "a picture's Markdown is left");
        assert!(!page.contains(".png)") && !page.contains(".svg)"));
        // A page with no pictures is as it was written.
        assert_eq!(text("auth").as_deref(), markdown("auth"));
        assert_eq!(text("nope"), None);
    }

    #[test]
    fn search_finds_lines_and_their_sections() {
        let hits = search("graphql errors", 50);
        assert!(!hits.is_empty());
        assert!(
            hits.iter()
                .any(|h| h.id == "docs/test-files.md" && h.heading == "graphql")
        );
        assert!(hits.iter().all(|h| !h.line.contains('`')), "{hits:?}");
        assert!(search("   ", 10).is_empty());
        assert!(search("zzzz-not-a-word", 10).is_empty());
        assert_eq!(search("the", 5).len(), 5);
    }

    #[test]
    fn pages_by_short_name() {
        assert!(markdown("auth").unwrap().starts_with("# "));
        assert_eq!(markdown("Test-Files"), markdown("docs/test-files.md"));
        assert_eq!(markdown("third_party"), markdown("THIRD_PARTY.md"));
        assert!(markdown("readme").is_some());
        assert!(markdown("nope").is_none());
        assert_eq!(
            online("docs/auth.md").unwrap(),
            format!("{REPO}/blob/main/docs/auth.md")
        );
        assert_eq!(online("https://evil.example"), None);
        // Short names are all different.
        let mut names: Vec<String> = contents().iter().map(|e| short_name(e.id)).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), contents().len());
    }

    #[test]
    fn one_file_holds_everything() {
        let html = single_file();
        assert!(html.starts_with("<!doctype html>"));
        for entry in contents() {
            assert!(
                html.contains(&format!("id=\"{}\"", page_anchor(entry.id))),
                "{}",
                entry.id
            );
        }
        // Its own links stay inside it; ids don't clash between pages.
        assert!(html.contains("href=\"#docs-test-files--graphql\""));
        assert!(html.contains("id=\"docs-test-files--graphql\""));
        assert!(!html.contains("href=\"doc:"));
        // Its pictures are inside it too: nothing is fetched.
        assert!(html.contains("<img src=\"data:image/png;base64,"));
        assert!(html.contains("<img src=\"data:image/svg+xml;base64,"));
        for src in html.split(" src=\"").skip(1) {
            assert!(src.starts_with("data:image/"));
        }
        let mut ids: Vec<&str> = html
            .split(" id=\"")
            .skip(1)
            .map(|s| s.split('"').next().unwrap())
            .collect();
        let all = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), all);
        assert!(external_links().iter().any(|l| l.starts_with(REPO)));
    }
}
