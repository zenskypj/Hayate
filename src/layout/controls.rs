//! Sizes and native appearance of form controls.
//!
//! The boxes themselves come from default.css. This module supplies natural
//! content sizes and draws the parts inside a box while its `appearance`
//! is native. Measurements follow the desktop rendering of Chrome.
use crate::{
    css::{BorderStyle, BoxSizing, Color, ComputedStyle, Display, Length, Position, Size},
    html::{
        Node, NodeId,
        forms::{self, Input},
    },
};

use super::{
    BoxPaint, Content, Edges, Engine, Fragment, FragmentKind, Fragments, Rect, Space, TextMeasurer,
    inline,
};

/// Space around the label of a native drop-down list, including its arrow.
const SELECT_INSET: [f64; 2] = [4.0, 17.0];
const FILE_GAP: f64 = 4.0;
const DATE_ICON: f64 = 22.0;

/// Every element that shrinks to its natural width even as a block.
pub(super) fn is_control(node: &Node) -> bool {
    forms::is_html(node, "button")
        || forms::is_html(node, "select")
        || forms::is_html(node, "progress")
        || forms::is_html(node, "meter")
        || forms::input(node).is_some()
}

/// Whether the contents of a taller box are centered vertically.
pub(super) fn centers_contents(node: &Node, style: &ComputedStyle) -> bool {
    if forms::is_html(node, "button") {
        return !matches!(
            style.display,
            Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid
        );
    }
    forms::is_dropdown(node)
        || !matches!(
            forms::input(node),
            None | Some(Input::Textarea | Input::Hidden | Input::Checkbox | Input::Radio)
        )
}

/// Whether the height comes from the control's font alone. A value in a
/// taller fallback font must not make the control grow.
pub(super) fn fixed_height(node: &Node) -> bool {
    forms::is_html(node, "select")
        || match forms::input(node) {
            Some(Input::Textarea | Input::Password) => true,
            Some(Input::Text) => date_hint(kind(node)).is_none(),
            _ => false,
        }
}

fn kind(node: &Node) -> &'static str {
    forms::input_type(node.attribute("type"))
}

fn date_hint(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "date" => crate::ui!("年/月/日", "mm/dd/yyyy"),
        "month" => crate::ui!("年/月", "mm/yyyy"),
        "week" => crate::ui!("年、第--週", "Week --, ----"),
        "time" => "--:--",
        "datetime-local" => crate::ui!("年/月/日 --:--", "mm/dd/yyyy --:--"),
        _ => return None,
    })
}

/// The label of `<input type=button>` and `<input type=reset>`.
pub(super) fn button_label(node: &Node) -> Option<&str> {
    if !forms::is_html(node, "input") {
        return None;
    }
    match kind(node) {
        "submit" => Some(
            node.attribute("value")
                .unwrap_or(crate::ui!("送信", "Submit")),
        ),
        "reset" => Some(
            node.attribute("value")
                .unwrap_or(crate::ui!("リセット", "Reset")),
        ),
        "button" => Some(node.attribute("value").unwrap_or("")),
        _ => None,
    }
}

