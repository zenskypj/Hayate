//! Less common properties sharing the computed style's sparse storage.
//! Each grammar specifies inheritance separately from its initial value.
use super::{Component, Token, ident, non_space};

pub(super) const BLEND: &str = "normal multiply screen overlay darken lighten color-dodge color-burn hard-light soft-light difference exclusion hue saturation color luminosity";
const LINE: &str = "none dotted dashed solid double groove ridge inset outset";

enum Grammar {
    One(&'static str),
    Combination(&'static [&'static str]),
    Special,
}

fn grammar(name: &str) -> Option<(bool, Grammar)> {
    use Grammar::*;
    Some(match name {
        "table-layout" => (false, One("auto fixed")),
        "empty-cells" => (true, One("show hide")),
        "column-span" => (false, One("none all auto")),
        "column-fill" => (false, One("balance auto balance-all")),
        "ruby-align" => (true, One("start center space-between space-around")),
        "ruby-merge" => (true, One("separate merge auto")),
        "ruby-position" => (true, One("over under alternate inter-character")),
        "ruby-overhang" => (true, One("auto spaces none")),
        "field-sizing" => (false, One("fixed content")),
        "interactivity" => (true, One("auto inert")),
        "scroll-axis-lock" => (false, One("auto none")),
        "scroll-target-group" => (false, One("none auto")),
        "box-decoration-break" => (false, One("slice clone")),
        "text-decoration-line" => (
            false,
            Combination(&["underline", "overline", "line-through", "blink"]),
        ),
        "text-decoration-skip-spaces" => (true, Combination(&["start", "end"])),
        "break-before" | "break-after" => (
            false,
            One(
                "auto avoid always all avoid-page page left right recto verso avoid-column column avoid-region region",
            ),
        ),
        "break-inside" => (
            false,
            One("auto avoid avoid-page avoid-column avoid-region"),
        ),
        "mask-type" => (false, One("luminance alpha")),
        "clip-rule" | "fill-rule" => (true, One("nonzero evenodd")),
        "stroke-linecap" => (true, One("butt round square")),
        "stroke-linejoin" => (true, One("miter miter-clip round bevel arcs")),
        "color-interpolation" | "color-interpolation-filters" => (true, One("auto srgb linearrgb")),
        "vector-effect" => (
            false,
            One("none non-scaling-stroke non-scaling-size non-rotation fixed-position"),
        ),
        "appearance" => (
            false,
            One(
                "none auto base-select menulist-button textfield button checkbox listbox menulist meter progress-bar push-button radio searchfield slider-horizontal square-button textarea",
            ),
        ),
        "baseline-source" => (false, One("auto first last")),
        "alignment-baseline" => (
            false,
            One(
                "baseline middle central ideographic alphabetic hanging mathematical text-top text-bottom -webkit-baseline-middle",
            ),
        ),
        "dominant-baseline" => (
            true,
            One(
                "auto use-script no-change reset-size ideographic alphabetic hanging mathematical central middle text-after-edge text-before-edge text-top text-bottom",
            ),
        ),
        "image-rendering" => (true, One("auto smooth high-quality crisp-edges pixelated")),
        "shape-rendering" => (
            true,
            One("auto optimizespeed crispedges geometricprecision"),
        ),
        "text-rendering" => (
            true,
            One("auto optimizespeed optimizelegibility geometricprecision"),
        ),
        "scroll-behavior" => (false, One("auto smooth")),
        "scroll-snap-stop" => (false, One("normal always before")),
        "overscroll-behavior-x" | "overscroll-behavior-y" => (false, One("auto contain none")),
        "overflow-anchor" => (false, One("auto none")),
        "resize" => (false, One("none both horizontal vertical block inline")),
        "forced-color-adjust" => (true, One("auto none preserve-parent-color")),
        "print-color-adjust" => (true, One("economy exact")),
        "text-box-trim" => (false, One("none trim-start trim-end trim-both")),
        "text-emphasis-position" => (true, Combination(&["over under", "left right"])),
        "text-underline-position" => (true, Combination(&["from-font under", "left right"])),
        "position-visibility" => (
            false,
            Combination(&["anchor-valid", "anchor-visible", "no-overflow"]),
        ),
        "touch-action" => (
            false,
            Combination(&[
                "pan-x pan-left pan-right",
                "pan-y pan-up pan-down",
                "pinch-zoom",
            ]),
        ),
        "contain" => (
            false,
            Combination(&["size inline-size", "layout", "style", "paint"]),
        ),
        "scrollbar-gutter"
        | "scroll-snap-align"
        | "scroll-snap-type"
        | "column-rule-style"
        | "outline-style"
        | "background-blend-mode"
        | "mix-blend-mode" => (false, Special),
        "paint-order" => (true, Special),
        _ => return None,
    })
}

