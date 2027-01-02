//! Where everything goes: each diagram placed as boxes and lines on a
//! flat sheet (a [`Scene`]), for [`super::svg`] and [`super::drawio`] to
//! write down.
//!
//! The layouts are simple on purpose. A sequence diagram is a column per
//! participant and a row per message; classes stand in rows, a class
//! below the ones that hold it; services are stacked beside Hermetic.
//! All numbers are whole (`i32`), so the same diagram gives the same
//! text on every machine.

use super::{Classes, Components, Sequence, Step};

/// A diagram, placed.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    /// The name of its page in a `.drawio` file.
    pub name: &'static str,
    pub width: i32,
    pub height: i32,
    pub shapes: Vec<Shape>,
    pub lines: Vec<Line>,
}

/// What a box is drawn as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// A box with its text in the middle.
    Box,
    /// A box around other things, with its name at the top left.
    Frame,
    /// A remark.
    Note,
    /// A name at the top, and a row for each field below.
    Class,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub look: Look,
    /// Its name; a class may have two lines (`«response»`, then the name).
    pub title: Vec<String>,
    /// A class's fields.
    pub rows: Vec<String>,
    /// The frame it is inside, as a place in [`Scene::shapes`].
    pub parent: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrow {
    None,
    /// A request.
    Filled,
    /// An answer, or "has a".
    Open,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub x1: i32,
    pub y1: i32,
    pub x2: i32,
    pub y2: i32,
    pub dashed: bool,
    pub arrow: Arrow,
    pub label: String,
    /// The shapes it joins, if it joins two: a `.drawio` file ties the
    /// line to them, so it follows when one is moved.
    pub ends: Option<(usize, usize)>,
}

/// The height of a class's title, by its number of lines.
pub fn class_head(lines: usize) -> i32 {
    14 + 16 * lines as i32
}

/// The height of one field of a class.
pub const CLASS_ROW: i32 = 18;

/// How wide a text is, near enough. There are no font measurements here
/// (the picture is drawn by whatever opens it, in its own font), so this
/// allows 7 pixels a character: a little more than most 12-pixel fonts
/// need, so text doesn't spill out of its box.
pub fn text_width(text: &str) -> i32 {
    text.chars().count() as i32 * 7
}

fn plain(x: i32, y: i32, w: i32, h: i32, look: Look, title: &str) -> Shape {
    Shape {
        x,
        y,
        w,
        h,
        look,
        title: vec![title.to_string()],
        rows: Vec::new(),
        parent: None,
    }
}