fn number(node: &Node, name: &str) -> Option<f64> {
    node.attribute(name)?
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

struct Palette {
    accent: Color,
    mark: Color,
    field: Color,
    border: Color,
    track: Color,
    face: Color,
}

impl Palette {
    fn new(style: &ComputedStyle, disabled: bool) -> Self {
        let dark = style.color_scheme.is_dark();
        let gray = |light: u8, night: u8| {
            let value = if dark { night } else { light };
            Color(value, value, value, 255)
        };
        let border = gray(118, 133);
        if disabled {
            let border = gray(203, 100);
            return Self {
                accent: border,
                mark: gray(255, 40),
                field: gray(248, 50),
                border,
                track: gray(240, 60),
                face: gray(245, 60),
            };
        }
        let accent = style.accent_color().unwrap_or(if dark {
            Color(153, 200, 255, 255)
        } else {
            Color(0, 117, 255, 255)
        });
        let luminance =
            0.299 * f64::from(accent.0) + 0.587 * f64::from(accent.1) + 0.114 * f64::from(accent.2);
        Self {
            accent,
            mark: if luminance > 170.0 {
                Color::BLACK
            } else {
                Color::WHITE
            },
            field: gray(255, 59),
            border,
            track: gray(239, 59),
            face: gray(239, 107),
        }
    }
}

struct Part {
    rect: Rect,
    fill: Color,
    border: Option<Color>,
    radius: f64,
}

impl Part {
    fn new(x: f64, y: f64, width: f64, height: f64, fill: Color) -> Self {
        Self {
            rect: Rect {
                x,
                y,
                width: width.max(0.0),
                height: height.max(0.0),
            },
            fill,
            border: None,
            radius: 0.0,
        }
    }

    fn border(mut self, color: Color) -> Self {
        self.border = Some(color);
        self
    }

    fn radius(mut self, radius: f64) -> Self {
        self.radius = radius;
        self
    }

    fn fragment(self, id: NodeId, style: &ComputedStyle) -> Fragment {
        let width = if self.border.is_some() { 1.0 } else { 0.0 };
        let mut borders = style.border;
        for border in &mut borders {
            border.style = BorderStyle::Solid;
            border.color = Some(self.border.unwrap_or(Color::TRANSPARENT));
        }
        let mut paint = BoxPaint::new(self.fill, borders, [width; 4], style.color, false);
        paint.radius = [[Length::px(self.radius); 2]; 4];
        Fragment {
            node: Some(id),
            generated: None,
            pointer_events: false,
            cursor: style.cursor,
            rect: self.rect,
            kind: FragmentKind::Box(paint),
            children: Fragments::new(),
        }
    }
}

impl<M: TextMeasurer> Engine<'_, M> {
    fn label_width(&mut self, style: &ComputedStyle, text: &str) -> f64 {
        let text = style.text_transform.transform(text);
        self.measure.measure(&style.font, &text).advance.ceil()
    }

    /// Natural content width of a control whose width comes from its own
    /// attributes or labels. None for everything sized by CSS or children.
    pub(super) fn control_width(&mut self, id: NodeId, style: &ComputedStyle) -> Option<f64> {
        let node = self.document.node(id);
        if let Some(label) = button_label(node) {
            return Some(self.label_width(style, label));
        }
        if forms::is_html(node, "select") {
            let dropdown = forms::is_dropdown(node);
            let options = forms::select_options(self.document, id);
            let mut widest = 0.0_f64;
            for option in options.into_iter().take(512) {
                let label = forms::option_label(self.document, option);
                widest = widest.max(self.label_width(style, &label));
            }
            return Some(
                widest
                    + if !dropdown {
                        self.label_width(style, "✓ ") + 15.0
                    } else if style.native_appearance() {
                        SELECT_INSET[0] + SELECT_INSET[1]
                    } else {
                        0.0
                    },
            );
        }
        match forms::input(node)? {
            Input::Textarea => {
                let columns = number(node, "cols")
                    .filter(|&columns| (1.0..=10_000.0).contains(&columns))
                    .unwrap_or(20.0)
                    .floor();
                Some((columns * self.measure.measure(&style.font, "0").advance).ceil() + 15.0)
            }
            Input::File => {
                let text = self.file_label(id);
                let caption = crate::ui!("ファイルを選択", "Choose File");
                if let Some(face) = self.placeholders.get(&id).cloned() {
                    let edges = Self::edges(&face, 0.0);
                    return Some(
                        self.label_width(&face, caption)
                            + edges.horizontal()
                            + edges.margin(1)
                            + edges.margin(3)
                            + self.label_width(style, &text),
                    );
                }
                let button = self.label_width(style, caption);
                Some(button + 16.0 + FILE_GAP + self.label_width(style, &text))
            }
            Input::Text | Input::Password => {
                if let Some(hint) = date_hint(kind(node)) {
                    let digits = hint
                        .replace(['年', '-'], "0")
                        .replace(['月', '日'], "00")
                        .replace("0/00", "0000/00");
                    return Some(
                        self.label_width(style, &digits)
                            .max(self.label_width(style, hint))
                            + DATE_ICON,
                    );
                }
                let columns = forms::input_size(node);
                let character = self.measure.measure(&style.font, "0").advance;
                Some((f64::from(columns) * character).ceil())
            }
            _ => None,
        }
    }

    /// Minimum content height that does not depend on the control's value.
    pub(super) fn control_height(&mut self, id: NodeId, style: &ComputedStyle) -> Option<f64> {
        let node = self.document.node(id);
        let rows = match forms::input(node) {
            Some(Input::Textarea) => number(node, "rows")
                .filter(|&rows| (1.0..=10_000.0).contains(&rows))
                .unwrap_or(2.0)
                .floor(),
            Some(Input::Checkbox | Input::Radio | Input::Hidden) => return None,
            Some(Input::Other) if button_label(node).is_none() => return None,
            Some(_) => 1.0,
            None if forms::is_html(node, "select") => {
                if forms::is_dropdown(node) {
                    1.0
                } else {
                    f64::from(forms::select_display_size(node)).clamp(1.0, 1000.0)
                }
            }
            None => return None,
        };
        let metrics = self.measure.measure(&style.font, "M");
        // A native drop-down list keeps a pixel above and below its label.
        let inset = if forms::is_dropdown(node) && style.native_appearance() {
            2.0
        } else {
            0.0
        };
        Some(rows * inline::line_metrics(style, metrics).1 + inset)
    }

    /// The baseline of a control on the surrounding line. Unlike other
    /// inline blocks, a control that clips its contents still aligns by its
    /// text, and an empty text field aligns as if it had some.
    pub(super) fn control_baseline(
        &mut self,
        id: NodeId,
        style: &ComputedStyle,
        item: &super::ElementBox,
    ) -> Option<f64> {
        let node = self.document.node(id);
        let height = item.fragment.rect.height;
        let edge = height + item.edges.margin(2);
        let text = |fragment: &Fragment| {
            inline::last_baseline(fragment).map(|baseline| fragment.rect.y + baseline)
        };
        let children = &item.fragment.children;
        if forms::is_html(node, "button") {
            return children
                .iter()
                .rev()
                .find_map(text)
                .or(Some(height - item.edges.frame(2)));
        }
        if forms::is_html(node, "select") {
            // The label precedes the arrow, whose font may differ.
            return if forms::is_dropdown(node) {
                children.iter().find_map(text)
            } else {
                Some(edge)
            };
        }
        match forms::input(node)? {
            // These rest on the baseline without their bottom margin.
            Input::Checkbox | Input::Radio => Some(height),
            Input::Textarea => Some(edge),
            Input::Text | Input::Password => {
                if let Some(baseline) = children.iter().rev().find_map(text) {
                    return Some(baseline);
                }
                let metrics = self.measure.measure(&style.font, "M");
                let (baseline, line) = inline::line_metrics(style, metrics);
                let room = height - item.edges.frame(0) - item.edges.frame(2);
                Some(item.edges.frame(0) + (room - line) / 2.0 + baseline)
            }
            _ => children.iter().rev().find_map(text),
        }
    }

    pub(super) fn file_label(&self, id: NodeId) -> String {
        let files = self.forms.files(id);
        if files.is_empty() {
            crate::ui!("選択されていません", "No file chosen").into()
        } else {
            files
                .iter()
                .map(|file| file.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        }
    }

    /// The text shown for a date or time field, unless it is being edited.
    pub(super) fn date_label(&self, id: NodeId, value: &str) -> Option<String> {
        let node = self.document.node(id);
        let hint = date_hint(kind(node))?;
        if self.forms.focus == Some(id) {
            return None;
        }
        Some(if value.is_empty() {
            hint.to_owned()
        } else {
            match kind(node) {
                "date" | "month" | "datetime-local" => value.replace('-', "/").replace('T', " "),
                _ => value.to_owned(),
            }
        })
    }

    pub(super) fn dropdown_contents(
        &mut self,
        id: NodeId,
        label: &str,
        style: &ComputedStyle,
        space: Space,
    ) -> Content {
        let native = style.native_appearance();
        let [left, right] = if native { SELECT_INSET } else { [0.0; 2] };
        let mut content = self.control_text(
            id,
            label,
            style,
            Space {
                width: (space.width - left - right).max(0.0),
                ..space
            },
        );
        for fragment in &mut content.fragments {
            fragment.rect.x += left;
        }
        if native && style.visible {
            let mut arrow = self.control_text(id, "▾", style, space);
            for fragment in &mut arrow.fragments {
                fragment.rect.x = if style.right_to_left {
                    2.0
                } else {
                    space.width - fragment.rect.width - 3.0
                };
            }
            content.fragments.append(&mut arrow.fragments);
        }
        content
    }

    pub(super) fn file_contents(
        &mut self,
        id: NodeId,
        style: &ComputedStyle,
        space: Space,
    ) -> Content {
        let caption = crate::ui!("ファイルを選択", "Choose File");
        if let Some(face) = self.placeholders.get(&id).cloned() {
            return self.styled_file_contents(id, caption, &face, style, space);
        }
        let mut button = self.control_text(id, caption, style, space);
        let width = self.label_width(style, caption) + 16.0;
        let palette = Palette::new(style, forms::disabled(self.document, id));
        let height = button.height + 6.0;
        let text = self.file_label(id);
        let mut label = self.control_text(id, &text, style, space);
        for fragment in &mut button.fragments {
            fragment.rect.x = 8.0;
            fragment.rect.y += 3.0;
        }
        for fragment in &mut label.fragments {
            fragment.rect.x = width + FILE_GAP;
            fragment.rect.y += 3.0;
        }
        let mut fragments = Vec::new();
        if style.visible {
            fragments.push(
                Part::new(0.0, 0.0, width, height, palette.face)
                    .border(palette.border)
                    .radius(3.0)
                    .fragment(id, style),
            );
        }
        fragments.append(&mut button.fragments);
        fragments.append(&mut label.fragments);
        Content { fragments, height }
    }

    /// A file input whose page styles `::file-selector-button`.
    fn styled_file_contents(
        &mut self,
        id: NodeId,
        caption: &str,
        face: &ComputedStyle,
        style: &ComputedStyle,
        space: Space,
    ) -> Content {
        let edges = Self::edges(face, space.width);
        let mut button = self.control_text(id, caption, face, space);
        let border_box = face.box_sizing != BoxSizing::Content;
        let sized = |size: Size, natural: f64, frame: f64, base: Option<f64>| {
            size.definite(base).map_or(natural + frame, |size| {
                if border_box {
                    size.max(frame)
                } else {
                    size + frame
                }
            })
        };
        let natural = self.label_width(face, caption);
        let width = sized(face.width, natural, edges.horizontal(), Some(space.width));
        let height = sized(face.height, button.height, edges.vertical(), space.height);
        let text = self.file_label(id);
        let mut label = self.control_text(id, &text, style, space);
        let (top, left) = (edges.margin(0), edges.margin(3));
        let outer = height + top + edges.margin(2);
        let line = outer.max(label.height);
        let top = top + (line - outer) / 2.0;
        let inset = (width - edges.horizontal() - natural).max(0.0) / 2.0;
        for fragment in &mut button.fragments {
            // The text was aligned within the whole control.
            fragment.rect.x = left + edges.frame(3) + inset;
            fragment.rect.y +=
                top + edges.frame(0) + (height - edges.vertical() - button.height) / 2.0;
        }
        for fragment in &mut label.fragments {
            fragment.rect.x = left + width + edges.margin(1);
            fragment.rect.y += (line - label.height) / 2.0;
        }
        let mut fragments = Vec::new();
        if face.visible && style.visible {
            let mut paint = BoxPaint::new(
                face.background,
                face.border,
                edges.border,
                face.color,
                false,
            );
            paint.padding = edges.padding;
            paint.radius = face.radius;
            paint.shadows.clone_from(&face.box_shadows);
            paint.gradient = face.background_image.clone();
            fragments.push(Fragment {
                node: Some(id),
                generated: None,
                pointer_events: false,
                cursor: face.cursor,
                rect: Rect {
                    x: left,
                    y: top,
                    width,
                    height,
                },
                kind: FragmentKind::Box(paint),
                children: Fragments::new(),
            });
            fragments.append(&mut button.fragments);
        }
        fragments.append(&mut label.fragments);
        Content {
            fragments,
            height: line,
        }
    }

    /// Controls drawn entirely by the browser. An author who sets
    /// `appearance: none` gets the plain box instead.
    pub(super) fn native_contents(
        &mut self,
        id: NodeId,
        style: &ComputedStyle,
        space: Space,
    ) -> Option<Content> {
        let node = self.document.node(id);
        let name = node.name()?;
        let kind = match name {
            "input" if forms::is_html(node, "input") => kind(node),
            "progress" | "meter" if forms::is_html(node, name) => {
                if name == "meter" {
                    "meter"
                } else {
                    "progress"
                }
            }
            _ => return None,
        };
        if !matches!(
            kind,
            "checkbox" | "radio" | "range" | "color" | "progress" | "meter"
        ) {
            return None;
        }
        let (width, height) = (space.width, space.height.unwrap_or(0.0));
        let mut content = Content {
            fragments: Vec::new(),
            height,
        };
        if !style.visible || !style.native_appearance() && kind != "color" {
            return Some(content);
        }
        let palette = Palette::new(style, forms::disabled(self.document, id));
        let mut parts = Vec::new();
        match kind {
            "checkbox" | "radio" => {
                let size = width.min(height);
                let (x, y) = ((width - size) / 2.0, (height - size) / 2.0);
                let checked = self.forms.checked(self.document, id);
                let mixed = kind == "checkbox" && self.forms.indeterminate.contains(&id);
                if kind == "radio" {
                    parts.push(
                        Part::new(x, y, size, size, palette.field)
                            .border(if checked {
                                palette.accent
                            } else {
                                palette.border
                            })
                            .radius(size / 2.0),
                    );
                    if checked {
                        let dot = size * 8.0 / 13.0;
                        let inset = (size - dot) / 2.0;
                        parts.push(
                            Part::new(x + inset, y + inset, dot, dot, palette.accent)
                                .radius(dot / 2.0),
                        );
                    }
                } else if checked || mixed {
                    parts.push(Part::new(x, y, size, size, palette.accent).radius(size * 0.18));
                    if mixed {
                        let bar = (size * 0.15).max(1.0);
                        parts.push(Part::new(
                            x + size * 0.23,
                            y + (size - bar) / 2.0,
                            size * 0.54,
                            bar,
                            palette.mark,
                        ));
                    } else {
                        let mut mark = style.clone();
                        mark.color = palette.mark;
                        mark.font.size = size * 0.92;
                        mark.font.weight = 700;
                        mark.right_to_left = false;
                        let mut tick = self.control_text(id, "✓", &mark, space);
                        content
                            .fragments
                            .extend(parts.drain(..).map(|part| part.fragment(id, style)));
                        for fragment in &mut tick.fragments {
                            fragment.pointer_events = false;
                            fragment.rect.x = x + (size - fragment.rect.width) / 2.0;
                            fragment.rect.y = y + (size - fragment.rect.height) / 2.0;
                        }
                        content.fragments.append(&mut tick.fragments);
                    }
                } else {
                    parts.push(
                        Part::new(x, y, size, size, palette.field)
                            .border(palette.border)
                            .radius(size * 0.18),
                    );
                }
            }
            "range" => {
                let position = self.range_position(id);
                let thumb = 16.0_f64.min(height.max(1.0));
                let start = (width - thumb).max(0.0)
                    * if style.right_to_left {
                        1.0 - position
                    } else {
                        position
                    };
                let top = (height - 6.0) / 2.0;
                parts.push(
                    Part::new(0.0, top, width, 6.0, palette.track)
                        .border(palette.border)
                        .radius(3.0),
                );
                let (left, filled) = if style.right_to_left {
                    (start + thumb / 2.0, width - start - thumb / 2.0)
                } else {
                    (0.0, start + thumb / 2.0)
                };
                parts.push(Part::new(left, top, filled, 6.0, palette.accent).radius(3.0));
                parts.push(
                    Part::new(start, (height - thumb) / 2.0, thumb, thumb, palette.accent)
                        .radius(thumb / 2.0),
                );
            }
            "color" => {
                let value = self.forms.value(self.document, id);
                let color = u32::from_str_radix(value.trim_start_matches('#'), 16)
                    .map_or(Color::BLACK, |rgb| {
                        Color((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255)
                    });
                parts.push(
                    Part::new(2.0, 4.0, width - 4.0, height - 8.0, color)
                        .border(Color(119, 119, 119, 255)),
                );
            }
            _ => {
                let max = number(node, "max").filter(|&max| kind == "meter" || max > 0.0);
                let min = if kind == "meter" {
                    number(node, "min").unwrap_or(0.0)
                } else {
                    0.0
                };
                let max = max.unwrap_or(1.0).max(min);
                let value = number(node, "value").map(|value| value.clamp(min, max));
                let share = |value: f64| {
                    if max > min {
                        (value - min) / (max - min)
                    } else {
                        0.0
                    }
                };
                let thickness = (height / 2.0).max(1.0).round();
                let top = (height - thickness) / 2.0;
                let radius = thickness / 2.0;
                parts.push(
                    Part::new(0.0, top, width, thickness, palette.track)
                        .border(palette.border)
                        .radius(radius),
                );
                let (from, length, color) = match value {
                    Some(value) => (
                        0.0,
                        share(value),
                        self.meter_color(node, kind, value, min, max, palette.accent),
                    ),
                    None if kind == "meter" => (0.0, 0.0, palette.accent),
                    // Indeterminate progress: a static segment.
                    None => (0.35, 0.3, palette.accent),
                };
                let from = if style.right_to_left {
                    1.0 - from - length
                } else {
                    from
                };
                if length > 0.0 {
                    parts.push(
                        Part::new(from * width, top, length * width, thickness, color)
                            .radius(radius.min(length * width / 2.0)),
                    );
                }
            }
        }
        content
            .fragments
            .extend(parts.into_iter().map(|part| part.fragment(id, style)));
        Some(content)
    }

    /// Colors of `<meter>`: green in the optimal region, yellow next to it
    /// and red in the region furthest from it.
    fn meter_color(
        &self,
        node: &Node,
        kind: &str,
        value: f64,
        min: f64,
        max: f64,
        accent: Color,
    ) -> Color {
        if kind != "meter" {
            return accent;
        }
        let low = number(node, "low").unwrap_or(min).clamp(min, max);
        let high = number(node, "high").unwrap_or(max).clamp(low, max);
        let optimum = number(node, "optimum")
            .unwrap_or((min + max) / 2.0)
            .clamp(min, max);
        let region = |value: f64| {
            if value < low {
                0_i8
            } else if value > high {
                2
            } else {
                1
            }
        };
        match (region(value) - region(optimum)).abs() {
            0 => Color(16, 124, 16, 255),
            1 => Color(255, 185, 0, 255),
            _ => Color(216, 59, 1, 255),
        }
    }

    fn range_position(&self, id: NodeId) -> f64 {
        let node = self.document.node(id);
        let [min, max] = forms::range_limits(node);
        let value = self
            .forms
            .value(self.document, id)
            .parse::<f64>()
            .unwrap_or((min + max) / 2.0);
        if max > min {
            ((value - min) / (max - min)).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// HTML section 15.3.13: the first in-flow legend child of a fieldset.
    pub(super) fn is_rendered_legend(&self, id: NodeId) -> bool {
        let node = self.document.node(id);
        forms::is_html(node, "legend")
            && node.parent.is_some_and(|parent| {
                forms::is_html(self.document.node(parent), "fieldset")
                    && self.rendered_legend(parent) == Some(id)
            })
    }

    fn rendered_legend(&self, fieldset: NodeId) -> Option<NodeId> {
        self.document
            .node(fieldset)
            .children
            .iter()
            .copied()
            .find(|&child| {
                forms::is_html(self.document.node(child), "legend")
                    && self.styles.get(&child).is_some_and(|style| {
                        style.display != Display::None
                            && style.float == crate::css::Float::None
                            && !matches!(style.position, Position::Absolute | Position::Fixed)
                    })
            })
    }

    /// Move the legend from the content box onto the top border and let the
    /// contents follow it. Returns its place for painting the border.
    pub(super) fn place_legend(
        &mut self,
        id: NodeId,
        edges: Edges,
        output: &mut Content,
    ) -> Option<Rect> {
        if !forms::is_html(self.document.node(id), "fieldset") {
            return None;
        }
        let legend = self.rendered_legend(id)?;
        let index = output
            .fragments
            .iter()
            .position(|fragment| fragment.node == Some(legend))?;
        let border = edges.border[0];
        let rect = output.fragments[index].rect;
        // Only a leading legend occupies the space being given back.
        if rect.y > edges.frame(0) + 0.5 {
            return None;
        }
        let shift = border.min(rect.height);
        for (at, fragment) in output.fragments.iter_mut().enumerate() {
            if at == index {
                fragment.rect.y = ((border - rect.height) / 2.0).max(0.0);
            } else {
                fragment.rect.y -= shift;
            }
        }
        output.height -= shift;
        Some(output.fragments[index].rect)
    }
}
