use std::fmt::Write;

use super::{
    BoxShadow, Color, Component, ComputedStyle, ContainerType, GridAutoFlow, Length, LineHeight,
    LinearGradient, ObjectFit, PaintImage, PaintSize, Size, Token, TransformOp, animation,
};

macro_rules! properties {
    ($($name:literal => $value:expr),+ $(,)?) => {
        pub(crate) const STYLE_NAMES: &[&str] = &[$($name),+];

        impl ComputedStyle {
            fn known_value(&self, name: &str) -> Option<String> {
                let style = self;
                match name {
                    $($name => Some(($value)(style)),)+
                    _ => None,
                }
            }
        }
    };
}

properties! {
    "align-content" => |s: &ComputedStyle| s.alignment_css(0),
    "align-items" => |s: &ComputedStyle| s.alignment_css(2),
    "align-self" => |s: &ComputedStyle| s.alignment_css(4),
    "column-fill" => |_s: &ComputedStyle| "balance".into(),
    "column-height" => |_s: &ComputedStyle| "auto".into(),
    "field-sizing" => |_s: &ComputedStyle| "fixed".into(),
    "interactivity" => |_s: &ComputedStyle| "auto".into(),
    "ruby-merge" => |_s: &ComputedStyle| "separate".into(),
    "ruby-overhang" => |_s: &ComputedStyle| "auto".into(),
    "scroll-target-group" => |_s: &ComputedStyle| "none".into(),
    "scroll-axis-lock" => |_s: &ComputedStyle| "auto".into(),
    "text-decoration-inset" => |_s: &ComputedStyle| "auto".into(),
    "text-decoration-skip-spaces" => |_s: &ComputedStyle| "start end".into(),
    "overflow-block" => |s: &ComputedStyle| if s.writing_mode == super::WritingMode::HorizontalTb {s.overflow_y} else {s.overflow_x}.as_css().into(),
    "overflow-inline" => |s: &ComputedStyle| if s.writing_mode == super::WritingMode::HorizontalTb {s.overflow_x} else {s.overflow_y}.as_css().into(),
    "background-color" => |s: &ComputedStyle| color(s.background),
    "background-image" => |s: &ComputedStyle| s.background_value("background-image"),
    "background-position" => |s: &ComputedStyle| s.background_value("background-position"),
    "background-repeat" => |s: &ComputedStyle| s.background_value("background-repeat"),
    "background-size" => |s: &ComputedStyle| s.background_value("background-size"),
    "content" => |s: &ComputedStyle| s.content.as_ref().map_or_else(|| "none".to_owned(), |text| serialize_components(&[Component::Token(Token::String(text.clone()))])),
    "mask-image" => |s: &ComputedStyle| s.mask_image.gradient.as_ref().map_or_else(|| image_source(&s.mask_image), |g| g.css.clone()),
    "mask-position" => |s: &ComputedStyle| image_position(&s.mask_image),
    "mask-repeat" => |s: &ComputedStyle| image_repeat(&s.mask_image),
    "mask-size" => |s: &ComputedStyle| image_size(&s.mask_image),
    "border-radius" => |s: &ComputedStyle| radius(s.radius),
    "transition-property" => |s: &ComputedStyle| s.transition.properties.join(", "),
    "transition-duration" => |s: &ComputedStyle| s.transition.durations.iter().map(|v| format!("{}s", number(*v))).collect::<Vec<_>>().join(", "),
    "transition-delay" => |s: &ComputedStyle| s.transition.delays.iter().map(|v| format!("{}s", number(*v))).collect::<Vec<_>>().join(", "),
    "transition-timing-function" => |s: &ComputedStyle| s.transition.timings.iter().map(timing).collect::<Vec<_>>().join(", "),
    "opacity" => |s: &ComputedStyle| number(s.opacity),
    "user-select" => |s: &ComputedStyle| s.user_select.as_css().into(),
    "pointer-events" => |s: &ComputedStyle| if s.pointer_events { "auto".into() } else { "none".into() },
    "object-fit" => |s: &ComputedStyle| ObjectFit::as_css(s.object_fit).into(),
    "border-bottom-color" => |s: &ComputedStyle| color(s.border[2].color.unwrap_or(s.color)),
    "border-bottom-width" => |s: &ComputedStyle| border_width(s, 2),
    "border-collapse" => |s: &ComputedStyle| (if s.border_collapse { "collapse" } else { "separate" }).into(),
    "caption-side" => |s: &ComputedStyle| s.caption_side.as_css().into(),
    "border-left-color" => |s: &ComputedStyle| color(s.border[3].color.unwrap_or(s.color)),
    "border" => |s: &ComputedStyle| shorthand([0, 1, 2, 3].map(|side| border_side(s, side))),
    "border-top" => |s: &ComputedStyle| border_side(s, 0),
    "border-right" => |s: &ComputedStyle| border_side(s, 1),
    "border-bottom" => |s: &ComputedStyle| border_side(s, 2),
    "border-left" => |s: &ComputedStyle| border_side(s, 3),
    "border-left-width" => |s: &ComputedStyle| border_width(s, 3),
    "border-right-color" => |s: &ComputedStyle| color(s.border[1].color.unwrap_or(s.color)),
    "border-right-width" => |s: &ComputedStyle| border_width(s, 1),
    "border-top-color" => |s: &ComputedStyle| color(s.border[0].color.unwrap_or(s.color)),
    "border-top-width" => |s: &ComputedStyle| border_width(s, 0),
    "bottom" => |s: &ComputedStyle| size(s.inset[2]),
    "box-sizing" => |s: &ComputedStyle| s.box_sizing.as_css().into(),
    "clear" => |s: &ComputedStyle| s.clear.as_css().into(),
    "color" => |s: &ComputedStyle| color(s.color),
    "color-scheme" => |s: &ComputedStyle| s.color_scheme.as_css().into(),
    "text-overflow" => |s: &ComputedStyle| s.text_overflow.as_css().into(),
    "line-clamp" => |s: &ComputedStyle| s.line_clamp.map_or_else(|| "none".into(), |n| n.to_string()),
    "-webkit-line-clamp" => |s: &ComputedStyle| s.legacy_line_clamp.map_or_else(|| "none".into(), |n| n.to_string()),
    "-webkit-box-orient" => |s: &ComputedStyle| if s.legacy_box_vertical { "vertical" } else { "horizontal" }.into(),
    "column-gap" => |s: &ComputedStyle| length(s.column_gap),
    "column-count" => |s: &ComputedStyle| s.column_count.map_or_else(|| "auto".into(), |count| count.to_string()),
    "column-width" => |s: &ComputedStyle| s.column_width.map_or_else(|| "auto".into(), length),
    "display" => |s: &ComputedStyle| if s.legacy_box {
        if s.display == super::Display::InlineBlock { "-webkit-inline-box" } else { "-webkit-box" }
    } else { s.display.as_css() }.into(),
    "flex-basis" => |s: &ComputedStyle| size(s.flex_basis),
    "flex-direction" => |s: &ComputedStyle| s.flex_direction.as_css().into(),
    "flex-grow" => |s: &ComputedStyle| number(s.flex_grow),
    "flex-shrink" => |s: &ComputedStyle| number(s.flex_shrink),
    "flex-wrap" => |s: &ComputedStyle| s.flex_wrap.as_css().into(),
    "float" => |s: &ComputedStyle| s.float.as_css().into(),
    "font-family" => |s: &ComputedStyle| s.font.family.to_string(),
    "font-size" => |s: &ComputedStyle| css_px(s.font.size),
    "font-style" => |s: &ComputedStyle| (if s.font.italic { "italic" } else { "normal" }).into(),
    "font-weight" => |s: &ComputedStyle| s.font.weight.to_string(),
    "grid-template-columns" => |_: &ComputedStyle| "none".into(),
    "grid-template-rows" => |_: &ComputedStyle| "none".into(),
    "height" => |s: &ComputedStyle| size(s.height),
    "justify-content" => |s: &ComputedStyle| s.alignment_css(1),
    "justify-items" => |s: &ComputedStyle| s.alignment_css(3),
    "justify-self" => |s: &ComputedStyle| s.alignment_css(5),
    "left" => |s: &ComputedStyle| size(s.inset[3]),
    "line-height" => |s: &ComputedStyle| match s.line_height {
        LineHeight::Normal => "normal".into(),
        LineHeight::Factor(factor) => css_px(factor * s.font.size),
        LineHeight::Pixels(value) => css_px(value),
    },
    "list-style-position" => |s: &ComputedStyle| s.list_style_position.as_css().into(),
    "list-style-type" => |s: &ComputedStyle| s.list_style_type.as_css().into(),
    "margin-bottom" => |s: &ComputedStyle| size(s.margin[2]),
    "margin-left" => |s: &ComputedStyle| size(s.margin[3]),
    "margin-right" => |s: &ComputedStyle| size(s.margin[1]),
    "margin-top" => |s: &ComputedStyle| size(s.margin[0]),
    "max-height" => |s: &ComputedStyle| maximum(s.max_height),
    "max-width" => |s: &ComputedStyle| maximum(s.max_width),
    "min-height" => |s: &ComputedStyle| size(s.min_height),
    "min-width" => |s: &ComputedStyle| size(s.min_width),
    "order" => |s: &ComputedStyle| s.order.to_string(),
    "overflow" => |s: &ComputedStyle| if s.overflow_x == s.overflow_y {
        s.overflow_x.as_css().into()
    } else {
        format!("{} {}", s.overflow_x.as_css(), s.overflow_y.as_css())
    },
    "overflow-x" => |s: &ComputedStyle| s.overflow_x.as_css().into(),
    "overflow-y" => |s: &ComputedStyle| s.overflow_y.as_css().into(),
    "overflow-wrap" => |s: &ComputedStyle| s.overflow_wrap.as_css().into(),
    "padding-bottom" => |s: &ComputedStyle| size(s.padding[2]),
    "padding-left" => |s: &ComputedStyle| size(s.padding[3]),
    "padding-right" => |s: &ComputedStyle| size(s.padding[1]),
    "padding-top" => |s: &ComputedStyle| size(s.padding[0]),
    "position" => |s: &ComputedStyle| s.position.as_css().into(),
    "right" => |s: &ComputedStyle| size(s.inset[1]),
    "row-gap" => |s: &ComputedStyle| length(s.row_gap),
    "text-align" => |s: &ComputedStyle| s.text_align.as_css().into(),
    "text-transform" => |s: &ComputedStyle| s.text_transform.as_css().into(),
    "transform" => |s: &ComputedStyle| transform(&s.transform),
    "transform-origin" => |s: &ComputedStyle| {
        format!(
            "{} {}",
            length(s.transform_origin[0]),
            length(s.transform_origin[1])
        )
    },
    "box-shadow" => |s: &ComputedStyle| {
        if s.box_shadows.is_empty() {
            "none".into()
        } else {
            s.box_shadows.iter().map(box_shadow).collect::<Vec<_>>().join(", ")
        }
    },
    "aspect-ratio" => |s: &ComputedStyle| s.aspect_ratio.css(),
    "text-decoration-line" => |s: &ComputedStyle| match (s.underline, s.line_through) {
        (true, true) => "underline line-through",
        (true, false) => "underline",
        (false, true) => "line-through",
        _ => "none",
    }.into(),
    "top" => |s: &ComputedStyle| size(s.inset[0]),
    "visibility" => |s: &ComputedStyle| (if s.visible { "visible" } else { "hidden" }).into(),
    "white-space" => |s: &ComputedStyle| s.white_space.as_css().into(),
    "word-break" => |s: &ComputedStyle| s.word_break.as_css().into(),
    "word-wrap" => |s: &ComputedStyle| s.overflow_wrap.as_css().into(),
    "width" => |s: &ComputedStyle| size(s.width),
    "writing-mode" => |s: &ComputedStyle| s.writing_mode.as_css().into(),
    "z-index" => |s: &ComputedStyle| s.z_index.map_or_else(|| "auto".into(), |z| z.to_string()),
    "margin" => |s: &ComputedStyle| shorthand(s.margin.map(size)),
    "padding" => |s: &ComputedStyle| shorthand(s.padding.map(size)),
    "inset" => |s: &ComputedStyle| shorthand(s.inset.map(size)),
    "border-width" => |s: &ComputedStyle| shorthand([0, 1, 2, 3].map(|side| border_width(s, side))),
    "border-style" => |s: &ComputedStyle| shorthand([0, 1, 2, 3].map(|side| border_style(s, side))),
    "border-color" => |s: &ComputedStyle| shorthand([0, 1, 2, 3].map(|side| border_color(s, side))),
    "border-top-style" => |s: &ComputedStyle| border_style(s, 0),
    "border-right-style" => |s: &ComputedStyle| border_style(s, 1),
    "border-bottom-style" => |s: &ComputedStyle| border_style(s, 2),
    "border-left-style" => |s: &ComputedStyle| border_style(s, 3),
    "border-top-left-radius" => |s: &ComputedStyle| corner_radius(s.radius[0]),
    "border-top-right-radius" => |s: &ComputedStyle| corner_radius(s.radius[1]),
    "border-bottom-right-radius" => |s: &ComputedStyle| corner_radius(s.radius[2]),
    "border-bottom-left-radius" => |s: &ComputedStyle| corner_radius(s.radius[3]),
    "border-spacing" => |s: &ComputedStyle| {
        let [x, y] = s.border_spacing;
        if x == y { length(x) } else { format!("{} {}", length(x), length(y)) }
    },
    "gap" => |s: &ComputedStyle| {
        let row = if s.row_gap_normal { "normal".to_owned() } else { length(s.row_gap) };
        let column = if s.column_gap_normal {
            "normal".to_owned()
        } else {
            length(s.column_gap)
        };
        if row == column { row } else { format!("{row} {column}") }
    },
    "object-position" => |s: &ComputedStyle| format!(
        "{} {}",
        length(s.object_position[0]),
        length(s.object_position[1])
    ),
    "grid-auto-flow" => |s: &ComputedStyle| grid_auto_flow(&s.grid_auto_flow),
    "grid-auto-columns" => |_s: &ComputedStyle| "auto".into(),
    "container-name" => |s: &ComputedStyle| {
        if s.container_names.is_empty() {
            "none".to_owned()
        } else {
            s.container_names.join(" ")
        }
    },
    "container-type" => |s: &ComputedStyle| container_type(s.container_type),
    "clip-path" => |s: &ComputedStyle| s.clip_path.as_ref().map_or_else(|| "none".into(), |path| path.css()),
    "direction" => |s: &ComputedStyle| if s.right_to_left { "rtl" } else { "ltr" }.into(),
    "isolation" => |s: &ComputedStyle| if s.isolate { "isolate" } else { "auto" }.into(),
    "background-clip" => |s: &ComputedStyle| s.background_value("background-clip"),
    "animation-name" => |s: &ComputedStyle| animations(s, |a| a.name.clone().unwrap_or_else(|| "none".to_owned())),
    "animation-duration" => |s: &ComputedStyle| animations(s, |a| seconds(a.duration)),
    "animation-delay" => |s: &ComputedStyle| animations(s, |a| seconds(a.delay)),
    "animation-iteration-count" => |s: &ComputedStyle| {
        animations(s, |a| {
            if a.iterations.is_infinite() {
                "infinite".to_owned()
            } else {
                number(a.iterations)
            }
        })
    },
    "animation-fill-mode" => |s: &ComputedStyle| {
        animations(s, |a| {
            match a.fill {
                animation::Fill::None => "none",
                animation::Fill::Forwards => "forwards",
                animation::Fill::Backwards => "backwards",
                animation::Fill::Both => "both",
            }
            .into()
        })
    },
    "animation-timing-function" => |s: &ComputedStyle| animations(s, |a| timing(&a.timing)),
    "animation-direction" => |s: &ComputedStyle| {
        animations(s, |a| {
            match a.direction {
                animation::Direction::Normal => "normal",
                animation::Direction::Reverse => "reverse",
                animation::Direction::Alternate => "alternate",
                animation::Direction::AlternateReverse => "alternate-reverse",
            }
            .into()
        })
    },
    "animation-play-state" => |s: &ComputedStyle| {
        animations(s, |a| if a.paused { "paused" } else { "running" }.into())
    },
    "transition-behavior" => |s: &ComputedStyle| s.transition.discrete.iter().map(|v| if *v { "allow-discrete" } else { "normal" }).collect::<Vec<_>>().join(", "),
    "baseline-source" => |_s: &ComputedStyle| "auto".into(),
    "baseline-shift" => |_s: &ComputedStyle| "0px".into(),
    "alignment-baseline" => |_s: &ComputedStyle| "baseline".into(),
    "clip-rule" => |_s: &ComputedStyle| "nonzero".into(),
    "color-interpolation" => |_s: &ComputedStyle| "srgb".into(),
    "color-interpolation-filters" => |_s: &ComputedStyle| "linearrgb".into(),
    "dominant-baseline" => |_s: &ComputedStyle| "auto".into(),
    "fill-color" => |_s: &ComputedStyle| "rgb(0, 0, 0)".into(),
    "fill-rule" => |_s: &ComputedStyle| "nonzero".into(),
    "flood-color" => |_s: &ComputedStyle| "rgb(0, 0, 0)".into(),
    "lighting-color" => |_s: &ComputedStyle| "rgb(255, 255, 255)".into(),
    "position-visibility" => |_s: &ComputedStyle| "anchor-visible".into(),
    "fill" => |s: &ComputedStyle| svg_paint(s.svg_fill, "rgb(0, 0, 0)"),
    "stroke" => |s: &ComputedStyle| svg_paint(s.svg_stroke, "none"),
    "fill-opacity" => |_s: &ComputedStyle| "1".into(),
    "stroke-opacity" => |_s: &ComputedStyle| "1".into(),
    "stop-opacity" => |_s: &ComputedStyle| "1".into(),
    "flood-opacity" => |_s: &ComputedStyle| "1".into(),
    "stop-color" => |_s: &ComputedStyle| "rgb(0, 0, 0)".into(),
    "stroke-width" => |_s: &ComputedStyle| "1px".into(),
    "stroke-dasharray" => |_s: &ComputedStyle| "none".into(),
    "stroke-dashoffset" => |_s: &ComputedStyle| "0px".into(),
    "stroke-miterlimit" => |_s: &ComputedStyle| "4".into(),
    "stroke-linecap" => |_s: &ComputedStyle| "butt".into(),
    "stroke-linejoin" => |_s: &ComputedStyle| "miter".into(),
    "text-box-trim" => |_s: &ComputedStyle| "none".into(),
    "vector-effect" => |_s: &ComputedStyle| "none".into(),
    "accent-color" => |_s: &ComputedStyle| "auto".into(),
    "all" => |_s: &ComputedStyle| "".into(),
    "anchor-name" => |_s: &ComputedStyle| "none".into(),
    "animation-composition" => |_s: &ComputedStyle| "replace".into(),
    "animation-range-end" => |_s: &ComputedStyle| "normal".into(),
    "animation-range-start" => |_s: &ComputedStyle| "normal".into(),
    "animation-timeline" => |_s: &ComputedStyle| "auto".into(),
    "backdrop-filter" => |s: &ComputedStyle| filters(&s.backdrop_filters),
    "appearance" => |_s: &ComputedStyle| "none".into(),
    "backface-visibility" => |_s: &ComputedStyle| "visible".into(),
    "background-attachment" => |s: &ComputedStyle| s.background_value("background-attachment"),
    "background-blend-mode" => |_s: &ComputedStyle| "normal".into(),
    "background-origin" => |s: &ComputedStyle| s.background_value("background-origin"),
    "block-size" => |s: &ComputedStyle| size(s.height),
    "border-block-end-color" => |s: &ComputedStyle| border_color(s, logical_side(s, false, true)),
    "border-block-end-style" => |s: &ComputedStyle| border_style(s, logical_side(s, false, true)),
    "border-block-end-width" => |s: &ComputedStyle| border_width(s, logical_side(s, false, true)),
    "border-block-start-color" => |s: &ComputedStyle| border_color(s, logical_side(s, false, false)),
    "border-block-start-style" => |s: &ComputedStyle| border_style(s, logical_side(s, false, false)),
    "border-block-start-width" => |s: &ComputedStyle| border_width(s, logical_side(s, false, false)),
    "border-image-outset" => |_s: &ComputedStyle| "0".into(),
    "border-image-repeat" => |_s: &ComputedStyle| "stretch".into(),
    "border-image-slice" => |_s: &ComputedStyle| "100%".into(),
    "border-image-source" => |_s: &ComputedStyle| "none".into(),
    "border-image-width" => |_s: &ComputedStyle| "1".into(),
    "border-inline-end-color" => |s: &ComputedStyle| border_color(s, logical_side(s, true, true)),
    "border-inline-end-style" => |s: &ComputedStyle| border_style(s, logical_side(s, true, true)),
    "border-inline-end-width" => |s: &ComputedStyle| border_width(s, logical_side(s, true, true)),
    "border-inline-start-color" => |s: &ComputedStyle| border_color(s, logical_side(s, true, false)),
    "border-inline-start-style" => |s: &ComputedStyle| border_style(s, logical_side(s, true, false)),
    "border-inline-start-width" => |s: &ComputedStyle| border_width(s, logical_side(s, true, false)),
    "box-decoration-break" => |_s: &ComputedStyle| "slice".into(),
    "break-after" => |_s: &ComputedStyle| "auto".into(),
    "break-before" => |_s: &ComputedStyle| "auto".into(),
    "break-inside" => |_s: &ComputedStyle| "auto".into(),
    "caret-color" => |_s: &ComputedStyle| "auto".into(),
    "column-rule-color" => |s: &ComputedStyle| color(s.color),
    "column-rule-style" => |_s: &ComputedStyle| "none".into(),
    "column-rule-width" => |_s: &ComputedStyle| "0px".into(),
    "column-span" => |_s: &ComputedStyle| "none".into(),
    "columns" => |s: &ComputedStyle| s
        .column_width
        .map_or_else(|| "auto".to_owned(), length),
    "contain" => |s: &ComputedStyle| s.contain.css(),
    "contain-intrinsic-block-size" => |s: &ComputedStyle| s.intrinsic_logical(true),
    "contain-intrinsic-height" => |s: &ComputedStyle| s.contain_intrinsic[1].css(),
    "contain-intrinsic-inline-size" => |s: &ComputedStyle| s.intrinsic_logical(false),
    "contain-intrinsic-size" => |s: &ComputedStyle| s.intrinsic_size_css(),
    "contain-intrinsic-width" => |s: &ComputedStyle| s.contain_intrinsic[0].css(),
    "container" => |s: &ComputedStyle| {
        let names = if s.container_names.is_empty() { "none".into() } else { s.container_names.join(" ") };
        if s.container_type == crate::css::ContainerType::Normal { names }
        else { format!("{names} / {}", container_type(s.container_type)) }
    },
    "content-visibility" => |s: &ComputedStyle| s.content_visibility.as_css().into(),
    "counter-increment" => |_s: &ComputedStyle| "none".into(),
    "counter-reset" => |_s: &ComputedStyle| "none".into(),
    "counter-set" => |_s: &ComputedStyle| "none".into(),
    "cursor" => |s: &ComputedStyle| s.cursor.as_css().into(),
    "empty-cells" => |_s: &ComputedStyle| "show".into(),
    "filter" => |s: &ComputedStyle| if s.filters.is_empty() { "none".into() } else {
        s.filters.iter().copied().map(super::ColorFilter::css).collect::<Vec<_>>().join(" ")
    },
    "flex" => |s: &ComputedStyle| format!(
        "{} {} {}",
        number(s.flex_grow),
        number(s.flex_shrink),
        size(s.flex_basis)
    ),
    "flex-flow" => |s: &ComputedStyle| super::flex::flow_text(s.flex_direction.as_css(), s.flex_wrap.as_css()),
    "font-feature-settings" => |_s: &ComputedStyle| "normal".into(),
    "font-kerning" => |_s: &ComputedStyle| "auto".into(),
    "font-language-override" => |_s: &ComputedStyle| "normal".into(),
    "font-optical-sizing" => |_s: &ComputedStyle| "auto".into(),
    "font-palette" => |_s: &ComputedStyle| "normal".into(),
    "font-size-adjust" => |_s: &ComputedStyle| "none".into(),
    "font-width" => |_s: &ComputedStyle| "100%".into(),
    "font-synthesis" => |s: &ComputedStyle| s.typography.synthesis(),
    "font-synthesis-position" => |_s: &ComputedStyle| "auto".into(),
    "font-synthesis-small-caps" => |_s: &ComputedStyle| "auto".into(),
    "font-synthesis-style" => |_s: &ComputedStyle| "auto".into(),
    "font-synthesis-weight" => |_s: &ComputedStyle| "auto".into(),
    "font-variant" => |_s: &ComputedStyle| "normal".into(),
    "font-variant-alternates" => |_s: &ComputedStyle| "normal".into(),
    "font-variant-caps" => |_s: &ComputedStyle| "normal".into(),
    "font-variant-east-asian" => |_s: &ComputedStyle| "normal".into(),
    "font-variant-emoji" => |_s: &ComputedStyle| "normal".into(),
    "font-variant-ligatures" => |_s: &ComputedStyle| "normal".into(),
    "font-variant-numeric" => |_s: &ComputedStyle| "normal".into(),
    "font-variant-position" => |_s: &ComputedStyle| "normal".into(),
    "font-variation-settings" => |_s: &ComputedStyle| "normal".into(),
    "forced-color-adjust" => |_s: &ComputedStyle| "auto".into(),
    "grid" => |_s: &ComputedStyle| "none".into(),
    "grid-area" => |s: &ComputedStyle| super::grid::compose(&[s.grid_row.start.css(), s.grid_column.start.css(), s.grid_row.end.css(), s.grid_column.end.css()]),
    "grid-auto-rows" => |_s: &ComputedStyle| "auto".into(),
    "grid-column" => |s: &ComputedStyle| super::grid::compose(&[s.grid_column.start.css(), s.grid_column.end.css()]),
    "grid-column-end" => |s: &ComputedStyle| s.grid_column.end.css(),
    "grid-column-start" => |s: &ComputedStyle| s.grid_column.start.css(),
    "grid-row" => |s: &ComputedStyle| super::grid::compose(&[s.grid_row.start.css(), s.grid_row.end.css()]),
    "grid-row-end" => |s: &ComputedStyle| s.grid_row.end.css(),
    "grid-row-start" => |s: &ComputedStyle| s.grid_row.start.css(),
    "grid-template" => |_s: &ComputedStyle| "none".into(),
    "grid-template-areas" => |s: &ComputedStyle| s.grid_areas.css(),
    "margin-trim" => |_s: &ComputedStyle| "none".into(),
    "hanging-punctuation" => |_s: &ComputedStyle| "none".into(),
    "hyphenate-character" => |_s: &ComputedStyle| "auto".into(),
    "hyphenate-limit-lines" => |_s: &ComputedStyle| "no-limit".into(),
    "word-space-transform" => |_s: &ComputedStyle| "none".into(),
    "text-fit" => |_s: &ComputedStyle| "none".into(),
    "text-group-align" => |_s: &ComputedStyle| "none".into(),
    "text-align-all" => |s: &ComputedStyle| s.text_align.as_css().into(),
    "hyphenate-limit-chars" => |_s: &ComputedStyle| "auto".into(),
    "hyphens" => |_s: &ComputedStyle| "manual".into(),
    "image-orientation" => |_s: &ComputedStyle| "from-image".into(),
    "image-rendering" => |_s: &ComputedStyle| "auto".into(),
    "inline-size" => |s: &ComputedStyle| size(s.width),
    "justify-tracks" => |_s: &ComputedStyle| "normal".into(),
    "letter-spacing" => |s: &ComputedStyle| if s.font.letter_spacing == 0.0 { "normal".into() } else { css_px(s.font.letter_spacing) },
    "line-break" => |_s: &ComputedStyle| "auto".into(),
    "list-style-image" => |_s: &ComputedStyle| "none".into(),
    "margin-block-end" => |s: &ComputedStyle| size(s.margin[logical_side(s, false, true)]),
    "margin-block-start" => |s: &ComputedStyle| size(s.margin[logical_side(s, false, false)]),
    "margin-inline-end" => |s: &ComputedStyle| size(s.margin[logical_side(s, true, true)]),
    "margin-inline-start" => |s: &ComputedStyle| size(s.margin[logical_side(s, true, false)]),
    "padding-block-end" => |s: &ComputedStyle| size(s.padding[logical_side(s, false, true)]),
    "padding-block-start" => |s: &ComputedStyle| size(s.padding[logical_side(s, false, false)]),
    "padding-inline-end" => |s: &ComputedStyle| size(s.padding[logical_side(s, true, true)]),
    "padding-inline-start" => |s: &ComputedStyle| size(s.padding[logical_side(s, true, false)]),
    "inset-block-end" => |s: &ComputedStyle| size(s.inset[logical_side(s, false, true)]),
    "inset-block-start" => |s: &ComputedStyle| size(s.inset[logical_side(s, false, false)]),
    "inset-inline-end" => |s: &ComputedStyle| size(s.inset[logical_side(s, true, true)]),
    "inset-inline-start" => |s: &ComputedStyle| size(s.inset[logical_side(s, true, false)]),
    "marker-end" => |_s: &ComputedStyle| "none".into(),
    "marker-mid" => |_s: &ComputedStyle| "none".into(),
    "marker-start" => |_s: &ComputedStyle| "none".into(),
    "mask-border-outset" => |_s: &ComputedStyle| "0".into(),
    "mask-border-repeat" => |_s: &ComputedStyle| "stretch".into(),
    "mask-border-slice" => |_s: &ComputedStyle| "0".into(),
    "mask-border-source" => |_s: &ComputedStyle| "none".into(),
    "mask-border-width" => |_s: &ComputedStyle| "auto".into(),
    "mask-clip" => |_s: &ComputedStyle| "border-box".into(),
    "mask-composite" => |_s: &ComputedStyle| "add".into(),
    "mask-mode" => |_s: &ComputedStyle| "match-source".into(),
    "mask-origin" => |_s: &ComputedStyle| "border-box".into(),
    "mask-type" => |_s: &ComputedStyle| "luminance".into(),
    "math-depth" => |_s: &ComputedStyle| "0".into(),
    "math-shift" => |_s: &ComputedStyle| "normal".into(),
    "math-style" => |_s: &ComputedStyle| "normal".into(),
    "max-block-size" => |s: &ComputedStyle| size(s.max_height),
    "max-inline-size" => |s: &ComputedStyle| size(s.max_width),
    "min-block-size" => |s: &ComputedStyle| size(s.min_height),
    "min-inline-size" => |s: &ComputedStyle| size(s.min_width),
    "mix-blend-mode" => |_s: &ComputedStyle| "normal".into(),
    "object-view-box" => |_s: &ComputedStyle| "none".into(),
    "offset" => |_s: &ComputedStyle| "none".into(),
    "offset-anchor" => |_s: &ComputedStyle| "auto".into(),
    "offset-distance" => |s: &ComputedStyle| length(s.offset_distance),
    "offset-path" => |s: &ComputedStyle| s.offset_path.as_ref().map_or_else(|| "none".into(), |path| path.css()),
    "offset-position" => |_s: &ComputedStyle| "normal".into(),
    "offset-rotate" => |s: &ComputedStyle| s.offset_rotate.css(),
    "orphans" => |_s: &ComputedStyle| "2".into(),
    "outline-color" => |s: &ComputedStyle| color(s.color),
    "outline-offset" => |_s: &ComputedStyle| "0px".into(),
    "outline-style" => |_s: &ComputedStyle| "none".into(),
    "outline-width" => |_s: &ComputedStyle| "0px".into(),
    "overflow-anchor" => |_s: &ComputedStyle| "auto".into(),
    "overflow-clip-margin" => |s: &ComputedStyle| {
        let (origin, offset) = s.overflow_clip_margin;
        if origin == super::BackgroundBox::Padding {
            css_px(offset)
        } else if offset == 0. {
            origin.as_css().into()
        } else {
            format!("{} {}", origin.as_css(), css_px(offset))
        }
    },
    "overscroll-behavior" => |_s: &ComputedStyle| "auto".into(),
    "overscroll-behavior-x" => |_s: &ComputedStyle| "auto".into(),
    "overscroll-behavior-y" => |_s: &ComputedStyle| "auto".into(),
    "page" => |_s: &ComputedStyle| "auto".into(),
    "page-break-after" => |_s: &ComputedStyle| "auto".into(),
    "page-break-before" => |_s: &ComputedStyle| "auto".into(),
    "page-break-inside" => |_s: &ComputedStyle| "auto".into(),
    "paint-order" => |_s: &ComputedStyle| "normal".into(),
    "perspective" => |s: &ComputedStyle| s.typography.get("perspective").unwrap_or("none").into(),
    "perspective-origin" => |s: &ComputedStyle| s.perspective_origin.map(length).join(" "),
    "place-content" => |s: &ComputedStyle| s.place_css(0),
    "place-items" => |s: &ComputedStyle| s.place_css(2),
    "place-self" => |s: &ComputedStyle| s.place_css(4),
    "print-color-adjust" => |_s: &ComputedStyle| "economy".into(),
    "quotes" => |_s: &ComputedStyle| "auto".into(),
    "resize" => |_s: &ComputedStyle| "none".into(),
    "rotate" => |s: &ComputedStyle| s.rotate.map_or_else(|| "none".into(), |v| format!("{}deg", number(v))),
    "ruby-align" => |_s: &ComputedStyle| "space-around".into(),
    "ruby-position" => |_s: &ComputedStyle| "alternate".into(),
    "scale" => |s: &ComputedStyle| s.scale.map_or_else(|| "none".into(), |[x,y]| if x == y { number(x) } else { format!("{} {}", number(x), number(y)) }),
    "scroll-behavior" => |_s: &ComputedStyle| "auto".into(),
    "scroll-margin" => |s: &ComputedStyle| shorthand(s.scroll_margin.map(size)),
    "scroll-margin-block-end" => |s: &ComputedStyle| size(s.scroll_margin[logical_side(s, false, true)]),
    "scroll-margin-block-start" => |s: &ComputedStyle| size(s.scroll_margin[logical_side(s, false, false)]),
    "scroll-margin-bottom" => |s: &ComputedStyle| size(s.scroll_margin[2]),
    "scroll-margin-inline-end" => |s: &ComputedStyle| size(s.scroll_margin[logical_side(s, true, true)]),
    "scroll-margin-inline-start" => |s: &ComputedStyle| size(s.scroll_margin[logical_side(s, true, false)]),
    "scroll-margin-left" => |s: &ComputedStyle| size(s.scroll_margin[3]),
    "scroll-margin-right" => |s: &ComputedStyle| size(s.scroll_margin[1]),
    "scroll-margin-top" => |s: &ComputedStyle| size(s.scroll_margin[0]),
    "scroll-padding" => |s: &ComputedStyle| shorthand(s.scroll_padding.map(size)),
    "scroll-padding-block-end" => |s: &ComputedStyle| size(s.scroll_padding[logical_side(s, false, true)]),
    "scroll-padding-block-start" => |s: &ComputedStyle| size(s.scroll_padding[logical_side(s, false, false)]),
    "scroll-padding-bottom" => |s: &ComputedStyle| size(s.scroll_padding[2]),
    "scroll-padding-inline-end" => |s: &ComputedStyle| size(s.scroll_padding[logical_side(s, true, true)]),
    "scroll-padding-inline-start" => |s: &ComputedStyle| size(s.scroll_padding[logical_side(s, true, false)]),
    "scroll-padding-left" => |s: &ComputedStyle| size(s.scroll_padding[3]),
    "scroll-padding-right" => |s: &ComputedStyle| size(s.scroll_padding[1]),
    "scroll-padding-top" => |s: &ComputedStyle| size(s.scroll_padding[0]),
    "scroll-snap-align" => |_s: &ComputedStyle| "none".into(),
    "scroll-snap-stop" => |_s: &ComputedStyle| "normal".into(),
    "scroll-snap-type" => |_s: &ComputedStyle| "none".into(),
    "scroll-timeline" => |_s: &ComputedStyle| "none".into(),
    "scrollbar-color" => |_s: &ComputedStyle| "auto".into(),
    "scrollbar-gutter" => |_s: &ComputedStyle| "auto".into(),
    "scrollbar-width" => |s: &ComputedStyle| s.scrollbar_width.as_css().into(),
    "shape-image-threshold" => |_s: &ComputedStyle| "0".into(),
    "shape-margin" => |s: &ComputedStyle| length(s.shape_margin),
    "shape-outside" => |s: &ComputedStyle| s.float_shape.as_ref().map_or_else(|| "none".into(), |shape| shape.css()),
    "shape-rendering" => |_s: &ComputedStyle| "auto".into(),
    "tab-size" => |s: &ComputedStyle| match s.tab_size {
        super::TabSize::Spaces(n) => number(n),
        super::TabSize::Length(px) => css_px(px),
    },
    "table-layout" => |_s: &ComputedStyle| "auto".into(),
    "text-align-last" => |s: &ComputedStyle| s.text_align_last.as_css().into(),
    "text-anchor" => |_s: &ComputedStyle| "start".into(),
    "text-combine-upright" => |_s: &ComputedStyle| "none".into(),
    "text-decoration-color" => |s: &ComputedStyle| color(s.color),
    "text-decoration-skip-ink" => |_s: &ComputedStyle| "auto".into(),
    "text-decoration-style" => |_s: &ComputedStyle| "solid".into(),
    "text-decoration-thickness" => |_s: &ComputedStyle| "auto".into(),
    "text-emphasis" => |_s: &ComputedStyle| "none".into(),
    "text-emphasis-color" => |s: &ComputedStyle| color(s.color),
    "text-emphasis-position" => |_s: &ComputedStyle| "over right".into(),
    "text-emphasis-style" => |_s: &ComputedStyle| "none".into(),
    "text-indent" => |s: &ComputedStyle| {
        let mut indent = length(s.text_indent.length);
        if s.text_indent.hanging { indent.push_str(" hanging"); }
        if s.text_indent.each_line { indent.push_str(" each-line"); }
        indent
    },
    "text-justify" => |_s: &ComputedStyle| "auto".into(),
    "text-orientation" => |_s: &ComputedStyle| "mixed".into(),
    "text-rendering" => |_s: &ComputedStyle| "auto".into(),
    "text-shadow" => |s: &ComputedStyle| s.text_shadows.as_ref().map_or_else(|| "none".into(), |list| list.iter().map(|shadow| shadow.css()).collect::<Vec<_>>().join(", ")),
    "text-size-adjust" => |_s: &ComputedStyle| "auto".into(),
    "text-spacing-trim" => |_s: &ComputedStyle| "normal".into(),
    "text-underline-offset" => |_s: &ComputedStyle| "auto".into(),
    "text-underline-position" => |_s: &ComputedStyle| "auto".into(),
    "text-wrap" => |s: &ComputedStyle| s.typography.wrap(s.white_space.nowrap()),
    "text-wrap-mode" => |s: &ComputedStyle| if s.white_space.nowrap() { "nowrap".into() } else { "wrap".into() },
    "text-wrap-style" => |_s: &ComputedStyle| "auto".into(),
    "touch-action" => |_s: &ComputedStyle| "auto".into(),
    "transform-box" => |_s: &ComputedStyle| "view-box".into(),
    "transform-style" => |_s: &ComputedStyle| "flat".into(),
    "transition" => |_s: &ComputedStyle| "all 0s ease 0s".into(),
    "translate" => |s: &ComputedStyle| s.translate.map_or_else(|| "none".into(), |[x,y]| if y == Length::ZERO { length(x) } else { format!("{} {}", length(x), length(y)) }),
    "unicode-bidi" => |s: &ComputedStyle| s.unicode_bidi.as_css().into(),
    "vertical-align" => |s: &ComputedStyle| match s.vertical_align {
        super::VerticalAlign::Baseline => "baseline".into(),
        super::VerticalAlign::Top => "top".into(),
        super::VerticalAlign::Bottom => "bottom".into(),
        super::VerticalAlign::TextTop => "text-top".into(),
        super::VerticalAlign::TextBottom => "text-bottom".into(),
        super::VerticalAlign::Middle => "middle".into(),
        super::VerticalAlign::BaselineMiddle => "-webkit-baseline-middle".into(),
        super::VerticalAlign::Sub => "sub".into(),
        super::VerticalAlign::Super => "super".into(),
        super::VerticalAlign::Shift(offset) => length(offset),
    },
    "view-timeline" => |_s: &ComputedStyle| "none".into(),
    "view-transition-name" => |_s: &ComputedStyle| "none".into(),
    "white-space-collapse" => |s: &ComputedStyle| s.white_space.collapse().into(),
    "widows" => |_s: &ComputedStyle| "2".into(),
    "will-change" => |s: &ComputedStyle| s.typography.get("will-change").unwrap_or("auto").into(),
    "word-spacing" => |s: &ComputedStyle| css_px(s.font.word_spacing),
    "zoom" => |s: &ComputedStyle| number(s.zoom.own),
    "-webkit-appearance" => |_s: &ComputedStyle| "none".into(),
    "-webkit-background-clip" => |_s: &ComputedStyle| "border-box".into(),
    "-webkit-border-horizontal-spacing" => |_s: &ComputedStyle| "0px".into(),
    "-webkit-border-vertical-spacing" => |_s: &ComputedStyle| "0px".into(),
    "-webkit-box-align" => |_s: &ComputedStyle| "stretch".into(),
    "-webkit-box-direction" => |_s: &ComputedStyle| "normal".into(),
    "-webkit-box-flex" => |_s: &ComputedStyle| "0".into(),
    "-webkit-box-pack" => |_s: &ComputedStyle| "start".into(),
    "-webkit-font-smoothing" => |_s: &ComputedStyle| "auto".into(),
    "-webkit-locale" => |_s: &ComputedStyle| "auto".into(),
    "-webkit-mask-box-image" => |_s: &ComputedStyle| "none".into(),
    "-webkit-print-color-adjust" => |_s: &ComputedStyle| "economy".into(),
    "-webkit-rtl-ordering" => |_s: &ComputedStyle| "logical".into(),
    "-webkit-tap-highlight-color" => |_s: &ComputedStyle| "rgba(0, 0, 0, 0.18)".into(),
    "-webkit-text-fill-color" => |s: &ComputedStyle| color(s.color),
    "-webkit-text-stroke-color" => |s: &ComputedStyle| color(s.color),
    "-webkit-text-stroke-width" => |_s: &ComputedStyle| "0px".into(),
    "-webkit-user-modify" => |_s: &ComputedStyle| "read-only".into(),
    "-webkit-writing-mode" => |s: &ComputedStyle| s.writing_mode.as_css().into(),
}

