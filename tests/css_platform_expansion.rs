use hayate::{
    css::{Cascade, Color, ComputedStyle, Font, TransformOp, Viewport},
    html::parse,
    js::{Limits, ScriptPage},
    layout::{FragmentKind, TextMeasurer, TextMetrics, layout},
};

fn style(declarations: &str) -> ComputedStyle {
    let document = parse(&format!(
        "<!doctype html><div id=target style=\"{declarations}\"></div>"
    ));
    let viewport = Viewport {
        width: 400.0,
        height: 200.0,
    };
    Cascade::for_viewport(&document, viewport).computed(
        &document,
        document.element_by_id("target").unwrap(),
        &ComputedStyle::default(),
        16.0,
        viewport,
    )
}

fn color(value: &str) -> Color {
    style(&format!("color:{value}")).color
}

fn close_color(actual: Color, expected: Color, tolerance: u8, description: &str) {
    for (actual, expected) in [actual.0, actual.1, actual.2, actual.3]
        .into_iter()
        .zip([expected.0, expected.1, expected.2, expected.3])
    {
        assert!(
            actual.abs_diff(expected) <= tolerance,
            "{description}: channel {actual}, expected {expected}"
        );
    }
}

#[test]
fn hsl_and_hwb_convert_hue_units_clamp_channels_and_normalize_white_black() {
    for (input, expected) in [
        ("hsl(120 100% 50%)", Color(0, 255, 0, 255)),
        ("hsla(.5turn, 100%, 50%, .25)", Color(0, 255, 255, 64)),
        ("hsl(-60deg 100% 50% / 50%)", Color(255, 0, 255, 128)),
        ("hsl(100grad 100% 50%)", Color(128, 255, 0, 255)),
        (
            "hsl(3.141592653589793rad 100% 50%)",
            Color(0, 255, 255, 255),
        ),
        ("hsl(480 100 50)", Color(0, 255, 0, 255)),
        ("hsl(20 -50% 150%)", Color::WHITE),
        ("hwb(0 20% 30%)", Color(179, 51, 51, 255)),
        ("hwb(300 80% 80% / .5)", Color(128, 128, 128, 128)),
        ("hwb(120 20 30)", Color(51, 179, 51, 255)),
        ("hwb(0 100% 0%)", Color::WHITE),
    ] {
        close_color(color(input), expected, 1, input);
    }
    // Upstream css/css-color/parsing/color-computed-hwb.html cases. Check
    // exact bytes, including the 127.5 -> 128 rounding boundary.
    for (input, gray) in [
        ("hwb(0 200% 100%)", 170),
        ("hwb(0 100% 200%)", 85),
        ("hwb(0 150% 50%)", 191),
        ("hwb(0 50% 150%)", 64),
        ("hwb(0 180% 120%)", 153),
        ("hwb(0 50% 50%)", 128),
    ] {
        assert_eq!(color(input), Color(gray, gray, gray, 255), "{input}");
    }
}

#[test]
fn lab_oklab_and_xyz_agree_with_the_color4_reference_sample() {
    // CSS Color 4 §10.10 lists these as equivalent to #7654cd. This checks
    // conversion through both white points, not only parsing function names.
    // https://www.w3.org/TR/css-color-4/#predefined-xyz
    for input in [
        "lab(44.35772% 36.0479 -58.9859)",
        "lab(44.35772 28.83832% -47.18872%)",
        "oklab(54.43237% .0681665 -.1656703)",
        "oklab(.5443237 17.041625% -41.417575%)",
        "color(xyz-d50 .2004941 .140872 .4470838)",
        "color(xyz-d65 .216595 .1459994 .594365)",
        "color(xyz .216595 .1459994 .594365)",
    ] {
        close_color(color(input), Color(118, 84, 205, 255), 1, input);
    }
    for (input, expected) in [
        ("lab(50% 0 0)", Color(119, 119, 119, 255)),
        ("lch(50% 0 300)", Color(119, 119, 119, 255)),
        ("oklab(50% 0 0 / 25%)", Color(99, 99, 99, 64)),
        ("oklch(.5 0 200)", Color(99, 99, 99, 255)),
        ("lab(-20% 0 0)", Color::BLACK),
        ("oklch(120% .2 60)", Color::WHITE),
    ] {
        close_color(color(input), expected, 1, input);
    }
    assert_eq!(color("lch(60% 40 30)"), color("lab(60% 34.6410161514 20)"));
    assert_eq!(
        color("oklch(.6 .2 30)"),
        color("oklab(.6 .173205080757 .1)")
    );
    assert_eq!(
        color("oklch(.6 50% .083333333333turn)"),
        color("oklch(.6 .2 30)")
    );
}

