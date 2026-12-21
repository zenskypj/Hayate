//! HTML presentational hints have author origin with specificity zero and
//! precede author rules. They must not mutate the DOM's inline style.
//! https://html.spec.whatwg.org/multipage/rendering.html

use crate::html::{
    Document, Node, NodeId, forms,
    numbers::{dimension, non_negative_integer},
};

use super::Viewport;

type Hint<'a> = dyn FnMut(&str, &str) + 'a;

pub(super) fn collect(document: &Document, id: NodeId, viewport: Viewport, hint: &mut Hint<'_>) {
    let node = document.node(id);
    let tag = node.name().unwrap_or_default();
    let image_input = tag == "input"
        && node
            .attribute("type")
            .is_some_and(|v| v.eq_ignore_ascii_case("image"));
    let embedded = image_input || matches!(tag, "img" | "object" | "embed" | "marquee");
    let cell = matches!(tag, "td" | "th");
    let row = matches!(tag, "thead" | "tbody" | "tfoot" | "tr");

    if embedded
        || matches!(
            tag,
            "iframe" | "video" | "table" | "hr" | "col" | "colgroup"
        )
        || row
        || cell
    {
        let picture = if tag == "img" {
            crate::browser::picture_sources(document, id, viewport).next()
        } else {
            None
        };
        let mut ratio = [None; 2];
        for (i, name) in ["width", "height"].into_iter().enumerate() {
            let width = name == "width";
            if (width && row) || (!width && matches!(tag, "hr" | "col" | "colgroup")) {
                continue;
            }
            let attr = picture
                .and_then(|source| source.attribute(name))
                .or_else(|| node.attribute(name));
            if let Some(mut size) = attr.and_then(dimension)
                && (size.value > 0. || !(cell || tag == "table" && width))
            {
                if !size.percent {
                    ratio[i] = Some(size.value);
                }
                if tag == "img" && !size.percent {
                    size.value = size.value.min(100_000.);
                }
                hint(name, &size.css());
            }
        }
        if (image_input || matches!(tag, "img" | "video"))
            && let [Some(width), Some(height)] = ratio
        {
            hint("aspect-ratio", &format!("auto {width} / {height}"));
        }
    } else if tag == "canvas"
        && let Some(width) = node.attribute("width").and_then(non_negative_integer)
        && let Some(height) = node.attribute("height").and_then(non_negative_integer)
    {
        hint("aspect-ratio", &format!("auto {width} / {height}"));
    }
    if embedded {
        for (attr, sides) in [
            ("hspace", ["margin-left", "margin-right"]),
            ("vspace", ["margin-top", "margin-bottom"]),
        ] {
            if let Some(space) = node.attribute(attr).and_then(dimension) {
                let css = space.css();
                for side in sides {
                    hint(side, &css);
                }
            }
        }
        if (image_input || matches!(tag, "img" | "object"))
            && let Some(border) = node.attribute("border").and_then(non_negative_integer)
        {
            hint("border-width", &format!("{border}px"));
            hint("border-style", "solid");
        }
    }
    if (row || cell || matches!(tag, "body" | "table" | "marquee"))
        && let Some(value) = node.attribute("bgcolor").and_then(legacy_color)
    {
        hint("background-color", &value);
    }
    if let Some(align) = node.attribute("align") {
        let align = align.trim_ascii().to_ascii_lowercase();
        match (tag, align.as_str()) {
            ("table", "center") => {
                hint("margin-left", "auto");
                hint("margin-right", "auto");
            }
            ("caption", "bottom") => hint("caption-side", "bottom"),
            ("hr", "left") => hint("margin-left", "0"),
            ("hr", "right") => hint("margin-right", "0"),
            ("table" | "iframe", "left" | "right") => hint("float", &align),
            (_, "left" | "right") if embedded => hint("float", &align),
            (_, value) if embedded || tag == "iframe" => {
                let mapped = match value {
                    "top" => "top",
                    "bottom" | "baseline" => "baseline",
                    "middle" | "center" => "-webkit-baseline-middle",
                    "texttop" => "text-top",
                    "absmiddle" | "abscenter" => "middle",
                    "absbottom" => "bottom",
                    _ => "",
                };
                if !mapped.is_empty() {
                    hint("vertical-align", mapped);
                }
            }
            (_, value) if row || cell || matches!(tag, "div" | "p") => match value {
                "center" | "middle" => hint("text-align", "-webkit-center"),
                "absmiddle" if row || cell => hint("text-align", "-webkit-center"),
                "left" => hint("text-align", "-webkit-left"),
                "right" => hint("text-align", "-webkit-right"),
                "justify" => hint("text-align", "justify"),
                _ => {}
            },
            ("h1" | "h2" | "h3" | "h4" | "h5" | "h6", "left" | "right" | "center" | "justify") => {
                hint("text-align", &align);
            }
            _ => {}
        }
    }
    if (row || cell)
        && let Some(align) = node.attribute("valign")
    {
        let align = align.trim_ascii().to_ascii_lowercase();
        if matches!(align.as_str(), "top" | "middle" | "bottom" | "baseline") {
            hint("vertical-align", &align);
        }
    }
    match tag {
        "body" => {
            for (attrs, sides) in [
                (
                    ["marginwidth", "leftmargin"],
                    ["margin-left", "margin-right"],
                ),
                (
                    ["marginheight", "topmargin"],
                    ["margin-top", "margin-bottom"],
                ),
            ] {
                if let Some(value) = attrs
                    .into_iter()
                    .find_map(|name| node.attribute(name).and_then(non_negative_integer))
                {
                    let css = format!("{value}px");
                    for side in sides {
                        hint(side, &css);
                    }
                }
            }
            if let Some(text) = node.attribute("text").and_then(legacy_color) {
                hint("color", &text);
            }
        }
        "a" | "area" if node.attribute("href").is_some() => {
            if let Some(html) = document.document_element(Document::ROOT)
                && let Some(body) = document
                    .dom_children(html)
                    .iter()
                    .map(|&n| document.node(n))
                    .find(|node| forms::is_html(node, "body"))
                && let Some(link) = body.attribute("link").and_then(legacy_color)
            {
                hint("color", &link);
            }
        }
        "table" => table(node, tag, hint),
        "th" | "td" | "tr" | "thead" | "tbody" | "tfoot" | "colgroup" => {
            if cell && node.attribute("nowrap").is_some() {
                hint("white-space", "nowrap");
            }
            let mut owner = node.parent.map(|id| document.node(id));
            if cell {
                owner = owner
                    .filter(|p| forms::is_html(p, "tr"))
                    .and_then(|tr| tr.parent.map(|id| document.node(id)));
            }
            if (cell || tag == "tr")
                && let Some(group) = owner
                && matches!(group.name(), Some("thead" | "tbody" | "tfoot"))
            {
                owner = group.parent.map(|id| document.node(id));
            }
            if let Some(owner) = owner.filter(|t| forms::is_html(t, "table")) {
                table(owner, tag, hint);
            }
        }
        "font" => {
            if let Some(color) = node.attribute("color").and_then(legacy_color) {
                hint("color", &color);
            }
            if let Some(size) = node.attribute("size") {
                let size = size.trim_ascii_start();
                let digits = size.strip_prefix(['+', '-']).unwrap_or(size);
                let len = digits.bytes().take_while(u8::is_ascii_digit).count();
                if len > 0 {
                    let n = digits[..len].parse::<i32>().unwrap_or(i32::MAX);
                    let index = match size.as_bytes()[0] {
                        b'+' => 3i32.saturating_add(n),
                        b'-' => 3 - n,
                        _ => n,
                    };
                    let keywords = [
                        "x-small",
                        "small",
                        "medium",
                        "large",
                        "x-large",
                        "xx-large",
                        "xxx-large",
                    ];
                    hint("font-size", keywords[(index.clamp(1, 7) - 1) as usize]);
                }
            }
            if let Some(face) = node.attribute("face") {
                hint("font-family", face);
            }
        }
        "hr" => {
            let solid = node.attribute("noshade").is_some() || node.attribute("color").is_some();
            if solid {
                hint("border-style", "solid");
            }
            if let Some(size) = node.attribute("size").and_then(non_negative_integer) {
                if solid {
                    hint("border-width", &format!("{}px", f64::from(size) / 2.));
                } else if size == 1 {
                    hint("border-bottom-width", "0");
                } else if size > 1 {
                    hint("height", &format!("{}px", size - 2));
                }
            }
            if let Some(color) = node.attribute("color").and_then(legacy_color) {
                hint("color", &color);
                hint("border-color", &color);
            }
        }
        "ol" | "ul" | "li" => {
            if let Some(value) = node.attribute("type") {
                let kind = match value {
                    "1" if tag != "ul" => "decimal",
                    "a" if tag != "ul" => "lower-alpha",
                    "A" if tag != "ul" => "upper-alpha",
                    "i" if tag != "ul" => "lower-roman",
                    "I" if tag != "ul" => "upper-roman",
                    _ if tag != "ol" && value.eq_ignore_ascii_case("disc") => "disc",
                    _ if tag != "ol" && value.eq_ignore_ascii_case("circle") => "circle",
                    _ if tag != "ol" && value.eq_ignore_ascii_case("square") => "square",
                    _ => return,
                };
                hint("list-style-type", kind);
            }
        }
        "iframe" => {
            if let Some(border) = node.attribute("frameborder")
                && non_negative_integer(border).unwrap_or(0) == 0
            {
                hint("border-width", "0");
            }
        }
        "source" | "track" => hint("display", "none"),
        "audio" if node.attribute("controls").is_none() => hint("display", "none"),
        "video" | "audio" => {
            hint("display", "inline-block");
            hint("object-fit", "contain");
            hint("background-color", "black");
            if node.attribute("controls").is_some() {
                hint("cursor", "pointer");
            }
        }
        _ => {}
    }
}

