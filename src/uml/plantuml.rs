//! The diagrams as PlantUML text (`.puml`).

use std::fmt::Write as _;

use super::{Diagrams, Role, Step};

/// Text inside a PlantUML label. A `"` would end a quoted name, and a
/// backslash starts an escape like `\n`, so both are replaced; `<` and
/// `>` could read as a tag (`<b>`), and `~` before them says they don't.
fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' => out.push('\''),
            '\\' => out.push('/'),
            '<' => out.push_str("~<"),
            c => out.push(c),
        }
    }
    out
}

fn start(out: &mut String, title: &str) {
    out.push_str("@startuml\n");
    if !title.is_empty() {
        let _ = writeln!(out, "title {}", esc(title));
    }
}

/// A sequence diagram: who sends what to whom, in order.
pub fn sequence(d: &Diagrams) -> String {
    let mut out = String::new();
    start(&mut out, &d.title);
    for (i, p) in d.sequence.participants.iter().enumerate() {
        let word = if p.role == Role::Tester {
            "actor"
        } else {
            "participant"
        };
        let _ = writeln!(out, "{word} \"{}\" as p{i}", esc(&p.name));
    }
    for group in &d.sequence.groups {
        let framed = !group.title.is_empty();
        if framed {
            let _ = writeln!(out, "group {}", esc(&group.title));
        }
        for step in &group.steps {
            match step {
                Step::Message {
                    from,
                    to,
                    text,
                    reply,
                } => {
                    let arrow = if *reply { "-->" } else { "->" };
                    let _ = writeln!(out, "p{from} {arrow} p{to}: {}", esc(text));
                }
                Step::Note { over, text } => {
                    let _ = writeln!(out, "note over p{over}: {}", esc(text));
                }
            }
        }
        if framed {
            out.push_str("end\n");
        }
    }
    out.push_str("@enduml\n");
    out
}

/// A class diagram: the JSON objects, their fields, and which holds
/// which.
pub fn classes(d: &Diagrams) -> String {
    let mut out = String::new();
    start(&mut out, &d.title);
    // A class here is data: no "C" in a circle, no empty methods box.
    out.push_str("hide circle\nhide empty methods\n");
    for class in &d.classes.classes {
        let kind = if class.kind.is_empty() {
            String::new()
        } else {
            format!(" <<{}>>", class.kind)
        };
        let _ = writeln!(out, "class {}{kind} {{", class.name);
        for field in &class.fields {
            // Braces would end the class, and `(` makes a method of it.
            let text: String = field
                .text()
                .chars()
                .filter(|c| !matches!(c, '{' | '}' | '(' | ')'))
                .collect();
            let _ = writeln!(out, "  {}", esc(&text));
        }
        out.push_str("}\n");
    }
    for link in &d.classes.links {
        let many = if link.many { "*" } else { "1" };
        let _ = writeln!(
            out,
            "{} --> \"{many}\" {} : {}",
            d.classes.classes[link.from].name,
            d.classes.classes[link.to].name,
            esc(&link.label)
        );
    }
    out.push_str("@enduml\n");
    out
}

/// A component diagram: Hermetic, each service with its endpoints in
/// groups, and the webhooks coming back.
pub fn components(d: &Diagrams) -> String {
    let c = &d.components;
    let mut out = String::new();
    start(&mut out, &d.title);
    out.push_str("left to right direction\n");
    if c.hermetic {
        out.push_str("component \"Hermetic\" as hermetic\n");
    }
    if !c.hooks.is_empty() {
        out.push_str("component \"Webhook catcher\" as catcher\n");
    }
    for (i, service) in c.services.iter().enumerate() {
        if service.groups.is_empty() {
            let _ = writeln!(out, "component \"{}\" as s{i}", esc(&service.name));
            continue;
        }
        let _ = writeln!(out, "package \"{}\" as s{i} {{", esc(&service.name));
        for (j, group) in service.groups.iter().enumerate() {
            let _ = writeln!(out, "  frame \"{}\" as s{i}g{j} {{", esc(&group.name));
            for (k, endpoint) in group.endpoints.iter().enumerate() {
                let _ = writeln!(
                    out,
                    "    component \"{}\" as s{i}g{j}e{k}",
                    esc(&endpoint.text())
                );
            }
            out.push_str("  }\n");
        }
        out.push_str("}\n");
    }
    for (i, service) in c.services.iter().enumerate() {
        if c.hermetic && !service.groups.is_empty() {
            let _ = writeln!(out, "hermetic --> s{i}");
        }
    }
    for hook in &c.hooks {
        let _ = writeln!(out, "s{} ..> catcher : {}", hook.service, esc(&hook.text));
    }
    out.push_str("@enduml\n");
    out
}
