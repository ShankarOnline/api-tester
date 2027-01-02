//! Placed diagrams as a `.drawio` file, to open and edit in draw.io (the
//! diagrams.net editor): one page per diagram.
//!
//! The file is plain XML, not compressed, so it diffs in git:
//!
//! ```text
//! mxfile > diagram (a page) > mxGraphModel > root > mxCell ...
//! ```
//!
//! Every page starts with the two cells the format wants, `0` (the root)
//! and `1` (the layer everything is on). After them a box is an `mxCell`
//! with `vertex="1"` and a line is one with `edge="1"`; each has an
//! `mxGeometry` saying where it is. Only the plain shapes every copy of
//! the editor has are used (rectangles, lines, text, and the "swimlane"
//! box with a title bar): no shape libraries.

use std::fmt::Write as _;

use super::layout::{Arrow, CLASS_ROW, Look, Scene, class_head};
use super::svg::esc;

/// A label. Cells are written with `html=1`, so the editor reads their
/// text as HTML: it is escaped once for HTML and once more for the XML
/// attribute it sits in (`<` becomes `&amp;lt;`).
fn value(lines: &[String]) -> String {
    lines
        .iter()
        .map(|line| esc(&esc(line)))
        .collect::<Vec<_>>()
        .join("&lt;br&gt;")
}

const TEXT: &str = "fontColor=#0f172a;";

/// A `.drawio` file with a page for each scene.
pub fn render(scenes: &[&Scene]) -> String {
    let mut out = String::from("<mxfile host=\"hermetic\">\n");
    for (page, scene) in scenes.iter().enumerate() {
        let id = scene.name.to_ascii_lowercase().replace(' ', "-");
        // `write!` into a String cannot fail, so its result is dropped.
        let _ = writeln!(out, "  <diagram id=\"{id}\" name=\"{}\">", esc(scene.name));
        out.push_str(
            "    <mxGraphModel dx=\"0\" dy=\"0\" grid=\"1\" gridSize=\"10\" guides=\"1\" tooltips=\"1\" connect=\"1\" arrows=\"1\" fold=\"1\" page=\"0\" pageScale=\"1\" pageWidth=\"850\" pageHeight=\"1100\" math=\"0\" shadow=\"0\">\n      <root>\n        <mxCell id=\"0\"/>\n        <mxCell id=\"1\" parent=\"0\"/>\n",
        );
        // Ids must differ within a page; the page number in front makes
        // them differ across the whole file too.
        let shape_id = |i: usize| format!("p{page}-s{i}");
        let holds_something = |i: usize| scene.shapes.iter().any(|s| s.parent == Some(i));

        // Frames first, so they lie behind the lines; then the lines;
        // then every other box.
        let frames_first = scene
            .shapes
            .iter()
            .enumerate()
            .filter(|(_, s)| s.look == Look::Frame)
            .chain(
                scene
                    .shapes
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.look != Look::Frame),
            );
        let mut wrote_lines = false;
        for (i, shape) in frames_first {
            if shape.look != Look::Frame && !wrote_lines {
                lines(&mut out, scene, page, false);
                wrote_lines = true;
            }
            // A shape inside a frame is placed from the frame's corner.
            let (parent, dx, dy) = match shape.parent {
                Some(p) => (shape_id(p), scene.shapes[p].x, scene.shapes[p].y),
                None => ("1".to_string(), 0, 0),
            };
            let style = match shape.look {
                Look::Box => format!(
                    "rounded=1;whiteSpace=wrap;html=1;fillColor=#f1f5f9;strokeColor=#334155;{TEXT}"
                ),
                Look::Note => format!(
                    "rounded=0;whiteSpace=wrap;html=1;fillColor=#fef9c3;strokeColor=#ca8a04;{TEXT}"
                ),
                Look::Frame => format!(
                    "rounded=0;whiteSpace=wrap;html=1;fillColor={};strokeColor=#94a3b8;verticalAlign=top;align=left;spacingLeft=8;spacingTop=2;fontStyle=1;container={};collapsible=0;{TEXT}",
                    if shape.parent.is_some() {
                        "#ffffff"
                    } else {
                        "#f8fafc"
                    },
                    u8::from(holds_something(i)),
                ),
                // The editor's own class shape: a box with a title bar
                // that stacks the cells inside it, one per field.
                Look::Class => format!(
                    "swimlane;fontStyle=1;align=center;verticalAlign=middle;childLayout=stackLayout;horizontal=1;startSize={};horizontalStack=0;resizeParent=1;resizeParentMax=0;resizeLast=0;collapsible=0;marginBottom=8;whiteSpace=wrap;html=1;fillColor=#f1f5f9;swimlaneFillColor=#ffffff;strokeColor=#334155;{TEXT}",
                    class_head(shape.title.len())
                ),
            };
            let _ = writeln!(
                out,
                "        <mxCell id=\"{}\" value=\"{}\" style=\"{style}\" vertex=\"1\" parent=\"{parent}\">\n          <mxGeometry x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" as=\"geometry\"/>\n        </mxCell>",
                shape_id(i),
                value(&shape.title),
                shape.x - dx,
                shape.y - dy,
                shape.w,
                shape.h
            );
            if shape.look == Look::Class {
                let head = class_head(shape.title.len());
                for (j, row) in shape.rows.iter().enumerate() {
                    let _ = writeln!(
                        out,
                        "        <mxCell id=\"{}-f{j}\" value=\"{}\" style=\"text;strokeColor=none;fillColor=none;align=left;verticalAlign=middle;spacingLeft=8;spacingRight=4;overflow=hidden;rotatable=0;points=[[0,0.5],[1,0.5]];portConstraint=eastwest;whiteSpace=wrap;html=1;{TEXT}\" vertex=\"1\" parent=\"{}\">\n          <mxGeometry y=\"{}\" width=\"{}\" height=\"{CLASS_ROW}\" as=\"geometry\"/>\n        </mxCell>",
                        shape_id(i),
                        value(std::slice::from_ref(row)),
                        shape_id(i),
                        head + CLASS_ROW * j as i32,
                        shape.w
                    );
                }
            }
        }
        if !wrote_lines {
            lines(&mut out, scene, page, false);
        }
        // Lines tied to shapes come after every shape, so the file never
        // names a shape before it has been written.
        lines(&mut out, scene, page, true);
        out.push_str("      </root>\n    </mxGraphModel>\n  </diagram>\n");
    }
    out.push_str("</mxfile>\n");
    out
}