fn table(table: &Node, tag: &str, hint: &mut Hint<'_>) {
    let cell = matches!(tag, "td" | "th");
    let rules = table
        .attribute("rules")
        .map(str::to_ascii_lowercase)
        .filter(|name| matches!(name.as_str(), "none" | "groups" | "cols" | "rows" | "all"));
    if !cell && tag != "table" {
        match (tag, rules.as_deref()) {
            ("tr", Some("rows")) | ("tbody" | "thead" | "tfoot", Some("groups")) => {
                hint("border-block", "1px solid")
            }
            ("colgroup", Some("groups")) => hint("border-inline", "1px solid"),
            _ => {}
        }
        return;
    }
    let (attr, name) = if cell {
        ("cellpadding", "padding")
    } else {
        ("cellspacing", "border-spacing")
    };
    if let Some(value) = table.attribute(attr).and_then(non_negative_integer) {
        hint(name, &format!("{value}px"));
    }
    let border = table
        .attribute("border")
        .map(|value| non_negative_integer(value).unwrap_or(1));
    if cell {
        // A row rule belongs to the row. A column rule belongs to the
        // cells' inline edges. Keep currentColor local to each box.
        match rules.as_deref() {
            Some("all") => hint("border", "1px solid"),
            Some("cols") => hint("border-inline", "1px solid"),
            Some(_) => (),
            None if border.is_some_and(|width| width > 0) => hint("border", "1px inset"),
            _ => (),
        }
    } else {
        if let Some(width) = border {
            hint("border-width", &format!("{width}px"));
            if width > 0 {
                hint("border-style", "outset");
            }
        }
        if rules.is_some() {
            hint("border-collapse", "collapse");
            if border.is_none() {
                hint("border-style", "hidden");
            }
        }
    }
    if !cell && let Some(frame) = table.attribute("frame") {
        let style = match frame.to_ascii_lowercase().as_str() {
            "void" => "hidden",
            "above" => "outset hidden hidden hidden",
            "below" => "hidden hidden outset hidden",
            "hsides" => "outset hidden",
            "lhs" => "hidden hidden hidden outset",
            "rhs" => "hidden outset hidden hidden",
            "vsides" => "hidden outset",
            "box" | "border" => "outset",
            _ => "",
        };
        if !style.is_empty() {
            hint("border-color", "black");
            hint("border-style", style);
            if border.is_none() {
                hint("border-width", "1px");
            }
        }
    }
    if let Some(color) = table.attribute("bordercolor").and_then(legacy_color) {
        hint("border-color", &color);
    }
}