#[test]
fn predefined_rgb_spaces_apply_their_transfer_functions_and_white_points() {
    for space in [
        "srgb",
        "srgb-linear",
        "display-p3",
        "display-p3-linear",
        "a98-rgb",
        "prophoto-rgb",
        "rec2020",
    ] {
        close_color(
            color(&format!("color({space} 1 1 1)")),
            Color::WHITE,
            1,
            space,
        );
        assert_eq!(
            color(&format!("color({space} 0 0 0)")),
            Color::BLACK,
            "{space}"
        );
    }
    for (input, expected) in [
        ("color(srgb 20% 40% 60% / 50%)", Color(51, 102, 153, 128)),
        (
            "color(srgb-linear .214041140482 .214041140482 .214041140482)",
            Color(128, 128, 128, 255),
        ),
        (
            "color(display-p3 .91748756 .20028681 .13856059)",
            Color(255, 0, 0, 255),
        ),
        (
            "color(display-p3-linear .82259287 .03319951 .01708535)",
            Color(255, 0, 0, 255),
        ),
        ("color(a98-rgb .5 .5 .5)", Color(129, 129, 129, 255)),
        ("color(prophoto-rgb .5 .5 .5)", Color(146, 146, 146, 255)),
        // The December 2026 Color 4 definition uses BT.1886's gamma 2.4.
        ("color(rec2020 .5 .5 .5)", Color(120, 120, 120, 255)),
    ] {
        close_color(color(input), expected, 1, input);
    }
}

#[test]
fn wide_gamut_colors_are_mapped_at_output_without_clipping_nested_mix_inputs() {
    assert_eq!(
        color("color-mix(in srgb, color(srgb 2 0 0), black)"),
        Color(255, 0, 0, 255)
    );
    assert_eq!(
        color("color-mix(in srgb, color(srgb -1 0 0), red)"),
        Color::BLACK
    );
    let mapped = color("color(display-p3 1 0 0)");
    // Local-MINDE retains more of P3 red's perceived lightness than simple
    // component clipping to #ff0000. The mapped color is still a red.
    assert_eq!(mapped.0, 255);
    assert!(mapped.1 > 0 && mapped.1 < 80 && mapped.2 < 80, "{mapped:?}");
    assert_eq!(
        color("color-mix(in srgb, color-mix(in srgb, red 1%, transparent), blue 1%)"),
        Color(127, 0, 128, 5)
    );
}

#[test]
fn color_mix_supports_linear_perceptual_and_polar_interpolation() {
    for (input, expected) in [
        ("color-mix(in srgb, red, blue)", Color(128, 0, 128, 255)),
        (
            "color-mix(in srgb-linear, red, blue)",
            Color(188, 0, 188, 255),
        ),
        ("color-mix(in xyz, red, blue)", Color(188, 0, 188, 255)),
        ("color-mix(in oklab, red, blue)", Color(140, 83, 162, 255)),
        ("color-mix(in hsl, red, blue)", Color(255, 0, 255, 255)),
        ("color-mix(in hwb, black, red)", Color(128, 0, 0, 255)),
        (
            "color-mix(in hsl longer hue, red, blue)",
            Color(0, 255, 0, 255),
        ),
        (
            "color-mix(in hsl increasing hue, red, blue)",
            Color(0, 255, 0, 255),
        ),
        (
            "color-mix(in hsl decreasing hue, red, blue)",
            Color(255, 0, 255, 255),
        ),
        (
            "color-mix(in hsl, hsl(350 100% 50%), hsl(10 100% 50%))",
            Color(255, 0, 0, 255),
        ),
        (
            "color-mix(in hsl longer hue, hsl(350 100% 50%), hsl(10 100% 50%))",
            Color(0, 255, 255, 255),
        ),
        (
            "color-mix(in hsl, hsl(0 100% 50% / 25%), hsl(120 100% 50% / 75%))",
            Color(255, 255, 0, 128),
        ),
    ] {
        close_color(color(input), expected, 1, input);
    }
    for space in [
        "lab",
        "lch",
        "oklab",
        "oklch",
        "display-p3",
        "display-p3-linear",
        "a98-rgb",
        "prophoto-rgb",
        "rec2020",
        "xyz-d50",
        "xyz-d65",
    ] {
        close_color(
            color(&format!("color-mix(in {space}, red 25%, red 25%)")),
            Color(255, 0, 0, 128),
            1,
            space,
        );
    }
}