pub(super) fn image_source(image: &PaintImage) -> String {
    image.source.as_ref().map_or_else(
        || "none".to_owned(),
        |url| serialize_components(&[Component::Token(Token::Url(url.to_string()))]),
    )
}

pub(super) fn image_position(image: &PaintImage) -> String {
    let [x, y] = image.position;
    format!("{} {}", length(x), length(y))
}

pub(super) fn image_repeat(image: &PaintImage) -> String {
    use super::Repeat::{NoRepeat, Repeat};
    match image.repeat {
        [Repeat, NoRepeat] => "repeat-x".into(),
        [NoRepeat, Repeat] => "repeat-y".into(),
        [x, y] if x == y => x.as_css().into(),
        [x, y] => format!("{} {}", x.as_css(), y.as_css()),
    }
}

pub(super) fn image_size(image: &PaintImage) -> String {
    match image.size {
        PaintSize::Contain => "contain".into(),
        PaintSize::Cover => "cover".into(),
        PaintSize::Dimensions([x, Size::Auto]) => size(x),
        PaintSize::Dimensions([x, y]) => format!("{} {}", size(x), size(y)),
    }
}

impl ComputedStyle {
    pub(crate) fn typed_value(&self, name: &str) -> Option<String> {
        if let Some(side) = match name {
            "border-top-color" => Some(0),
            "border-right-color" => Some(1),
            "border-bottom-color" => Some(2),
            "border-left-color" => Some(3),
            _ => None,
        } && self.border[side].color.is_none()
        {
            return Some("currentcolor".into());
        }
        if name.ends_with("-color") && self.typography.get(name) == Some("currentcolor") {
            return Some("currentcolor".into());
        }
        self.serialized(name)
    }