// HTML's legacy color algorithm is deliberately different from CSS hex colors.
// Non-BMP characters count as two zeroes. Bound the work before splitting RGB.
fn legacy_color(input: &str) -> Option<String> {
    if input.is_empty() {
        return None;
    }
    let input = input.trim_ascii();
    if input.eq_ignore_ascii_case("transparent") {
        return None;
    }
    if super::computed::is_named_color(input)
        || input.len() == 4
            && input.starts_with('#')
            && input[1..].bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Some(input.to_owned());
    }
    let mut bytes: Vec<_> = input
        .encode_utf16()
        .take(128)
        .skip(usize::from(input.starts_with('#')))
        .map(|c| {
            u8::try_from(c)
                .ok()
                .filter(u8::is_ascii_hexdigit)
                .unwrap_or(b'0')
        })
        .collect();
    let width = bytes.len().div_ceil(3).max(1);
    bytes.resize(width * 3, b'0');
    let mut start = width.saturating_sub(8);
    while width - start > 2 && (0..3).all(|i| bytes[i * width + start] == b'0') {
        start += 1;
    }
    let mut color = String::from("#");
    for component in bytes.chunks_exact(width) {
        if width == 1 {
            color.push('0');
        }
        for &byte in component.iter().skip(start).take(2) {
            color.push(char::from(byte));
        }
    }
    Some(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_color_parsing_is_bounded_and_distinct_from_css() {
        for (input, expected) in [
            ("navy", "navy"),
            (" #abc ", "#abc"),
            ("00f", "#00000f"),
            ("chucknorris", "#c00000"),
            ("ff9933", "#ff9933"),
            ("🦀f", "#00000f"),
        ] {
            assert_eq!(legacy_color(input).as_deref(), Some(expected), "{input}");
        }
        assert!(legacy_color("").is_none());
        assert!(legacy_color(" transparent ").is_none());
        assert_eq!(legacy_color(&"a".repeat(500)).as_deref(), Some("#aaaaaa"));
    }
}
