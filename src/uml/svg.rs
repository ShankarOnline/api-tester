//! A placed diagram as an SVG picture, drawn by Hermetic itself: it opens
//! in any browser with nothing else installed, and goes into the HTML
//! report as it is.

use std::fmt::Write as _;

use super::layout::{Arrow, CLASS_ROW, Look, Scene, Shape, class_head};

const INK: &str = "#0f172a";
const EDGE: &str = "#334155";
const FAINT: &str = "#94a3b8";

/// Text inside XML, or inside an attribute in double quotes.
pub(crate) fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // Characters XML 1.0 can't hold at all.
            c if (c as u32) < 0x20 && !matches!(c, '\n' | '\r' | '\t') => out.push('\u{FFFD}'),
            c => out.push(c),
        }
    }
    out
}

/// The scene as one SVG document.
pub fn render(scene: &Scene) -> String {
    let (w, h) = (scene.width, scene.height);
    let mut out = String::new();
    // `write!` into a String cannot fail, so its result is dropped.
    let _ = writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" role="img" aria-label="{}" font-family="Helvetica, Arial, sans-serif" font-size="12">"#,
        esc(scene.name)
    );
    // The arrowheads, drawn once and used by every line that has one.
    let _ = writeln!(
        out,
        r#"<defs><marker id="hm-filled" viewBox="0 0 10 10" refX="10" refY="5" markerWidth="8" markerHeight="8" orient="auto"><path d="M0 0L10 5L0 10z" fill="{EDGE}"/></marker><marker id="hm-open" viewBox="0 0 10 10" refX="10" refY="5" markerWidth="8" markerHeight="8" orient="auto"><path d="M0 0L10 5L0 10" fill="none" stroke="{EDGE}" stroke-width="1.5"/></marker></defs>"#
    );
    // A white sheet, so the picture reads on a dark page too.
    let _ = writeln!(out, r##"<rect width="{w}" height="{h}" fill="#ffffff"/>"##);

    // Frames first: they lie behind the lines that cross them.
    for shape in scene.shapes.iter().filter(|s| s.look == Look::Frame) {
        frame(&mut out, shape);
    }
    for line in &scene.lines {
        let stroke = if line.arrow == Arrow::None {
            FAINT
        } else {
            EDGE
        };
        let dash = if line.dashed {
            r#" stroke-dasharray="5 4""#
        } else {
            ""
        };
        let marker = match line.arrow {
            Arrow::None => "",
            Arrow::Filled => r#" marker-end="url(#hm-filled)""#,
            Arrow::Open => r#" marker-end="url(#hm-open)""#,
        };
        let _ = writeln!(
            out,
            r#"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{stroke}"{dash}{marker}/>"#,
            line.x1, line.y1, line.x2, line.y2
        );
        if !line.label.is_empty() {
            // Above the middle of the line, on a white edge of its own
            // so it reads where it crosses another line.
            let _ = writeln!(
                out,
                r##"<text x="{}" y="{}" text-anchor="middle" fill="{INK}" stroke="#ffffff" stroke-width="4" paint-order="stroke">{}</text>"##,
                (line.x1 + line.x2) / 2,
                (line.y1 + line.y2) / 2 - 6,
                esc(&line.label)
            );
        }
    }
    for shape in scene.shapes.iter().filter(|s| s.look != Look::Frame) {
        match shape.look {
            Look::Class => class(&mut out, shape),
            look => boxed(&mut out, shape, look == Look::Note),
        }
    }
    out.push_str("</svg>\n");
    out
}

fn frame(out: &mut String, s: &Shape) {
    // A frame inside another is white, to stand out from it.
    let fill = if s.parent.is_some() {
        "#ffffff"
    } else {
        "#f8fafc"
    };
    let _ = writeln!(
        out,
        r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{fill}" stroke="{FAINT}"/>"#,
        s.x, s.y, s.w, s.h
    );
    let _ = writeln!(
        out,
        r#"<text x="{}" y="{}" font-weight="bold" fill="{INK}">{}</text>"#,
        s.x + 8,
        s.y + 17,
        esc(&s.title.join(" "))
    );
}

fn boxed(out: &mut String, s: &Shape, note: bool) {
    let (fill, stroke) = if note {
        ("#fef9c3", "#ca8a04")
    } else {
        ("#f1f5f9", EDGE)
    };
    let _ = writeln!(
        out,
        r#"<rect x="{}" y="{}" width="{}" height="{}" rx="4" fill="{fill}" stroke="{stroke}"/>"#,
        s.x, s.y, s.w, s.h
    );
    let _ = writeln!(
        out,
        r#"<text x="{}" y="{}" text-anchor="middle" fill="{INK}">{}</text>"#,
        s.x + s.w / 2,
        s.y + s.h / 2 + 4,
        esc(&s.title.join(" "))
    );
}

fn class(out: &mut String, s: &Shape) {
    let head = class_head(s.title.len());
    let _ = writeln!(
        out,
        r##"<rect x="{}" y="{}" width="{}" height="{}" fill="#ffffff" stroke="{EDGE}"/>"##,
        s.x, s.y, s.w, s.h
    );
    let _ = writeln!(
        out,
        r##"<rect x="{}" y="{}" width="{}" height="{head}" fill="#f1f5f9" stroke="{EDGE}"/>"##,
        s.x, s.y, s.w
    );
    let last = s.title.len().saturating_sub(1);
    for (i, line) in s.title.iter().enumerate() {
        // The last line is the class's name; one before it says what
        // kind of thing it is.
        let weight = if i == last {
            r#" font-weight="bold""#
        } else {
            r#" font-style="italic""#
        };
        let _ = writeln!(
            out,
            r#"<text x="{}" y="{}" text-anchor="middle"{weight} fill="{INK}">{}</text>"#,
            s.x + s.w / 2,
            s.y + 19 + 16 * i as i32,
            esc(line)
        );
    }
    for (i, row) in s.rows.iter().enumerate() {
        let _ = writeln!(
            out,
            r#"<text x="{}" y="{}" fill="{INK}">{}</text>"#,
            s.x + 8,
            s.y + head + 16 + CLASS_ROW * i as i32,
            esc(row)
        );
    }
}
