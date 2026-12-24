//! Text in SVG artwork. The rasterizer has no fonts, so text elements are
//! replaced by the outlines of their glyphs before it sees them.
use std::{fmt::Write, rc::Rc};

use crate::{
    css::{ComputedStyle, Font},
    html::{Document, Node, NodeId, NodeKind},
};

use super::{Rect, TextMetrics};

/// Supplies the outline and the metrics of a run of text.
pub(crate) type Outliner<'a> = &'a mut dyn FnMut(&Font, &str) -> Option<(Rc<str>, TextMetrics)>;

/// What an element passes down to the text inside it.
#[derive(Clone)]
pub(crate) struct Inherited {
    pub font: Font,
    /// The size of the drawing in user units, for percentages.
    pub size: [f64; 2],
    /// The size of the outermost viewport in CSS pixels.
    pub viewport: [f64; 2],
    pub stroke_width: f64,
    pub even_odd: bool,
    fill: Option<Rc<str>>,
    stroke: Option<Rc<str>>,
    anchor: Option<Rc<str>>,
    baseline: Option<Rc<str>>,
    preserve: bool,
}

pub(super) fn number(value: &str) -> Option<f64> {
    value.trim().parse().ok().filter(|v: &f64| v.is_finite())
}

/// An SVG length in user units.
pub(super) fn length(value: &str, font: &Font, base: f64) -> Option<f64> {
    let value = value.trim();
    let split = value
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_ascii_digit() || *c == '.')
        .map_or(0, |(index, _)| index + 1);
    let scale = match value[split..].trim() {
        "" | "px" => 1.0,
        "em" => font.size,
        "rem" => 16.0,
        "ex" => font.size / 2.0,
        "%" => base / 100.0,
        "pt" => 4.0 / 3.0,
        "pc" => 16.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        _ => return None,
    };
    Some(number(&value[..split])? * scale)
}

fn lengths(node: &Node, name: &str, font: &Font, base: f64) -> Vec<f64> {
    node.attribute(name).map_or_else(Vec::new, |list| {
        list.split(|c: char| c == ',' || c.is_ascii_whitespace())
            .filter(|part| !part.is_empty())
            .map_while(|part| length(part, font, base))
            .collect()
    })
}

impl Inherited {
    pub fn new(node: &Node, style: Option<&ComputedStyle>, size: [f64; 2]) -> Self {
        let root = ComputedStyle::default();
        let mut result = Self {
            font: style.unwrap_or(&root).font.clone(),
            size,
            viewport: size,
            stroke_width: 1.0,
            even_odd: false,
            fill: None,
            stroke: None,
            anchor: None,
            baseline: None,
            preserve: false,
        };
        let view = node.attribute("viewBox").map(|view| {
            view.split(|c: char| c == ',' || c.is_ascii_whitespace())
                .filter(|part| !part.is_empty())
                .filter_map(number)
                .collect::<Vec<_>>()
        });
        if let Some([_, _, width, height]) = view.as_deref() {
            result.size = [*width, *height];
        }
        result.attributes(node, style, style);
        result
    }

    /// The values for the contents of `node`. A style sheet wins over a
    /// presentation attribute, which shows as a change from the parent.
    pub fn child(
        &self,
        node: &Node,
        style: Option<&ComputedStyle>,
        parent: Option<&ComputedStyle>,
    ) -> Self {
        let mut result = self.clone();
        result.attributes(node, style, parent);
        result
    }