    pub(crate) fn serialized(&self, name: &str) -> Option<String> {
        if let [first, second] = crate::css::cssom::group(name)
            && (name.contains("-block") || name.contains("-inline"))
        {
            let a = self.serialized(first)?;
            let b = self.serialized(second)?;
            return Some(if a == b { a } else { format!("{a} {b}") });
        }
        if name == "caret-color" {
            let value = self.typography.get(name).unwrap_or("auto");
            return Some(if value == "auto" {
                color(self.color)
            } else {
                value.replace("currentcolor", &color(self.color))
            });
        }
        if name == "outline-color" && self.typography.get(name).is_none_or(|c| c == "auto") {
            return Some(if self.typography.get("outline-style") == Some("auto") {
                "auto".into()
            } else {
                color(self.color)
            });
        }
        let longhands = super::decorations::longhands(name);
        if !longhands.is_empty() {
            let values = longhands
                .iter()
                .map(|key| {
                    if *key == "text-decoration-color"
                        && self.typography.get(key).is_none_or(|c| c == "currentcolor")
                    {
                        Some("currentcolor".into())
                    } else {
                        self.serialized(key)
                    }
                })
                .collect::<Option<Vec<_>>>()?;
            if name == "text-emphasis" {
                return Some(values.join(" "));
            }
            return Some(super::decorations::compose(name, &values));
        }
        if name == "text-emphasis-style"
            && let Some(fill @ ("filled" | "open")) = self.typography.get(name)
        {
            let shape = if self.writing_mode == super::WritingMode::HorizontalTb {
                "circle"
            } else {
                "sesame"
            };
            return Some(if fill == "open" {
                format!("open {shape}")
            } else {
                shape.into()
            });
        }
        if matches!(name, "grid-template" | "grid") {
            let values = crate::css::cssom::group(name)
                .iter()
                .map(|k| self.serialized(k))
                .collect::<Option<Vec<_>>>()?;
            return super::grid::template::compose(&values);
        }
        if matches!(name, "outline-width" | "column-rule-width")
            && self.typography.get(name).is_none()
        {
            return Some("3px".into());
        }
        if matches!(name, "font" | "font-variant") {
            return Some(super::font::serialized(self, name));
        }
        let name = if name == "font-stretch" {
            "font-width"
        } else {
            name
        };
        if name == "color"
            && let Some(value) = &self.precise_color
        {
            return Some(value.css());
        }
        if name == "background-color"
            && let Some(value) = &self.precise_background
        {
            return Some(value.css());
        }
        if name.ends_with("-color") && self.typography.get(name) == Some("currentcolor") {
            return Some(color(self.color));
        }
        if name == "overscroll-behavior" {
            let x = self
                .typography
                .get("overscroll-behavior-x")
                .unwrap_or("auto");
            let y = self
                .typography
                .get("overscroll-behavior-y")
                .unwrap_or("auto");
            return Some(if x == y { x.into() } else { format!("{x} {y}") });
        }
        if name.starts_with("--") {
            let mut output = String::new();
            components(self.custom.get(name)?, &mut output);
            return Some(output);
        }
        self.typography
            .get(name)
            .map(str::to_owned)
            .or_else(|| self.known_value(name))
    }