pub(super) fn inherited(name: &str) -> Option<bool> {
    Some(grammar(name)?.0)
}

fn accepts(group: &str, word: &str) -> bool {
    group.split_ascii_whitespace().any(|v| v == word)
}

pub(super) fn specified(name: &str, input: &[Component]) -> Option<String> {
    let (_, grammar) = grammar(name)?;
    if name == "background-blend-mode" {
        return input
            .split(|v| matches!(v, Component::Token(Token::Comma)))
            .map(|part| {
                let group = non_space(part);
                let [token] = group.as_slice() else {
                    return None;
                };
                let word = ident(token)?.to_ascii_lowercase();
                accepts(BLEND, &word).then_some(word)
            })
            .collect::<Option<Vec<_>>>()
            .map(|v| v.join(", "));
    }
    let tokens = non_space(input);
    if tokens.is_empty() || tokens.len() > 4 {
        return None;
    }
    let words = tokens
        .iter()
        .map(|v| ident(v).map(str::to_ascii_lowercase))
        .collect::<Option<Vec<_>>>()?;
    let first = words[0].as_str();
    let single = words.len() == 1;
    if name == "ruby-overhang" && single && first == "none" {
        return Some("spaces".into());
    }
    match grammar {
        Grammar::One(group) => return (single && accepts(group, first)).then(|| first.into()),
        Grammar::Combination(groups) => {
            if single
                && matches!(
                    (name, first),
                    (
                        "text-decoration-line",
                        "none" | "spelling-error" | "grammar-error"
                    ) | ("text-decoration-skip-spaces", "all" | "none")
                        | ("text-emphasis-position", "auto")
                        | ("touch-action", "auto" | "none" | "manipulation")
                        | ("position-visibility", "always")
                        | ("text-underline-position", "auto")
                        | ("contain", "none" | "strict" | "content")
                )
            {
                return Some(first.into());
            }
            let mut ordered = vec![None; groups.len()];
            for word in &words {
                let i = groups.iter().position(|group| accepts(group, word))?;
                if ordered[i].replace(word.as_str()).is_some() {
                    return None;
                }
            }
            if name == "text-emphasis-position" && ordered[0].is_none() {
                return None;
            }
            if name == "text-emphasis-position" && ordered[1] == Some("right") {
                ordered[1] = None
            }
            return Some(ordered.into_iter().flatten().collect::<Vec<_>>().join(" "));
        }
        Grammar::Special => {}
    }
    let valid = match name {
        "outline-style" => single && (first == "auto" || accepts(LINE, first)),
        "column-rule-style" => single && (first == "hidden" || accepts(LINE, first)),
        "mix-blend-mode" => {
            single && (accepts(BLEND, first) || matches!(first, "plus-darker" | "plus-lighter"))
        }
        "scrollbar-gutter" => match words.join(" ").as_str() {
            "both-edges stable" => return Some("stable both-edges".into()),
            "stable both-edges" | "stable" | "auto" => true,
            _ => false,
        },
        "scroll-snap-align" => {
            words.len() <= 2 && words.iter().all(|w| accepts("none start end center", w))
        }
        "scroll-snap-type" => {
            single && first == "none"
                || accepts("x y block inline both pair", first)
                    && (single || words.len() == 2 && accepts("mandatory proximity", &words[1]))
        }
        "paint-order" => {
            single && first == "normal"
                || words
                    .iter()
                    .enumerate()
                    .all(|(i, w)| accepts("fill stroke markers", w) && !words[..i].contains(w))
        }
        _ => false,
    };
    if valid
        && words.len() == 2
        && (name == "scroll-snap-align" && words[1] == first
            || name == "scroll-snap-type" && words[1] == "proximity")
    {
        return Some(first.into());
    }
    valid.then(|| words.join(" "))
}