#[test]
fn color_mix_carries_powerless_hues_and_uses_premultiplied_alpha() {
    // Only conversion produces a missing hue. A hue authored in the
    // interpolation space is retained even at zero chroma.
    assert_eq!(
        color("color-mix(in oklch, oklab(.4 0 0), oklch(.6 .2 120))"),
        color("oklch(.5 .1 120)")
    );
    assert_eq!(
        color("color-mix(in oklch, oklch(.4 0 10), oklch(.6 .2 120))"),
        color("oklch(.5 .1 65)")
    );
    assert_eq!(
        color("color-mix(in lch, lch(40 0 10), lch(60 20 120))"),
        color("lch(50 10 65)")
    );
    assert_eq!(
        color("color-mix(in hsl, hsl(0 0% 50%), red)"),
        Color(191, 64, 64, 255)
    );
    assert_eq!(
        color("color-mix(in oklab, transparent 75%, red)"),
        Color(255, 0, 0, 64)
    );
    assert_eq!(color("color-mix(in oklab, red 20%, blue 30%)").3, 128);
    assert_eq!(color("color-mix(in oklab, red 80%, blue 80%)").3, 255);
    let computed =
        style("color:oklch(.6 .1 40);border:1px solid color-mix(in oklab,currentColor,white)");
    assert_eq!(
        computed.border[0].color,
        Some(color("color-mix(in oklab,oklch(.6 .1 40),white)"))
    );
}

#[test]
fn math_functions_resolve_lengths_percentages_and_scalar_compositions() {
    for (input, expected) in [
        ("round(up, 23px, 10px)", 30.0),
        ("round(down, 23px, 10px)", 20.0),
        ("round(to-zero, 25px, 10px)", 20.0),
        ("round(25px, 10px)", 30.0),
        ("round(25px, -10px)", 30.0),
        ("round(1px, 1e-320px)", 1.0),
        ("mod(-23px, 10px)", 7.0),
        ("abs(-25px)", 25.0),
        ("calc(sign(-5px) * -10px)", 10.0),
        ("hypot(3px, 4px, 12px)", 13.0),
        ("calc(pow(2, 3) * 10px)", 80.0),
        ("calc(sqrt(81) * 1px)", 9.0),
        ("calc(log(8, 2) * 10px)", 30.0),
        ("calc(log(exp(2)) * 10px)", 20.0),
        ("calc(exp(0) * 10px)", 10.0),
        ("calc(sin(30deg) * 100px)", 50.0),
        ("calc(cos(60deg) * 100px)", 50.0),
        ("calc(tan(45deg) * 10px)", 10.0),
        ("calc(sin(atan2(3,4)) * 100px)", 60.0),
        ("round(100px / 3, 1px)", 33.0),
        ("hypot(30%,40%)", 200.0),
        ("mod(55%,20%)", 60.0),
        ("calc((120px / 30px) * 10px)", 40.0),
        ("calc((45deg / 15deg) * 10px)", 30.0),
        ("calc(round(2.5) * 10px)", 30.0),
        ("min(100px,max(20px,hypot(3px,4px)))", 20.0),
        ("clamp(10px,round(26px,10px),25px)", 25.0),
        ("abs(-20px - 10%)", 60.0),
        ("abs(0px - 10%)", 40.0),
    ] {
        let actual = style(&format!("width:{input}"))
            .width
            .resolve(400.0)
            .unwrap_or(f64::NAN);
        assert!(
            (actual - expected).abs() < 0.00001,
            "{input}: {actual}, expected {expected}"
        );
    }
    assert_eq!(
        style("font-size:20px;width:hypot(3em,4em)")
            .width
            .resolve(400.0),
        Some(100.0)
    );
    for unit in ["svmin", "lvmin", "dvmin"] {
        assert_eq!(
            style(&format!("width:10{unit}")).width.resolve(400.0),
            Some(20.0)
        );
    }
    for unit in ["svmax", "lvmax", "dvmax"] {
        assert_eq!(
            style(&format!("width:10{unit}")).width.resolve(400.0),
            Some(40.0)
        );
    }
}