    pub(crate) fn custom_names(&self) -> Vec<&str> {
        let mut names = self.custom.keys().map(String::as_str).collect::<Vec<_>>();
        names.sort_unstable();
        names
    }
}

fn svg_paint(paint: Option<Color>, initial: &str) -> String {
    match paint {
        None => initial.into(),
        Some(Color(.., 0)) => "none".into(),
        Some(paint) => color(paint),
    }
}

pub(super) fn number(value: f64) -> String {
    if value == 0.0 {
        "0".into()
    } else {
        value.to_string()
    }
}

pub(crate) fn css_px(value: f64) -> String {
    format!("{}px", super::math_serialization::number(value))
}

pub(super) fn color(Color(red, green, blue, alpha): Color) -> String {
    if alpha == 255 {
        return format!("rgb({red}, {green}, {blue})");
    }
    let fraction = f64::from(alpha) / 255.0;
    let alpha = (0..=3)
        .find_map(|places| {
            let scale = 10_f64.powi(places);
            let rounded = (fraction * scale).round() / scale;
            ((rounded * 255.0).round() as u8 == alpha).then_some(rounded)
        })
        .unwrap_or(fraction);
    format!("rgba({red}, {green}, {blue}, {alpha})")
}

/// Physical side for a logical start/end edge under the element's writing mode.
fn logical_side(style: &ComputedStyle, inline: bool, end: bool) -> usize {
    use crate::css::computed::WritingMode;
    let indices = match (style.writing_mode, inline, style.right_to_left) {
        (WritingMode::HorizontalTb, true, false) => [3, 1],
        (WritingMode::HorizontalTb, true, true) => [1, 3],
        (WritingMode::HorizontalTb, false, _) => [0, 2],
        (_, true, false) => [0, 2],
        (_, true, true) => [2, 0],
        (WritingMode::VerticalRl, false, _) => [1, 3],
        (WritingMode::VerticalLr, false, _) => [3, 1],
    };
    indices[usize::from(end)]
}