/// A column for each participant, a row for each message.
pub fn sequence(seq: &Sequence) -> Scene {
    const MARGIN: i32 = 20;
    const HEAD: i32 = 36;
    const ROW: i32 = 34;
    let n = seq.participants.len();
    let widths: Vec<i32> = seq
        .participants
        .iter()
        .map(|p| (text_width(&p.name) + 24).max(100))
        .collect();
    // gap[i] is the space between the lifelines of i-1 and i: wide
    // enough for the boxes at the top, and for the longest label that
    // must fit between them.
    let mut gap = vec![0; n];
    for i in 1..n {
        gap[i] = (widths[i - 1] + widths[i]) / 2 + 40;
    }
    // How far a note sticks out to the left of the first lifeline and to
    // the right of the last.
    let (mut left, mut right) = (0, 0);
    for step in seq.groups.iter().flat_map(|g| &g.steps) {
        match step {
            Step::Message { from, to, text, .. } => {
                let (a, b) = (*from.min(to), *from.max(to));
                if b > a {
                    // Shared out between the gaps the arrow crosses.
                    let each = (text_width(text) + 30) / (b - a) as i32;
                    for g in &mut gap[a + 1..=b] {
                        *g = (*g).max(each);
                    }
                }
            }
            Step::Note { over, text } => {
                let half = text_width(text) / 2 + 12;
                if *over == 0 {
                    left = left.max(half);
                } else {
                    gap[*over] = gap[*over].max(half + 14);
                }
                if *over + 1 == n {
                    right = right.max(half);
                } else {
                    gap[*over + 1] = gap[*over + 1].max(half + 14);
                }
            }
        }
    }
    // x[i] is where participant i's lifeline is.
    let mut x = vec![0; n];
    for i in 0..n {
        x[i] = if i == 0 {
            MARGIN + 10 + left.max(widths[0] / 2)
        } else {
            x[i - 1] + gap[i]
        };
    }
    let width = match n {
        0 => 2 * MARGIN,
        _ => x[n - 1] + right.max(widths[n - 1] / 2) + MARGIN + 10,
    };

    let mut frames = Vec::new();
    let mut notes = Vec::new();
    let mut arrows = Vec::new();
    let mut y = MARGIN + HEAD + 20;
    for group in &seq.groups {
        let framed = !group.title.is_empty();
        let top = y;
        if framed {
            y += 26;
        }
        for step in &group.steps {
            match step {
                Step::Message {
                    from,
                    to,
                    text,
                    reply,
                } => {
                    arrows.push(Line {
                        x1: x[*from],
                        y1: y + 22,
                        x2: x[*to],
                        y2: y + 22,
                        dashed: *reply,
                        arrow: if *reply { Arrow::Open } else { Arrow::Filled },
                        label: text.clone(),
                        ends: None,
                    });
                    y += ROW;
                }
                Step::Note { over, text } => {
                    let w = text_width(text) + 24;
                    notes.push(plain(x[*over] - w / 2, y + 6, w, 24, Look::Note, text));
                    y += ROW;
                }
            }
        }
        if framed {
            y += 8;
            frames.push(plain(
                MARGIN / 2,
                top,
                width - MARGIN,
                y - top,
                Look::Frame,
                &group.title,
            ));
            y += 14;
        } else {
            y += 6;
        }
    }
    let bottom = y + 6;

    // Frames first, so they are drawn behind everything else.
    let mut shapes = frames;
    for (i, p) in seq.participants.iter().enumerate() {
        shapes.push(plain(
            x[i] - widths[i] / 2,
            MARGIN,
            widths[i],
            HEAD,
            Look::Box,
            &p.name,
        ));
    }
    shapes.extend(notes);
    let mut lines: Vec<Line> = x
        .iter()
        .map(|&at| Line {
            x1: at,
            y1: MARGIN + HEAD,
            x2: at,
            y2: bottom,
            dashed: true,
            arrow: Arrow::None,
            label: String::new(),
            ends: None,
        })
        .collect();
    lines.extend(arrows);
    Scene {
        name: "Sequence",
        width,
        height: bottom + MARGIN,
        shapes,
        lines,
    }
}