    fn attributes(
        &mut self,
        node: &Node,
        style: Option<&ComputedStyle>,
        parent: Option<&ComputedStyle>,
    ) {
        let attribute = |name| node.attribute(name).map(str::trim);
        if let Some(size) = attribute("font-size").and_then(|size| {
            Some(match size {
                "xx-small" => 9.0,
                "x-small" => 10.0,
                "small" => 13.0,
                "medium" => 16.0,
                "large" => 18.0,
                "x-large" => 24.0,
                "xx-large" => 32.0,
                size => length(size, &self.font, self.font.size)?,
            })
        }) {
            self.font.size = size.clamp(0.0, 10_000.0);
        }
        if let Some(family) = attribute("font-family").filter(|family| !family.is_empty()) {
            self.font.family = family.into();
        }
        if let Some(weight) = attribute("font-weight") {
            self.font.weight = match weight {
                "normal" => 400,
                "bold" | "bolder" => 700,
                "lighter" => 300,
                weight => weight.parse().unwrap_or(self.font.weight),
            };
        }
        if let Some(slant) = attribute("font-style") {
            self.font.italic = matches!(slant, "italic" | "oblique");
        }
        if let Some(spacing) = attribute("letter-spacing") {
            self.font.letter_spacing =
                length(spacing, &self.font, self.font.size).unwrap_or_default();
        }
        for (name, slot) in [
            ("text-anchor", &mut self.anchor),
            ("dominant-baseline", &mut self.baseline),
        ] {
            if let Some(value) = attribute(name) {
                *slot = Some(value.into());
            }
        }
        for (name, slot) in [("fill", &mut self.fill), ("stroke", &mut self.stroke)] {
            if let Some(value) = attribute(name) {
                *slot = Some(value.into());
            }
        }
        if let Some(width) =
            attribute("stroke-width").and_then(|width| length(width, &self.font, self.size[0]))
        {
            self.stroke_width = width;
        }
        if let Some(rule) = attribute("fill-rule") {
            self.even_odd = rule == "evenodd";
        }
        if let Some(space) = attribute("xml:space") {
            self.preserve = space == "preserve";
        }
        let (Some(style), Some(parent)) = (style, parent) else {
            return;
        };
        let root = std::ptr::eq(style, parent);
        let same = !root && style.same_svg_attributes(parent);
        let changed = |name: &str| {
            if same {
                return None;
            }
            style.svg_attribute(name).filter(|value| {
                root || parent.svg_attribute(name).as_ref() != Some(value)
            })
        };
        for (name, slot) in [("fill", &mut self.fill), ("stroke", &mut self.stroke)] {
            if let Some(value) = changed(name) {
                *slot = Some(value.into());
            }
        }
        if let Some(width) =
            changed("stroke-width").and_then(|width| length(&width, &self.font, self.size[0]))
        {
            self.stroke_width = width;
        }
        if let Some(rule) = changed("fill-rule") {
            self.even_odd = rule == "evenodd";
        }
        let (own, above) = (&style.font, &parent.font);
        if own.size != above.size {
            self.font.size = own.size;
        }
        if own.family != above.family {
            self.font.family = own.family.clone();
        }
        if own.weight != above.weight {
            self.font.weight = own.weight;
        }
        if own.italic != above.italic {
            self.font.italic = own.italic;
        }
        if own.letter_spacing != above.letter_spacing {
            self.font.letter_spacing = own.letter_spacing;
        }
        self.font.word_spacing = own.word_spacing;
        self.font.web_context = own.web_context;
        for (name, slot) in [
            ("text-anchor", &mut self.anchor),
            ("dominant-baseline", &mut self.baseline),
        ] {
            let value = style.svg_text(name);
            if value.is_some()
                && (slot.is_none() || root || value != parent.svg_text(name))
            {
                *slot = value.map(Into::into);
            }
        }
    }

    pub fn filled(&self) -> bool {
        self.fill.as_deref() != Some("none")
    }

    pub fn stroked(&self) -> bool {
        self.stroke.as_deref().is_some_and(|paint| paint != "none")
    }