fn border_side(style: &ComputedStyle, side: usize) -> String {
    format!(
        "{} {} {}",
        border_width(style, side),
        border_style(style, side),
        border_color(style, side)
    )
}

fn border_width(style: &ComputedStyle, side: usize) -> String {
    let border = style.border[side];
    if border.style.visible() {
        length(border.width)
    } else {
        "0px".into()
    }
}

fn border_style(style: &ComputedStyle, side: usize) -> String {
    style.border[side].style.as_css().into()
}

fn border_color(style: &ComputedStyle, side: usize) -> String {
    color(style.border[side].color.unwrap_or(style.color))
}

pub(super) fn shorthand(values: [String; 4]) -> String {
    if values.iter().all(|value| *value == values[0]) {
        return values[0].clone();
    }
    if values[0] == values[2] && values[1] == values[3] {
        if values[0] == values[1] {
            return values[0].clone();
        }
        return format!("{} {}", values[0], values[1]);
    }
    if values[1] == values[3] {
        return values[..3].join(" ");
    }
    values.join(" ")
}

pub(super) fn grid_auto_flow(flow: &GridAutoFlow) -> String {
    let axis = if flow.column { "column" } else { "row" };
    if flow.dense && !flow.column {
        "dense".into()
    } else if flow.dense {
        format!("{axis} dense")
    } else {
        axis.into()
    }
}