/// Classes side by side, each with the classes it holds below it.
pub fn classes(model: &Classes) -> Scene {
    const MARGIN: i32 = 20;
    const WIDEST: i32 = 1200;
    /// The space between two classes side by side, and between a class
    /// and the ones below it.
    const GAP: i32 = 40;
    const DROP: i32 = 56;
    let n = model.classes.len();
    let mut shapes: Vec<Shape> = model
        .classes
        .iter()
        .map(|class| {
            let mut title = Vec::new();
            if !class.kind.is_empty() {
                title.push(format!("«{}»", class.kind));
            }
            title.push(class.name.clone());
            let rows: Vec<String> = class.fields.iter().map(super::Field::text).collect();
            // The name is in bold, which is wider: 8 pixels a character.
            let widest = title
                .iter()
                .map(|t| t.chars().count() as i32 * 8)
                .chain(rows.iter().map(|t| text_width(t)))
                .max()
                .unwrap_or(0);
            Shape {
                x: 0,
                y: 0,
                w: (widest + 24).max(120),
                h: class_head(title.len()) + rows.len() as i32 * CLASS_ROW + 8,
                look: Look::Class,
                title,
                rows,
                parent: None,
            }
        })
        .collect();

    // How deep each class is: one more than the deepest class holding
    // it. Going round at most `n` times (and never deeper than `n`)
    // ends even if two classes hold each other.
    let mut depth = vec![0usize; n];
    for _ in 0..n {
        let mut changed = false;
        for link in &model.links {
            let below = depth[link.from] + 1;
            if link.from != link.to && depth[link.to] < below && below < n {
                depth[link.to] = below;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    // Each class that is held stands under one holder: the first that
    // is less deep than it (so no class is ever under itself). Its
    // other holders reach it with a longer line.
    let mut under: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut held = vec![false; n];
    for link in &model.links {
        if !held[link.to] && depth[link.from] < depth[link.to] {
            held[link.to] = true;
            under[link.from].push(link.to);
        }
    }

    // A class with everything under it is a block: the class on top, in
    // the middle, and the blocks of what it holds side by side below.
    // `width_of` measures a block; `place` puts it at a spot. Both call
    // themselves for the classes below, which is why they are functions
    // (`fn`) and not closures: a closure can't call itself.
    fn width_of(i: usize, shapes: &[Shape], under: &[Vec<usize>]) -> i32 {
        let below: i32 = under[i]
            .iter()
            .map(|&c| width_of(c, shapes, under) + GAP)
            .sum();
        shapes[i].w.max(below - GAP)
    }
    fn place(i: usize, x: i32, y: i32, shapes: &mut [Shape], under: &[Vec<usize>]) {
        let w = width_of(i, shapes, under);
        shapes[i].x = x + (w - shapes[i].w) / 2;
        shapes[i].y = y;
        let below: i32 = under[i]
            .iter()
            .map(|&c| width_of(c, shapes, under) + GAP)
            .sum::<i32>()
            - GAP;
        let mut cx = x + (w - below) / 2;
        for &c in &under[i] {
            place(c, cx, y + shapes[i].h + DROP, shapes, under);
            cx += width_of(c, shapes, under) + GAP;
        }
    }
    fn bottom_of(i: usize, shapes: &[Shape], under: &[Vec<usize>]) -> i32 {
        under[i]
            .iter()
            .map(|&c| bottom_of(c, shapes, under))
            .max()
            .unwrap_or(0)
            .max(shapes[i].y + shapes[i].h)
    }

    // The blocks side by side; a row that would get too wide goes on
    // below.
    let (mut x, mut y, mut row_bottom) = (MARGIN, MARGIN, MARGIN);
    for i in (0..n).filter(|&i| !held[i]) {
        let w = width_of(i, &shapes, &under);
        if x > MARGIN && x + w > WIDEST {
            x = MARGIN;
            y = row_bottom + DROP;
        }
        place(i, x, y, &mut shapes, &under);
        row_bottom = row_bottom.max(bottom_of(i, &shapes, &under));
        x += w + GAP;
    }
    let width = shapes.iter().map(|s| s.x + s.w).max().unwrap_or(0);
    let height = shapes.iter().map(|s| s.y + s.h).max().unwrap_or(0) + MARGIN;

    let lines = model
        .links
        .iter()
        .filter(|link| link.from != link.to)
        .map(|link| {
            let (a, b) = (&shapes[link.from], &shapes[link.to]);
            // From the bottom of one to the top of the other when there is
            // room between them for a line and its label; from side to
            // side when they stand next to each other.
            let (x1, y1, x2, y2) = if b.y >= a.y + a.h + 30 {
                (a.x + a.w / 2, a.y + a.h, b.x + b.w / 2, b.y)
            } else if b.y + b.h + 30 <= a.y {
                (a.x + a.w / 2, a.y, b.x + b.w / 2, b.y + b.h)
            } else if b.x > a.x {
                (a.x + a.w, a.y + a.h / 2, b.x, b.y + b.h / 2)
            } else {
                (a.x, a.y + a.h / 2, b.x + b.w, b.y + b.h / 2)
            };
            Line {
                x1,
                y1,
                x2,
                y2,
                dashed: false,
                arrow: Arrow::Open,
                label: if link.many {
                    format!("{} *", link.label)
                } else {
                    link.label.clone()
                },
                ends: Some((link.from, link.to)),
            }
        })
        .collect();
    Scene {
        name: "Data model",
        width: width + MARGIN,
        height,
        shapes,
        lines,
    }
}

/// Hermetic (and its webhook catcher) on the left, the services stacked
/// on the right, each with its endpoints in groups.
pub fn components(model: &Components) -> Scene {
    const MARGIN: i32 = 20;
    const LEFT: i32 = 130;
    let mut shapes: Vec<Shape> = Vec::new();
    let mut lines = Vec::new();

    let mut y = MARGIN;
    let mut hermetic = None;
    if model.hermetic {
        hermetic = Some(shapes.len());
        shapes.push(plain(MARGIN, y, LEFT, 40, Look::Box, "Hermetic"));
        y += 40 + 40;
    }
    let mut catcher = None;
    if !model.hooks.is_empty() {
        catcher = Some(shapes.len());
        shapes.push(plain(MARGIN, y, LEFT, 40, Look::Box, "Webhook catcher"));
        y += 40 + 40;
    }
    let left_bottom = y - 40;

    // The webhooks of each service, on one line.
    let hooks_of = |service: usize| -> String {
        model
            .hooks
            .iter()
            .filter(|h| h.service == service)
            .map(|h| h.text.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let widest_hook = (0..model.services.len())
        .map(|i| text_width(&hooks_of(i)))
        .max()
        .unwrap_or(0);
    let x0 = MARGIN + LEFT + (widest_hook + 40).max(120);

    let mut y = MARGIN;
    let mut width = x0;
    for (i, service) in model.services.iter().enumerate() {
        let at = shapes.len();
        if service.groups.is_empty() {
            let w = (text_width(&service.name) + 24).max(120);
            shapes.push(plain(x0, y, w, 40, Look::Box, &service.name));
            width = width.max(x0 + w);
            y += 40 + 24;
        } else {
            // Every group in a service is as wide as its widest.
            let inner = service
                .groups
                .iter()
                .flat_map(|g| {
                    g.endpoints
                        .iter()
                        .map(|e| text_width(&e.text()) + 20 + 20)
                        .chain([text_width(&g.name) + 24])
                })
                .max()
                .unwrap_or(0)
                .max(text_width(&service.name))
                .max(140);
            let w = inner + 24;
            let top = y;
            shapes.push(plain(x0, top, w, 0, Look::Frame, &service.name));
            y += 30;
            for group in &service.groups {
                let frame = shapes.len();
                let h = 28 + group.endpoints.len() as i32 * 34 + 4;
                let mut shape = plain(x0 + 12, y, inner, h, Look::Frame, &group.name);
                shape.parent = Some(at);
                shapes.push(shape);
                for (k, endpoint) in group.endpoints.iter().enumerate() {
                    let mut shape = plain(
                        x0 + 22,
                        y + 28 + k as i32 * 34,
                        inner - 20,
                        28,
                        Look::Box,
                        &endpoint.text(),
                    );
                    shape.parent = Some(frame);
                    shapes.push(shape);
                }
                y += h + 10;
            }
            y += 2;
            shapes[at].h = y - top;
            width = width.max(x0 + w);
            y += 24;
            if let Some(from) = hermetic {
                let a = &shapes[from];
                let s = &shapes[at];
                let mid = a.y + a.h / 2;
                lines.push(Line {
                    x1: a.x + a.w,
                    y1: mid,
                    x2: s.x,
                    y2: mid.clamp(s.y + 16, s.y + s.h - 16),
                    dashed: false,
                    arrow: Arrow::Filled,
                    label: String::new(),
                    ends: Some((from, at)),
                });
            }
        }
        let hooks = hooks_of(i);
        if let Some(to) = catcher
            && !hooks.is_empty()
        {
            let c = &shapes[to];
            let s = &shapes[at];
            let mid = c.y + c.h / 2;
            lines.push(Line {
                x1: s.x,
                y1: mid.clamp(s.y + 16, s.y + s.h - 16),
                x2: c.x + c.w,
                y2: mid,
                dashed: true,
                arrow: Arrow::Open,
                label: hooks,
                ends: Some((at, to)),
            });
        }
    }
    Scene {
        name: "Overview",
        width: width + MARGIN,
        height: (y - 24).max(left_bottom) + MARGIN,
        shapes,
        lines,
    }
}