    /// How far below the given position the alphabetic baseline lies.
    fn baseline_shift(&self, metrics: TextMetrics) -> f64 {
        match self.baseline.as_deref() {
            Some("middle") => self.font.size * 0.26,
            Some("central") => (metrics.ascent - metrics.descent) / 2.0,
            Some("hanging") => metrics.ascent * 0.8,
            Some("text-before-edge" | "text-top") => metrics.ascent,
            Some("text-after-edge" | "text-bottom" | "ideographic") => -metrics.descent,
            Some("mathematical") => metrics.ascent / 2.0,
            _ => 0.0,
        }
    }
}

/// A character of the text with the position its elements give it.
struct Glyph {
    character: char,
    owner: usize,
    at: [Option<f64>; 2],
    shift: [f64; 2],
}

/// An element inside the text and the values for its characters.
struct Owner {
    parent: Option<usize>,
    id: NodeId,
    inherited: Inherited,
}

struct Collector<'a> {
    document: &'a Document,
    styles: &'a dyn Fn(NodeId) -> Option<&'a ComputedStyle>,
    owners: Vec<Owner>,
    glyphs: Vec<Glyph>,
}

impl Collector<'_> {
    fn add(&mut self, id: NodeId, parent: Option<usize>, inherited: Inherited, depth: usize) {
        if depth >= 32 || self.owners.len() >= 4096 {
            return;
        }
        let node = self.document.node(id);
        let owner = self.owners.len();
        let start = self.glyphs.len();
        let place = ["x", "y"].map(|name| {
            lengths(
                node,
                name,
                &inherited.font,
                inherited.size[usize::from(name == "y")],
            )
        });
        let move_by = ["dx", "dy"].map(|name| {
            lengths(
                node,
                name,
                &inherited.font,
                inherited.size[usize::from(name == "dy")],
            )
        });
        self.owners.push(Owner {
            parent,
            id,
            inherited: inherited.clone(),
        });
        for &child in &node.children {
            let entry = self.document.node(child);
            match &entry.kind {
                NodeKind::Text(text) => {
                    for character in text.chars() {
                        let space = matches!(character, ' ' | '\n' | '\t' | '\r');
                        if space
                            && !inherited.preserve
                            && self.glyphs.last().is_none_or(|last| last.character == ' ')
                        {
                            continue;
                        }
                        self.glyphs.push(Glyph {
                            character: if space { ' ' } else { character },
                            owner,
                            at: [None; 2],
                            shift: [0.0; 2],
                        });
                    }
                }
                NodeKind::Element { .. } if matches!(entry.name(), Some("tspan" | "a")) => {
                    let style = (self.styles)(child);
                    if style.is_some_and(|style| style.display == crate::css::Display::None) {
                        continue;
                    }
                    let inner = inherited.child(entry, style, (self.styles)(id));
                    self.add(child, Some(owner), inner, depth + 1);
                }
                _ => {}
            }
        }
        // The innermost element that lists a position wins.
        for axis in 0..2 {
            for (glyph, &value) in self.glyphs[start..].iter_mut().zip(&place[axis]) {
                glyph.at[axis].get_or_insert(value);
            }
            for (glyph, &value) in self.glyphs[start..].iter_mut().zip(&move_by[axis]) {
                if glyph.shift[axis] == 0.0 {
                    glyph.shift[axis] = value;
                }
            }
        }
    }
}

struct Run {
    owner: usize,
    path: Rc<str>,
    at: [f64; 2],
    metrics: TextMetrics,
}