#[test]
fn signed_rounding_modulus_and_remainder_have_distinct_results() {
    for (input, expected) in [
        ("round(-25px,10px)", -20.0),
        ("round(down,-25px,10px)", -30.0),
        ("round(up,-25px,10px)", -20.0),
        ("round(to-zero,-25px,10px)", -20.0),
        ("mod(-23px,10px)", 7.0),
        ("rem(-23px,10px)", -3.0),
        ("mod(23px,-10px)", -7.0),
        ("rem(23px,-10px)", 3.0),
    ] {
        assert_eq!(
            style(&format!("margin-left:{input}")).margin[3].resolve(400.0),
            Some(expected),
            "{input}"
        );
    }
}

#[test]
fn angle_math_reaches_transforms_and_scalar_math_reaches_opacity_and_colors() {
    for (input, expected) in [
        ("asin(.5)", 30.0),
        ("acos(.5)", 60.0),
        ("atan(1)", 45.0),
        ("atan2(1px,1px)", 45.0),
        ("calc(.25turn + 30deg)", 120.0),
        ("round(95deg,10deg)", 100.0),
        ("mod(-30deg,360deg)", 330.0),
    ] {
        let computed = style(&format!("transform:rotate({input})"));
        let [TransformOp::Rotate(angle)] = computed.transform.as_slice() else {
            panic!("missing transform: {input}")
        };
        assert!(
            (angle - expected).abs() < 0.00001,
            "{input}: {angle}, expected {expected}"
        );
    }
    assert_eq!(style("opacity:min(.8,max(.2,.6))").opacity, 0.6);
    assert_eq!(style("opacity:calc(50% + 25%)").opacity, 0.75);
    assert_eq!(
        style("transform:scale(sqrt(4))").transform,
        [TransformOp::Scale(2.0, 2.0)]
    );
    assert_eq!(
        color("rgb(calc(100% / 2) 0 calc(50 + 50) / calc(.5))"),
        Color(128, 0, 100, 128)
    );
    assert_eq!(
        color("hsl(calc(30deg + 90deg) 100% 50%)"),
        Color(0, 255, 0, 255)
    );
    assert_eq!(
        color("oklch(calc(.3 + .3) calc(.1 + .1) calc(10 + 20))"),
        color("oklch(.6 .2 30)")
    );
}

#[test]
fn math_domain_errors_are_valid_calculations_and_canonicalize_to_zero() {
    for input in [
        "calc(sqrt(-1) * 1px)",
        "round(1px,0px)",
        "mod(1px,0px)",
        "rem(1px,0px)",
        "calc(min(NaN,1) * 1px)",
        "calc(pow(NaN,0) * 1px)",
        "calc(pow(1,infinity) * 1px)",
        "calc(hypot(infinity,NaN) * 1px)",
        "calc(log(2,1) * 1px)",
        "calc(NaN * 1px + 10%)",
    ] {
        assert_eq!(
            style(&format!("width:{input}")).width.resolve(400.0),
            Some(0.0),
            "{input}"
        );
    }
    assert_eq!(style("opacity:sin(infinity)").opacity, 0.0);
    assert_eq!(
        style("width:calc(sign(-0) * 1px)").width.resolve(400.0),
        Some(0.0)
    );
}