fn container_type(value: ContainerType) -> String {
    match value {
        ContainerType::Normal => "normal",
        ContainerType::InlineSize => "inline-size",
        ContainerType::Size => "size",
    }
    .into()
}

fn filters(list: &[super::ColorFilter]) -> String {
    if list.is_empty() {
        return "none".into();
    }
    list.iter()
        .map(|filter| filter.css())
        .collect::<Vec<_>>()
        .join(" ")
}

fn seconds(value: f64) -> String {
    format!("{}s", number(value))
}

pub(super) fn length(value: Length) -> String {
    match (value.pixels, value.percent) {
        (pixels, 0.0) => css_px(pixels),
        (0.0, percent) => format!("{}%", super::math_serialization::number(percent * 100.0)),
        (pixels, percent) => format!(
            "calc({}% {} {}px)",
            super::math_serialization::number(percent * 100.0),
            if pixels < 0.0 { "-" } else { "+" },
            number(pixels.abs())
        ),
    }
}

pub(super) fn size(value: Size) -> String {
    match value {
        Size::Auto => "auto".into(),
        Size::Length(value) => length(value),
        Size::ZeroPercent => "0%".into(),
        Size::MinContent => "min-content".into(),
        Size::MaxContent => "max-content".into(),
        Size::FitContentLimit(v) => format!("fit-content({})", length(v)),
        Size::FitContent => "fit-content".into(),
        Size::Content => "content".into(),
        Size::Stretch => "stretch".into(),
        Size::StretchLimit(v) => format!("stretch({})", length(v)),
        Size::Min(a, b) => format!("min({}, {})", length(a), length(b)),
        Size::Max(a, b) => format!("max({}, {})", length(a), length(b)),
        Size::Clamp(a, b, c) => format!("clamp({}, {}, {})", length(a), length(b), length(c)),
    }
}

