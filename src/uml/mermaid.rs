//! The diagrams as Mermaid text (`.mmd`): GitHub, GitLab and many editors
//! draw it as it is, inside a Markdown code block marked `mermaid`.

use std::fmt::Write as _;

use super::{Diagrams, Role, Step};

/// Text inside a Mermaid label. Mermaid reads `;` as the end of a
/// statement, `#` as the start of a character code and `<` as the start
/// of an HTML tag, so each is written as its character code (`#59;`).
fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '#' => out.push_str("#35;"),
            ';' => out.push_str("#59;"),
            '<' => out.push_str("#lt;"),
            '>' => out.push_str("#gt;"),
            '"' => out.push_str("#quot;"),
            c => out.push(c),
        }
    }
    out
}

/// A field as a class member. Mermaid takes a member with `(` in it for
/// a method, `~` for a generic type, and `*` or `$` at the end for
/// "abstract" or "static", so those are left out; braces would end the
/// class.
fn member(text: &str) -> String {
    let kept: String = text
        .chars()
        .filter(|c| !matches!(c, '(' | ')' | '{' | '}' | '~'))
        .collect();
    esc(kept.trim_end_matches(['*', '$']))
}

/// `sequenceDiagram`: who sends what to whom, in order.
pub fn sequence(d: &Diagrams) -> String {
    let seq = &d.sequence;
    let mut out = String::from("sequenceDiagram\n");
    for (i, p) in seq.participants.iter().enumerate() {
        let word = if p.role == Role::Tester {
            "actor"
        } else {
            "participant"
        };
        // `write!` into a String cannot fail, so its result is dropped.
        let _ = writeln!(out, "    {word} p{i} as {}", esc(&p.name));
    }
    for group in &seq.groups {
        let framed = !group.title.is_empty();
        if framed {
            // Mermaid has no frame with a name of its own, so a tinted
            // box with a note across it stands for one.
            let (first, last) = span(group);
            out.push_str("    rect rgb(241, 245, 249)\n");
            let _ = writeln!(out, "    Note over p{first},p{last}: {}", esc(&group.title));
        }
        for step in &group.steps {
            match step {
                Step::Message {
                    from,
                    to,
                    text,
                    reply,
                } => {
                    let arrow = if *reply { "-->>" } else { "->>" };
                    let _ = writeln!(out, "    p{from}{arrow}p{to}: {}", esc(text));
                }
                Step::Note { over, text } => {
                    let _ = writeln!(out, "    Note over p{over}: {}", esc(text));
                }
            }
        }
        if framed {
            out.push_str("    end\n");
        }
    }
    out
}

/// The leftmost and rightmost participants a group's steps touch.
fn span(group: &super::Group) -> (usize, usize) {
    let mut touched = group.steps.iter().flat_map(|step| match step {
        Step::Message { from, to, .. } => [*from, *to],
        Step::Note { over, .. } => [*over, *over],
    });
    // `fold` walks the numbers once, keeping the least and the greatest.
    let first = touched.next().unwrap_or(0);
    touched.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p)))
}

/// `classDiagram`: the JSON objects, their fields, and which holds which.
pub fn classes(d: &Diagrams) -> String {
    let mut out = String::from("classDiagram\n");
    for class in &d.classes.classes {
        let _ = writeln!(out, "    class {} {{", class.name);
        if !class.kind.is_empty() {
            let _ = writeln!(out, "        <<{}>>", class.kind);
        }
        for field in &class.fields {
            let _ = writeln!(out, "        {}", member(&field.text()));
        }
        out.push_str("    }\n");
    }
    for link in &d.classes.links {
        let many = if link.many { "*" } else { "1" };
        let _ = writeln!(
            out,
            "    {} --> \"{many}\" {} : {}",
            d.classes.classes[link.from].name,
            d.classes.classes[link.to].name,
            member(&link.label)
        );
    }
    out
}

/// `flowchart`: Hermetic, each service with its endpoints in groups, and
/// the webhooks coming back.
pub fn components(d: &Diagrams) -> String {
    let c = &d.components;
    let mut out = String::from("flowchart LR\n");
    if c.hermetic {
        out.push_str("    hermetic[\"Hermetic\"]\n");
    }
    if !c.hooks.is_empty() {
        out.push_str("    catcher[\"Webhook catcher\"]\n");
    }
    for (i, service) in c.services.iter().enumerate() {
        if service.groups.is_empty() {
            // Something that only sends webhooks: a plain box.
            let _ = writeln!(out, "    s{i}[\"{}\"]", esc(&service.name));
            continue;
        }
        let _ = writeln!(out, "    subgraph s{i}[\"{}\"]", esc(&service.name));
        for (j, group) in service.groups.iter().enumerate() {
            let _ = writeln!(out, "        subgraph s{i}g{j}[\"{}\"]", esc(&group.name));
            for (k, endpoint) in group.endpoints.iter().enumerate() {
                let _ = writeln!(
                    out,
                    "            s{i}g{j}e{k}[\"{}\"]",
                    esc(&endpoint.text())
                );
            }
            out.push_str("        end\n");
        }
        out.push_str("    end\n");
    }
    for (i, service) in c.services.iter().enumerate() {
        if c.hermetic && !service.groups.is_empty() {
            let _ = writeln!(out, "    hermetic --> s{i}");
        }
    }
    for hook in &c.hooks {
        let _ = writeln!(
            out,
            "    s{} -. \"{}\" .-> catcher",
            hook.service,
            esc(&hook.text)
        );
    }
    out
}