#[test]
fn css_supports_reports_function_grammar_and_type_errors_honestly() {
    let page = ScriptPage::parse(
        r#"<!doctype html><script>
        const valid = [
            ['color','hsl(120 100% 50%)'], ['color','hsla(.5turn,100%,50%,.5)'],
            ['color','hwb(120 20% 30%)'], ['color','lab(50% 10 20)'],
            ['color','lch(50% 30 120)'], ['color','oklab(.6 .1 .1)'],
            ['color','oklch(.6 .2 30)'], ['color','color(display-p3 1 0 0)'],
            ['color','color(display-p3-linear 1 0 0)'], ['color','color(a98-rgb .5 .2 .1)'],
            ['color','color(prophoto-rgb .5 .2 .1)'], ['color','color(rec2020 .5 .2 .1)'],
            ['color','color(xyz-d50 .2 .3 .4)'], ['color','color(xyz-d65 .2 .3 .4)'],
            ['color','color-mix(in oklch longer hue,red,blue)'],
            ['color','color-mix(in lab,red 25%,blue)'],
            ['color','rgb(from red r g b)'], ['color','oklab(.5 none none)'],
            ['color','color-mix(in oklab,red 0%,blue 0%)'],
            ['width','round(up,23px,10px)'], ['width','mod(23px,10px)'],
            ['width','rem(23px,10px)'], ['width','abs(-23px)'],
            ['width','hypot(3px,4px)'], ['width','calc(sign(-5px) * 10px)'],
            ['width','calc(pow(2,3) * 10px)'], ['width','calc(sqrt(2) * 10px)'],
            ['width','calc(log(8,2) * 10px)'], ['width','calc(exp(2) * 10px)'],
            ['width','calc(sin(30deg) * 10px)'], ['width','calc(cos(30deg) * 10px)'],
            ['width','calc(tan(30deg) * 10px)'], ['transform','rotate(asin(.5))'],
            ['transform','rotate(acos(.5))'], ['transform','rotate(atan(1))'],
            ['transform','rotate(atan2(1px,1px))'], ['opacity','min(.5,.8)'],
            ['width','round(1px,0px)'], ['opacity','sqrt(-1)']
        ];
        const invalid = [
            ['color','hsl(120,100,50)'], ['color','hsl(120,100%,50% / .5)'],
            ['color','hwb(120,20%,30%)'], ['color','lab(50%,10,20)'],
            ['color','oklch(.6 .2 30 40)'], ['color','color(lab .5 .2 .1)'],
            ['color','color(--profile 1 0 0)'], ['color','color(srgb 1 0)'],
            ['color','rgb(10,20%,30)'], ['color','color-mix(in srgb longer hue,red,blue)'],
            ['color','color-mix(in oklch clockwise hue,red,blue)'],
            ['color','color-mix(in oklab,red,blue,)'],
            ['color','color-mix(in oklab,red 101%,blue)'],
            ['color','color-mix(in --profile,red,blue)'],
            ['color','rgb(from red r g)'], ['color','rgb(from red h g b)'],
            ['color','oklab(.5 none)'], ['color','rgb(none,0,0)'],
            ['width','round(sideways,20px,5px)'], ['width','round(20px)'],
            ['width','mod(20px)'], ['width','abs(1px,2px)'], ['width','hypot()'],
            ['width','hypot(10px,20%)'], ['width','round(50% - 10px,5px)'],
            ['width','calc(sin(2px) * 1px)'], ['width','calc(pow(2px,2) * 1px)'],
            ['width','calc(1px + 1deg)'], ['opacity','sqrt(4px)'],
            ['opacity','abs(0px + 10%)'], ['opacity','sign(1em)'],
            ['opacity','atan2(1,1)'], ['transform','rotate(asin(10px))'],
            ['transform','rotate(atan2(1px,1deg))'], ['opacity','log(2,3,4)'],
            ['width','10dvhz']
        ];
        for (const [property,value] of valid) if (!CSS.supports(property,value)) throw 'unsupported: ' + property + ':' + value;
        for (const [property,value] of invalid) if (CSS.supports(property,value)) throw 'false support: ' + property + ':' + value;
    </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
}

#[test]
fn unsupported_color_and_math_values_preserve_earlier_cascade_declarations() {
    for input in [
        "hwb(0,0%,0%)",
        "color(--unknown 1 0 0)",
        "color-mix(in hsl random hue,red,blue)",
        "oklab(.5 none)",
    ] {
        assert_eq!(
            style(&format!("color:rebeccapurple;color:{input}")).color,
            Color(102, 51, 153, 255),
            "{input}"
        );
    }
    for input in [
        "hypot(10px,20%)",
        "sin(10px)",
        "round(10px)",
        "calc(10px + 20deg)",
        "pow(10px,2)",
    ] {
        assert_eq!(
            style(&format!("width:17px;width:{input}"))
                .width
                .resolve(400.0),
            Some(17.0),
            "{input}"
        );
    }
}

#[test]
fn modern_css_functions_flow_through_supports_custom_properties_cssom_and_live_updates() {
    let page = ScriptPage::parse(
        r#"<!doctype html><style>
        #target { color:green; width:1px; --tone:oklch(.6 .2 30) }
        @supports (color:oklch(.6 .2 30)) and (width:round(25px,10px)) {
            #target { color:var(--tone); width:round(25px,10px) }
        }
        @supports (color:color(--unknown 1 0 0)) { #target { width:999px } }
    </style><div id=target></div><script>
        const target = document.getElementById('target');
        const live = getComputedStyle(target);
        if (live.width !== '30px') throw 'supports/cascade: ' + live.width;
        if (live.color !== 'oklch(0.6 0.2 30)') throw 'computed color serialization: ' + live.color;
        target.style.setProperty('width','hypot(3px,4px)');
        target.style.setProperty('color','hwb(120 0% 0%)');
        if (live.width !== '5px' || live.color !== 'rgb(0, 255, 0)') throw 'live CSSOM: ' + live.width + '/' + live.color;
        target.style.opacity = 'calc(sqrt(.25))';
        if (getComputedStyle(target).opacity !== '0.5') throw 'numeric CSSOM';
    </script>"#,
        Limits::default(),
    );
    assert!(page.errors().is_empty(), "{:?}", page.errors());
}

struct Metrics;
impl TextMeasurer for Metrics {
    fn measure(&mut self, font: &Font, text: &str) -> TextMetrics {
        TextMetrics {
            advance: text.chars().count() as f64 * font.size / 2.0,
            ascent: font.size * 0.75,
            descent: font.size * 0.25,
        }
    }
}

#[test]
fn math_controls_layout_and_color4_values_reach_background_border_and_gradient_paint() {
    let document = parse(
        r#"<!doctype html><style>
        body { margin:0 }
        #target { width:calc(hypot(30px,40px) * 2); height:round(up,23px,10px);
            padding:abs(-5px); border:2px solid hsl(120 100% 50%);
            background-color:oklab(.5 0 0);
            background-image:linear-gradient(atan2(1,1),color(srgb 1 0 0),hwb(240 0% 0%)) }
    </style><div id=target></div>"#,
    );
    let target = document.element_by_id("target").unwrap();
    let page = layout(
        &document,
        Viewport {
            width: 400.0,
            height: 200.0,
        },
        &mut Metrics,
    );
    let rect = page.box_rect(target).unwrap();
    assert_eq!((rect.width, rect.height), (114.0, 44.0));
    let paint = page
        .fragments()
        .find_map(|(_, fragment)| match &fragment.kind {
            FragmentKind::Box(paint) if paint.gradient.is_some() => Some(paint),
            _ => None,
        })
        .unwrap();
    let gradient = paint.gradient.as_ref().unwrap();
    assert!((gradient.angle - 45.0).abs() < 0.00001);
    assert_eq!(gradient.stops[0].1, Color(255, 0, 0, 255));
    // Colors outside sRGB notations mix in Oklab, which takes extra stops.
    assert_eq!(gradient.stops.last().unwrap().1, Color(0, 0, 255, 255));
    assert_eq!(paint.background, Color(99, 99, 99, 255));
    assert_eq!(paint.border_color, [Color(0, 255, 0, 255); 4]);
}

#[test]
fn inherited_variables_survive_deep_overrides_and_remain_scoped() {
    let document = parse("<div id=root style='--ink:red;--alias:var(--ink)'></div>
        <div id=layer style='--ink:blue;--local:var(--ink)'></div>
        <div id=leaf style='--ink:initial;color:var(--ink,var(--alias));background-color:var(--local)'></div>
        <div id=sibling style='color:var(--ink)'></div>");
    let viewport = Viewport::default();
    let cascade = Cascade::for_viewport(&document, viewport);
    let compute = |id, parent: &ComputedStyle| {
        cascade.computed(
            &document,
            document.element_by_id(id).unwrap(),
            parent,
            16.0,
            viewport,
        )
    };
    let root = compute("root", &ComputedStyle::default());
    let mut parent = root.clone();
    for _ in 0..70 {
        parent = compute("layer", &parent);
    }
    let leaf = compute("leaf", &parent);
    assert_eq!(leaf.color, Color(255, 0, 0, 255));
    assert_eq!(leaf.background, Color(0, 0, 255, 255));
    assert_eq!(compute("sibling", &root).color, leaf.color);
}