fn corner_radius([horizontal, vertical]: [Length; 2]) -> String {
    if horizontal == vertical {
        length(horizontal)
    } else {
        format!("{} {}", length(horizontal), length(vertical))
    }
}

fn radius(values: [[Length; 2]; 4]) -> String {
    let horizontal = values.map(|corner| corner[0]);
    let vertical = values.map(|corner| corner[1]);
    let serialize = |axis: [Length; 4]| {
        let [tl, tr, br, bl] = axis;
        let count = if tr != bl {
            4
        } else if tl != br {
            3
        } else if tl != tr {
            2
        } else {
            1
        };
        axis[..count]
            .iter()
            .copied()
            .map(length)
            .collect::<Vec<_>>()
            .join(" ")
    };
    if horizontal == vertical {
        serialize(horizontal)
    } else {
        format!("{} / {}", serialize(horizontal), serialize(vertical))
    }
}

pub(super) fn gradient(value: &LinearGradient) -> String {
    value.css.clone()
}

fn maximum(value: Size) -> String {
    if matches!(value, Size::Auto) {
        "none".into()
    } else {
        size(value)
    }
}

pub(in crate::css) fn identifier(text: &str, output: &mut String) {
    for (index, ch) in text.chars().enumerate() {
        if ch == '\0' {
            output.push('\u{fffd}');
        } else if ch.is_ascii_control()
            || ch.is_ascii_digit() && (index == 0 || (index == 1 && text.starts_with('-')))
        {
            let _ = write!(output, "\\{:x} ", ch as u32);
        } else {
            if (ch.is_ascii() && !ch.is_ascii_alphanumeric() && !matches!(ch, '-' | '_'))
                || text == "-"
            {
                output.push('\\');
            }
            output.push(ch);
        }
    }
}