/// Lay out the characters of a text element in runs of one style.
fn place<'a>(
    document: &'a Document,
    id: NodeId,
    inherited: Inherited,
    styles: &'a dyn Fn(NodeId) -> Option<&'a ComputedStyle>,
    outline: Outliner<'_>,
) -> Option<(Vec<Owner>, Vec<Run>)> {
    let mut collector = Collector {
        document,
        styles,
        owners: Vec::new(),
        glyphs: Vec::new(),
    };
    collector.add(id, None, inherited, 0);
    let Collector {
        owners, mut glyphs, ..
    } = collector;
    if glyphs
        .last()
        .is_some_and(|last| last.character == ' ' && !owners[last.owner].inherited.preserve)
    {
        glyphs.pop();
    }
    let mut runs: Vec<Run> = Vec::new();
    let mut chunk = 0;
    let mut chunk_start = 0.0;
    let mut position = [0.0_f64; 2];
    let anchor = |runs: &mut [Run], start: f64, end: f64| {
        let Some(first) = runs.first() else { return };
        let shift = match owners[first.owner].inherited.anchor.as_deref() {
            Some("middle") => (start - end) / 2.0,
            Some("end") => start - end,
            _ => return,
        };
        for run in runs {
            run.at[0] += shift;
        }
    };
    let mut index = 0;
    while index < glyphs.len() {
        let first = &glyphs[index];
        if first.at != [None; 2] {
            anchor(&mut runs[chunk..], chunk_start, position[0]);
            chunk = runs.len();
            for axis in 0..2 {
                position[axis] = first.at[axis].unwrap_or(position[axis]);
            }
            chunk_start = position[0];
        }
        position[0] += first.shift[0];
        position[1] += first.shift[1];
        let end = glyphs[index + 1..]
            .iter()
            .position(|next| {
                next.owner != first.owner || next.at != [None; 2] || next.shift != [0.0; 2]
            })
            .map_or(glyphs.len(), |offset| index + 1 + offset);
        let text: String = glyphs[index..end].iter().map(|g| g.character).collect();
        let values = &owners[first.owner].inherited;
        let (path, metrics) = outline(&values.font, &text)?;
        runs.push(Run {
            owner: first.owner,
            path,
            at: [position[0], position[1] + values.baseline_shift(metrics)],
            metrics,
        });
        position[0] += metrics.advance;
        index = end;
    }
    anchor(&mut runs[chunk..], chunk_start, position[0]);
    Some((owners, runs))
}

/// The box around the text in its own coordinates, and its total advance.
pub(super) fn extent<'a>(
    document: &'a Document,
    id: NodeId,
    inherited: Inherited,
    styles: &'a dyn Fn(NodeId) -> Option<&'a ComputedStyle>,
    outline: Outliner<'_>,
) -> Option<(Rect, f64)> {
    let (_, runs) = place(document, id, inherited, styles, outline)?;
    let mut area: Option<Rect> = None;
    let mut advance = 0.0;
    for run in &runs {
        advance += run.metrics.advance;
        let cell = Rect {
            x: run.at[0],
            y: run.at[1] - run.metrics.ascent,
            width: run.metrics.advance,
            height: run.metrics.ascent + run.metrics.descent,
        };
        area = Some(area.map_or(cell, |area| area.union(cell)));
    }
    area.map(|area| (area, advance))
}

/// Write the outlines of a text element. `open` writes the start tag of a
/// group with the paint attributes of an element. None leaves the element to
/// the caller.
pub(super) fn write<'a>(
    document: &'a Document,
    id: NodeId,
    inherited: Inherited,
    styles: &'a dyn Fn(NodeId) -> Option<&'a ComputedStyle>,
    outline: Outliner<'_>,
    out: &mut String,
    mut open: impl FnMut(NodeId, &mut String) -> Option<()>,
) -> Option<()> {
    let (owners, runs) = place(document, id, inherited, styles, outline)?;
    open(id, out)?;
    for run in &runs {
        if run.path.is_empty() {
            continue;
        }
        let mut groups = Vec::new();
        let mut owner = run.owner;
        while let Some(parent) = owners[owner].parent {
            groups.push(owners[owner].id);
            owner = parent;
        }
        for &group in groups.iter().rev() {
            open(group, out)?;
        }
        write!(
            out,
            "<path transform=\"translate({:.3} {:.3})\" d=\"{}\"/>",
            run.at[0], run.at[1], run.path
        )
        .ok()?;
        for _ in groups {
            out.push_str("</g>");
        }
    }
    out.push_str("</g>");
    Some(())
}