/// The lines of a page: those tied to two shapes (`tied`), or the free
/// ones.
fn lines(out: &mut String, scene: &Scene, page: usize, tied: bool) {
    for (i, line) in scene.lines.iter().enumerate() {
        if line.ends.is_some() != tied {
            continue;
        }
        let mut style = format!("html=1;rounded=0;labelBackgroundColor=#ffffff;{TEXT}");
        style.push_str(match line.arrow {
            Arrow::None => "endArrow=none;strokeColor=#94a3b8;",
            Arrow::Filled => "endArrow=block;endFill=1;strokeColor=#334155;",
            Arrow::Open => "endArrow=open;endFill=0;strokeColor=#334155;",
        });
        if line.dashed {
            style.push_str("dashed=1;");
        }
        let label = value(std::slice::from_ref(&line.label));
        match line.ends {
            // Tied to the two shapes it joins: it leaves and arrives at
            // the same spots on their edges as in the SVG picture, given
            // as parts of the shape's width and height (0 to 1).
            Some((from, to)) => {
                let (a, b) = (&scene.shapes[from], &scene.shapes[to]);
                let part = |at: i32, start: i32, size: i32| {
                    format!("{:.2}", f64::from(at - start) / f64::from(size.max(1)))
                };
                let _ = write!(
                    style,
                    "exitX={};exitY={};exitDx=0;exitDy=0;entryX={};entryY={};entryDx=0;entryDy=0;",
                    part(line.x1, a.x, a.w),
                    part(line.y1, a.y, a.h),
                    part(line.x2, b.x, b.w),
                    part(line.y2, b.y, b.h),
                );
                let _ = writeln!(
                    out,
                    "        <mxCell id=\"p{page}-l{i}\" value=\"{label}\" style=\"{style}\" edge=\"1\" parent=\"1\" source=\"p{page}-s{from}\" target=\"p{page}-s{to}\">\n          <mxGeometry relative=\"1\" as=\"geometry\"/>\n        </mxCell>"
                );
            }
            // Free: from one point to another, its label above it.
            None => {
                style.push_str("verticalAlign=bottom;");
                let _ = writeln!(
                    out,
                    "        <mxCell id=\"p{page}-l{i}\" value=\"{label}\" style=\"{style}\" edge=\"1\" parent=\"1\">\n          <mxGeometry relative=\"1\" as=\"geometry\">\n            <mxPoint x=\"{}\" y=\"{}\" as=\"sourcePoint\"/>\n            <mxPoint x=\"{}\" y=\"{}\" as=\"targetPoint\"/>\n          </mxGeometry>\n        </mxCell>",
                    line.x1, line.y1, line.x2, line.y2
                );
            }
        }
    }
}