pub(in crate::css) fn quoted(text: &str, output: &mut String) {
    output.push('"');
    for ch in text.chars() {
        match ch {
            '"' | '\\' => {
                output.push('\\');
                output.push(ch);
            }
            ch if ch.is_control() => {
                let _ = write!(output, "\\{:x} ", ch as u32);
            }
            ch => output.push(ch),
        }
    }
    output.push('"');
}

pub(in crate::css) fn serialize_components(values: &[Component]) -> String {
    let mut output = String::new();
    components(values, &mut output);
    output
}

pub(in crate::css) fn components(values: &[Component], output: &mut String) {
    for value in values {
        match value {
            Component::Block { open, values } => {
                output.push(*open);
                components(values, output);
                output.push(match open {
                    '(' => ')',
                    '[' => ']',
                    _ => '}',
                });
            }
            Component::Function { name, arguments } => {
                identifier(name, output);
                output.push('(');
                components(arguments, output);
                output.push(')');
            }
            Component::Token(token) => match token {
                Token::Whitespace => output.push(' '),
                Token::Ident(value) => identifier(value, output),
                Token::AtKeyword(value) => {
                    output.push('@');
                    identifier(value, output);
                }
                Token::Hash { value, .. } => {
                    output.push('#');
                    identifier(value, output);
                }
                Token::String(value) => quoted(value, output),
                Token::Url(value) => {
                    output.push_str("url(");
                    quoted(value, output);
                    output.push(')');
                }
                Token::Number(value) => output.push_str(&value.spelling),
                Token::Percentage(value) => {
                    output.push_str(&value.spelling);
                    output.push('%');
                }
                Token::Dimension(value, unit) => {
                    output.push_str(&value.spelling);
                    identifier(unit, output);
                }
                Token::Colon => output.push(':'),
                Token::Semicolon => output.push(';'),
                Token::Comma => output.push(','),
                Token::Delim(ch) | Token::Open(ch) | Token::Close(ch) => output.push(*ch),
                Token::Cdo => output.push_str("<!--"),
                Token::Cdc => output.push_str("-->"),
                Token::Function(_) | Token::BadString | Token::BadUrl => {}
            },
        }
    }
}

fn transform(ops: &[TransformOp]) -> String {
    if ops.is_empty() {
        return "none".into();
    }
    ops.iter()
        .map(|op| match op {
            TransformOp::Translate(x, y) => format!("translate({}, {})", length(*x), length(*y)),
            TransformOp::Scale(x, y) => format!("scale({}, {})", number(*x), number(*y)),
            TransformOp::Rotate(degrees) => format!("rotate({}deg)", number(*degrees)),
            TransformOp::Matrix(m) => format!(
                "matrix({})",
                m.iter().map(|n| number(*n)).collect::<Vec<_>>().join(", ")
            ),
            TransformOp::Translate3(x, y, z) => {
                format!(
                    "translate3d({}, {}, {})",
                    length(*x),
                    length(*y),
                    css_px(*z)
                )
            }
            TransformOp::Scale3(x, y, z) => {
                format!("scale3d({}, {}, {})", number(*x), number(*y), number(*z))
            }
            TransformOp::Rotate3([x, y, z], degrees) => format!(
                "rotate3d({}, {}, {}, {}deg)",
                number(*x),
                number(*y),
                number(*z),
                number(*degrees)
            ),
            TransformOp::Matrix3(m) => format!(
                "matrix3d({})",
                m.iter().map(|n| number(*n)).collect::<Vec<_>>().join(", ")
            ),
            TransformOp::Perspective(depth) if depth.is_infinite() => "perspective(none)".into(),
            TransformOp::Perspective(depth) => format!("perspective({})", css_px(*depth)),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn box_shadow(shadow: &BoxShadow) -> String {
    format!(
        "{} {} {} {} {}{}",
        color(shadow.color),
        length(shadow.offset[0]),
        length(shadow.offset[1]),
        css_px(shadow.blur),
        css_px(shadow.spread),
        if shadow.inset { " inset" } else { "" }
    )
}

fn animations(style: &ComputedStyle, css: impl Fn(&animation::Animation) -> String) -> String {
    let others = style.more_animations.iter().flat_map(|list| list.iter());
    std::iter::once(&style.animation)
        .chain(others)
        .map(css)
        .collect::<Vec<_>>()
        .join(", ")
}

fn timing(value: &animation::Timing) -> String {
    match value {
        animation::Timing::Bezier([x1, y1, x2, y2]) => format!(
            "cubic-bezier({}, {}, {}, {})",
            number(*x1),
            number(*y1),
            number(*x2),
            number(*y2)
        ),
        animation::Timing::Steps(count, jump) => format!(
            "steps({}, {})",
            number(*count),
            match jump {
                animation::Jump::Start => "start",
                animation::Jump::End => "end",
                animation::Jump::None => "jump-none",
                animation::Jump::Both => "jump-both",
            }
        ),
        animation::Timing::Linear(points) => format!(
            "linear({})",
            points
                .iter()
                .map(|(at, output)| format!("{} {}%", number(*output), number(at * 100.0)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}
