use super::{Component, ComputedStyle, Length, Size, Token, TransformOp, ident, non_space, number};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Animation {
    pub name: Option<String>,
    pub duration: f64,
    pub delay: f64,
    pub iterations: f64,
    pub fill: Fill,
    pub timing: Timing,
    pub direction: Direction,
    pub paused: bool,
}

/// Animations after the first one of an element.
pub(super) type Others = Option<std::rc::Rc<Vec<Animation>>>;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Fill {
    #[default]
    None,
    Forwards,
    Backwards,
    Both,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Direction {
    #[default]
    Normal,
    Reverse,
    Alternate,
    AlternateReverse,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Timing {
    Bezier([f64; 4]),
    Steps(f64, Jump),
    /// Input and output of each point, in ascending order of the input.
    Linear(std::sync::Arc<[(f64, f64)]>),
}

/// Whether a step function also jumps at its start and at its end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Jump {
    Start,
    End,
    None,
    Both,
}

impl Default for Animation {
    fn default() -> Self {
        Self {
            name: None,
            duration: 0.0,
            delay: 0.0,
            iterations: 1.0,
            fill: Fill::None,
            timing: Timing::EASE,
            direction: Direction::Normal,
            paused: false,
        }
    }
}

impl Animation {
    /// The first animation of a list, and the others if there are any.
    pub(super) fn list(values: &[&Component]) -> Option<(Self, Others)> {
        let mut all = values
            .split(|value| matches!(value, Component::Token(Token::Comma)))
            .map(Self::shorthand)
            .collect::<Option<Vec<_>>>()?;
        let first = all.remove(0);
        Some((first, (!all.is_empty()).then(|| std::rc::Rc::new(all))))
    }

    pub(super) fn shorthand(values: &[&Component]) -> Option<Self> {
        let mut result = Self::default();
        let mut times = 0;
        for value in values {
            if let Some(seconds) = seconds(value) {
                match times {
                    0 if seconds >= 0.0 => result.duration = seconds,
                    1 => result.delay = seconds,
                    _ => return None,
                }
                times += 1;
            } else if let Some(timing) = Timing::parse(value) {
                result.timing = timing;
            } else if let Some(direction) = Direction::parse(value) {
                result.direction = direction;
            } else if let Some(fill) = Fill::parse(value) {
                result.fill = fill;
            } else if let Some(count) = iterations(value) {
                result.iterations = count;
            } else if let Some(paused) = play_state(value) {
                result.paused = paused;
            } else if result.name.is_none() {
                result.name = animation_name(value)?;
            } else {
                return None;
            }
        }
        (!values.is_empty()).then_some(result)
    }

    pub(super) fn sample(&self, elapsed: Option<f64>) -> (Option<f64>, bool) {
        let forwards = matches!(self.fill, Fill::Forwards | Fill::Both);
        let backwards = matches!(self.fill, Fill::Backwards | Fill::Both);
        let total = self.duration * self.iterations;
        let elapsed = match elapsed {
            Some(elapsed) => elapsed - self.delay,
            None if self.paused => -self.delay,
            None if forwards && self.iterations.is_finite() => total,
            None => return (None, false),
        };
        let (iteration, progress, active) = if elapsed < 0.0 {
            if !backwards {
                return (None, !self.paused);
            }
            (0.0, 0.0, !self.paused)
        } else if self.duration == 0.0 || elapsed >= total {
            if !forwards {
                return (None, false);
            }
            let remaining = self.iterations.fract();
            (
                (self.iterations.ceil() - 1.0).max(0.0),
                if remaining > 0.0 { remaining } else { 1.0 },
                false,
            )
        } else {
            let position = elapsed / self.duration;
            (position.floor(), position.fract(), !self.paused)
        };
        let reversed = match self.direction {
            Direction::Normal => false,
            Direction::Reverse => true,
            Direction::Alternate => iteration % 2.0 == 1.0,
            Direction::AlternateReverse => iteration % 2.0 == 0.0,
        };
        (
            Some(if reversed { 1.0 - progress } else { progress }),
            active,
        )
    }
}

impl Fill {
    pub(super) fn parse(value: &Component) -> Option<Self> {
        Some(match ident(value)?.to_ascii_lowercase().as_str() {
            "none" => Self::None,
            "forwards" => Self::Forwards,
            "backwards" => Self::Backwards,
            "both" => Self::Both,
            _ => return None,
        })
    }
}

impl Direction {
    pub(super) fn parse(value: &Component) -> Option<Self> {
        Some(match ident(value)?.to_ascii_lowercase().as_str() {
            "normal" => Self::Normal,
            "reverse" => Self::Reverse,
            "alternate" => Self::Alternate,
            "alternate-reverse" => Self::AlternateReverse,
            _ => return None,
        })
    }
}

impl Timing {
    pub(super) const EASE: Self = Self::Bezier([0.25, 0.1, 0.25, 1.0]);
    pub(super) fn parse(value: &Component) -> Option<Self> {
        if let Some(name) = ident(value) {
            return Some(match name.to_ascii_lowercase().as_str() {
                "linear" => Self::Bezier([0.0, 0.0, 1.0, 1.0]),
                "ease" => Self::EASE,
                "ease-in" => Self::Bezier([0.42, 0.0, 1.0, 1.0]),
                "ease-out" => Self::Bezier([0.0, 0.0, 0.58, 1.0]),
                "ease-in-out" => Self::Bezier([0.42, 0.0, 0.58, 1.0]),
                "step-start" => Self::Steps(1.0, Jump::Start),
                "step-end" => Self::Steps(1.0, Jump::End),
                _ => return None,
            });
        }
        let Component::Function { name, arguments } = value else {
            return None;
        };
        let arguments = non_space(arguments);
        let comma = |value: &&Component| matches!(value, Component::Token(Token::Comma));
        let groups = arguments.split(comma).collect::<Vec<_>>();
        match (name.to_ascii_lowercase().as_str(), groups.as_slice()) {
            ("cubic-bezier", [[a], [b], [c], [d]]) => {
                let points = [number(a)?, number(b)?, number(c)?, number(d)?];
                ((0.0..=1.0).contains(&points[0]) && (0.0..=1.0).contains(&points[2]))
                    .then_some(Self::Bezier(points))
            }
            ("steps", [[value]]) | ("steps", [[value], [_]]) => {
                let jump = if let Some(&[position]) = groups.get(1) {
                    match ident(position)?.to_ascii_lowercase().as_str() {
                        "start" | "jump-start" => Jump::Start,
                        "end" | "jump-end" => Jump::End,
                        "jump-none" => Jump::None,
                        "jump-both" => Jump::Both,
                        _ => return None,
                    }
                } else {
                    Jump::End
                };
                let least = if jump == Jump::None { 2.0 } else { 1.0 };
                let count =
                    number(value).filter(|count| *count >= least && count.fract() == 0.0)?;
                Some(Self::Steps(count, jump))
            }
            ("linear", points) if points.len() > 1 => {
                let mut entries = Vec::new();
                for point in points {
                    let mut output = None;
                    let mut inputs = Vec::new();
                    for (index, value) in point.iter().enumerate() {
                        if let Component::Token(Token::Percentage(input)) = value {
                            // The two percentages must be next to each other.
                            if inputs.len() == 1 && index == 2 && output.is_some() {
                                let first = &point[0];
                                if matches!(first, Component::Token(Token::Percentage(_))) {
                                    return None;
                                }
                            }
                            inputs.push(input.value / 100.0);
                        } else if output.replace(number(value)?).is_some() {
                            return None;
                        }
                    }
                    let output = output?;
                    match inputs.as_slice() {
                        [] => entries.push((None, output)),
                        [at] => entries.push((Some(*at), output)),
                        [start, end] => {
                            entries.extend([(Some(*start), output), (Some(*end), output)]);
                        }
                        _ => return None,
                    }
                }
                let last = entries.len() - 1;
                entries[0].0.get_or_insert(0.0);
                entries[last].0.get_or_insert(1.0);
                let mut most = f64::NEG_INFINITY;
                for at in entries.iter_mut().filter_map(|entry| entry.0.as_mut()) {
                    *at = at.max(most);
                    most = *at;
                }
                let mut index = 0;
                while index < last {
                    let next = (index + 1..=last).find(|&i| entries[i].0.is_some())?;
                    let (from, to) = (entries[index].0?, entries[next].0?);
                    for (step, i) in (index + 1..next).enumerate() {
                        let share = (step + 1) as f64 / (next - index) as f64;
                        entries[i].0 = Some(from + (to - from) * share);
                    }
                    index = next;
                }
                entries
                    .into_iter()
                    .map(|(at, output)| Some((at?, output)))
                    .collect::<Option<_>>()
                    .map(Self::Linear)
            }
            _ => None,
        }
    }

    pub(super) fn map(&self, position: f64) -> f64 {
        match *self {
            Self::Steps(steps, jump) => {
                let start = matches!(jump, Jump::Start | Jump::Both);
                let jumps = match jump {
                    Jump::None => steps - 1.0,
                    Jump::Both => steps + 1.0,
                    Jump::Start | Jump::End => steps,
                };
                (((steps * position).floor() + f64::from(start)) / jumps).min(1.0)
            }
            Self::Linear(ref points) => {
                let after = points
                    .partition_point(|point| point.0 <= position)
                    .clamp(1, points.len() - 1);
                let ((x1, y1), (x2, y2)) = (points[after - 1], points[after]);
                if x1 == x2 {
                    if position < x1 { y1 } else { y2 }
                } else {
                    y1 + (y2 - y1) * (position - x1) / (x2 - x1)
                }
            }
            Self::Bezier(_) if position <= 0.0 || position >= 1.0 => position,
            Self::Bezier([x1, y1, x2, y2]) if x1 == y1 && x2 == y2 => position,
            Self::Bezier([x1, y1, x2, y2]) => {
                let cubic = |t: f64, a: f64, b: f64| {
                    3.0 * (1.0 - t).powi(2) * t * a + 3.0 * (1.0 - t) * t * t * b + t.powi(3)
                };
                let (mut lo, mut hi) = (0.0, 1.0);
                for _ in 0..24 {
                    let middle = (lo + hi) * 0.5;
                    if cubic(middle, x1, x2) < position {
                        lo = middle
                    } else {
                        hi = middle
                    }
                }
                cubic((lo + hi) * 0.5, y1, y2)
            }
        }
    }
}

pub(super) fn animation_name(value: &Component) -> Option<Option<String>> {
    match value {
        Component::Token(Token::Ident(name)) if name.eq_ignore_ascii_case("none") => Some(None),
        Component::Token(Token::Ident(name) | Token::String(name)) => Some(Some(name.clone())),
        _ => None,
    }
}

pub(super) fn seconds(value: &Component) -> Option<f64> {
    let Component::Token(Token::Dimension(value, unit)) = value else {
        return None;
    };
    value.value.is_finite().then_some(())?;
    match unit.to_ascii_lowercase().as_str() {
        "s" => Some(value.value),
        "ms" => Some(value.value * 0.001),
        _ => None,
    }
}

pub(super) fn iterations(value: &Component) -> Option<f64> {
    if ident(value).is_some_and(|word| word.eq_ignore_ascii_case("infinite")) {
        Some(f64::INFINITY)
    } else {
        number(value).filter(|value| *value >= 0.0)
    }
}

pub(super) fn play_state(value: &Component) -> Option<bool> {
    match ident(value)?.to_ascii_lowercase().as_str() {
        "running" => Some(false),
        "paused" => Some(true),
        _ => None,
    }
}

/// Expands `$use!(arguments; field)` for the field that holds a property.
macro_rules! with_field {
    ($name:expr, $other:expr, $use:ident!($($argument:expr),*)) => {
        match $name {
            "opacity" => $use!($($argument),*; opacity),
            "transform" => $use!($($argument),*; transform),
            "translate" => $use!($($argument),*; translate),
            "rotate" => $use!($($argument),*; rotate),
            "scale" => $use!($($argument),*; scale),
            "transform-origin" => $use!($($argument),*; transform_origin),
            "color" => $use!($($argument),*; color),
            "background-color" => $use!($($argument),*; background),
            "border-top-color" => $use!($($argument),*; border[0].color),
            "border-right-color" => $use!($($argument),*; border[1].color),
            "border-bottom-color" => $use!($($argument),*; border[2].color),
            "border-left-color" => $use!($($argument),*; border[3].color),
            "border-top-width" => $use!($($argument),*; border[0].width),
            "border-right-width" => $use!($($argument),*; border[1].width),
            "border-bottom-width" => $use!($($argument),*; border[2].width),
            "border-left-width" => $use!($($argument),*; border[3].width),
            "border-top-left-radius" => $use!($($argument),*; radius[0]),
            "border-top-right-radius" => $use!($($argument),*; radius[1]),
            "border-bottom-right-radius" => $use!($($argument),*; radius[2]),
            "border-bottom-left-radius" => $use!($($argument),*; radius[3]),
            "fill" => $use!($($argument),*; svg_fill),
            "stroke" => $use!($($argument),*; svg_stroke),
            "width" => $use!($($argument),*; width),
            "height" => $use!($($argument),*; height),
            "min-width" => $use!($($argument),*; min_width),
            "min-height" => $use!($($argument),*; min_height),
            "max-width" => $use!($($argument),*; max_width),
            "max-height" => $use!($($argument),*; max_height),
            "top" => $use!($($argument),*; inset[0]),
            "right" => $use!($($argument),*; inset[1]),
            "bottom" => $use!($($argument),*; inset[2]),
            "left" => $use!($($argument),*; inset[3]),
            "margin-top" => $use!($($argument),*; margin[0]),
            "margin-right" => $use!($($argument),*; margin[1]),
            "margin-bottom" => $use!($($argument),*; margin[2]),
            "margin-left" => $use!($($argument),*; margin[3]),
            "padding-top" => $use!($($argument),*; padding[0]),
            "padding-right" => $use!($($argument),*; padding[1]),
            "padding-bottom" => $use!($($argument),*; padding[2]),
            "padding-left" => $use!($($argument),*; padding[3]),
            "row-gap" => $use!($($argument),*; row_gap),
            "column-gap" => $use!($($argument),*; column_gap),
            "flex-basis" => $use!($($argument),*; flex_basis),
            "flex-grow" => $use!($($argument),*; flex_grow),
            "flex-shrink" => $use!($($argument),*; flex_shrink),
            "grid-template-columns" => $use!($($argument),*; grid_columns),
            "grid-template-rows" => $use!($($argument),*; grid_rows),
            "filter" => $use!($($argument),*; filters),
            "backdrop-filter" => $use!($($argument),*; backdrop_filters),
            "box-shadow" => $use!($($argument),*; box_shadows),
            "text-shadow" => $use!($($argument),*; text_shadows),
            "clip-path" => $use!($($argument),*; clip_path),
            "object-position" => $use!($($argument),*; object_position),
            "offset-distance" => $use!($($argument),*; offset_distance),
            "visibility" => $use!($($argument),*; visible),
            "display" => $use!($($argument),*; display),
            _ => $other,
        }
    };
}
pub(super) use with_field;

/// Longhands that can take values between two others.
pub(super) const PROPERTIES: &[&str] = &[
    "opacity",
    "transform",
    "translate",
    "rotate",
    "scale",
    "transform-origin",
    "color",
    "background-color",
    "border-top-color",
    "border-right-color",
    "border-bottom-color",
    "border-left-color",
    "border-top-width",
    "border-right-width",
    "border-bottom-width",
    "border-left-width",
    "border-top-left-radius",
    "border-top-right-radius",
    "border-bottom-right-radius",
    "border-bottom-left-radius",
    "fill",
    "stroke",
    "width",
    "height",
    "min-width",
    "min-height",
    "max-width",
    "max-height",
    "top",
    "right",
    "bottom",
    "left",
    "margin-top",
    "margin-right",
    "margin-bottom",
    "margin-left",
    "padding-top",
    "padding-right",
    "padding-bottom",
    "padding-left",
    "row-gap",
    "column-gap",
    "flex-basis",
    "flex-grow",
    "flex-shrink",
    "grid-template-columns",
    "grid-template-rows",
    "filter",
    "backdrop-filter",
    "box-shadow",
    "text-shadow",
    "clip-path",
    "object-position",
    "offset-distance",
    "visibility",
    "display",
];

/// Whether a declaration of `name` also sets the longhand `property`.
pub(super) fn covers(name: &str, property: &str) -> bool {
    if name == property {
        return true;
    }
    let edge = |prefix: &str| {
        property
            .strip_prefix(prefix)
            .and_then(|rest| rest.strip_prefix('-'))
            .is_some_and(|rest| matches!(rest, "top" | "right" | "bottom" | "left"))
    };
    let border = |suffix: &str| {
        property
            .strip_prefix("border-")
            .and_then(|rest| rest.strip_suffix(suffix))
            .is_some_and(|rest| matches!(rest, "top-" | "right-" | "bottom-" | "left-"))
    };
    match name {
        "background" => property == "background-color",
        "margin" | "padding" => edge(name),
        "margin-inline" | "padding-inline" => {
            edge(&name[..name.len() - 7])
                && (property.ends_with("left") || property.ends_with("right"))
        }
        "margin-block" | "padding-block" => {
            edge(&name[..name.len() - 6])
                && (property.ends_with("top") || property.ends_with("bottom"))
        }
        "inset" => matches!(property, "top" | "right" | "bottom" | "left"),
        "inset-inline" => matches!(property, "left" | "right"),
        "inset-block" => matches!(property, "top" | "bottom"),
        "border" => border("color") || border("width"),
        "border-color" => border("color"),
        "border-width" => border("width"),
        "border-top" | "border-right" | "border-bottom" | "border-left" => {
            (border("color") || border("width")) && property.starts_with(name)
        }
        "border-radius" => property.starts_with("border-") && property.ends_with("-radius"),
        "flex" => matches!(property, "flex-grow" | "flex-shrink" | "flex-basis"),
        "gap" | "grid-gap" => matches!(property, "row-gap" | "column-gap"),
        "grid-template" | "grid" => {
            matches!(property, "grid-template-columns" | "grid-template-rows")
        }
        _ => name.strip_prefix("-webkit-") == Some(property),
    }
}

/// A value between two others, for `position` 0 at the first one. `None` if
/// they have no values in between.
trait Between: Sized {
    fn between(a: &Self, b: &Self, position: f64) -> Option<Self>;
}

fn scalar(a: f64, b: f64, position: f64) -> f64 {
    a + (b - a) * position
}

impl Between for f64 {
    fn between(a: &Self, b: &Self, position: f64) -> Option<Self> {
        Some(scalar(*a, *b, position))
    }
}

impl Between for Length {
    fn between(a: &Self, b: &Self, position: f64) -> Option<Self> {
        Some(Self {
            pixels: scalar(a.pixels, b.pixels, position),
            percent: scalar(a.percent, b.percent, position),
        })
    }
}

impl Between for Size {
    fn between(a: &Self, b: &Self, position: f64) -> Option<Self> {
        let length = |size: &Self| match size {
            Size::Length(length) => Some(*length),
            Size::ZeroPercent => Some(Length::ZERO),
            _ => None,
        };
        Length::between(&length(a)?, &length(b)?, position).map(Size::Length)
    }
}

impl Between for super::Color {
    fn between(a: &Self, b: &Self, position: f64) -> Option<Self> {
        let alpha = scalar(a.3 as f64, b.3 as f64, position).clamp(0.0, 255.0);
        let channel = |a_channel: u8, b_channel: u8| {
            if alpha == 0.0 {
                0
            } else {
                (scalar(
                    a_channel as f64 * a.3 as f64,
                    b_channel as f64 * b.3 as f64,
                    position,
                ) / alpha)
                    .round()
                    .clamp(0.0, 255.0) as u8
            }
        };
        Some(Self(
            channel(a.0, b.0),
            channel(a.1, b.1),
            channel(a.2, b.2),
            alpha.round() as u8,
        ))
    }
}

impl<T: Between, const N: usize> Between for [T; N] {
    fn between(a: &Self, b: &Self, position: f64) -> Option<Self> {
        let values = a
            .iter()
            .zip(b)
            .map(|(a, b)| T::between(a, b, position))
            .collect::<Option<Vec<_>>>()?;
        values.try_into().ok()
    }
}

/// The identity of an individual transform is `none`.
fn individual<T: Between + Copy>(
    a: Option<T>,
    b: Option<T>,
    identity: T,
    position: f64,
) -> Option<Option<T>> {
    T::between(&a.unwrap_or(identity), &b.unwrap_or(identity), position).map(Some)
}

impl Between for super::Track {
    fn between(a: &Self, b: &Self, position: f64) -> Option<Self> {
        use super::TrackBreadth::{Fraction, Length as Fixed, MinContent};
        let breadth = |a, b| match (a, b) {
            (Fraction(a), Fraction(b)) => Some(Fraction(scalar(a, b, position).max(0.0))),
            (Fixed(a), Fixed(b)) => Length::between(&a, &b, position).map(Fixed),
            (MinContent, MinContent) => Some(MinContent),
            (a, b) if a == b => Some(a),
            _ => None,
        };
        Some(Self {
            min: breadth(a.min, b.min)?,
            max: breadth(a.max, b.max)?,
        })
    }
}

fn tracks(a: &[super::Track], b: &[super::Track], at: f64) -> Option<Vec<super::Track>> {
    if a.len() != b.len() {
        return None;
    }
    a.iter()
        .zip(b)
        .map(|(a, b)| super::Track::between(a, b, at))
        .collect()
}

fn box_shadows(
    a: &[super::BoxShadow],
    b: &[super::BoxShadow],
    position: f64,
) -> Vec<super::BoxShadow> {
    let clear = |other: super::BoxShadow| super::BoxShadow {
        offset: [Length::ZERO; 2],
        blur: 0.0,
        spread: 0.0,
        color: super::Color::TRANSPARENT,
        inset: other.inset,
    };
    (0..a.len().max(b.len()))
        .filter_map(|index| {
            let (a, b) = (a.get(index).cloned(), b.get(index).cloned());
            let (a, b) = (a.clone().or(b.clone().map(clear))?, b.or(a.map(clear))?);
            Some(super::BoxShadow {
                inset: if position < 0.5 { a.inset } else { b.inset },
                offset: Between::between(&a.offset, &b.offset, position)?,
                blur: scalar(a.blur, b.blur, position).max(0.0),
                spread: scalar(a.spread, b.spread, position),
                color: Between::between(&a.color, &b.color, position)?,
            })
        })
        .collect()
}

fn text_shadows(
    a: &[super::InkShadow],
    b: &[super::InkShadow],
    position: f64,
) -> Option<std::sync::Arc<Vec<super::InkShadow>>> {
    let clear = |_| super::InkShadow {
        offset: [0.0; 2],
        blur: 0.0,
        color: super::Color::TRANSPARENT,
    };
    let list: Vec<_> = (0..a.len().max(b.len()))
        .filter_map(|index| {
            let (a, b) = (a.get(index).copied(), b.get(index).copied());
            Some(a.or(b.map(clear))?.mix(b.or(a.map(clear))?, position))
        })
        .collect();
    (!list.is_empty()).then(|| std::sync::Arc::new(list))
}

/// Sets `name` to a value between those of two styles. Returns false, and
/// chooses the closer one, if there is no such value.
pub(super) fn interpolate(
    target: &mut ComputedStyle,
    name: &str,
    start: &ComputedStyle,
    end: &ComputedStyle,
    position: f64,
) -> bool {
    macro_rules! between {
        (; $($field:tt)+) => {
            match Between::between(&start.$($field)+, &end.$($field)+, position) {
                Some(value) => {
                    target.$($field)+ = value;
                    true
                }
                None => {
                    let source = if position < 0.5 { start } else { end };
                    target.$($field)+ = source.$($field)+.clone();
                    false
                }
            }
        };
    }
    let list = |shadows: &Option<std::sync::Arc<Vec<super::InkShadow>>>| {
        shadows.as_deref().cloned().unwrap_or_default()
    };
    match name {
        "color" => {
            target.precise_color = None;
            between!(; color)
        }
        "background-color" => {
            target.precise_background = None;
            between!(; background)
        }
        "border-top-color" | "border-right-color" | "border-bottom-color" | "border-left-color" => {
            let side = match name {
                "border-top-color" => 0,
                "border-right-color" => 1,
                "border-bottom-color" => 2,
                _ => 3,
            };
            let color = |style: &ComputedStyle| style.border[side].color.unwrap_or(style.color);
            target.border[side].color = Between::between(&color(start), &color(end), position);
            true
        }
        "fill" | "stroke" => {
            let field = |style: &ComputedStyle| {
                if name == "fill" {
                    style.svg_fill
                } else {
                    style.svg_stroke
                }
            };
            let value = match (field(start), field(end)) {
                (Some(a), Some(b)) => Between::between(&a, &b, position),
                _ => None,
            };
            let set = value.or(field(if position < 0.5 { start } else { end }));
            *(if name == "fill" {
                &mut target.svg_fill
            } else {
                &mut target.svg_stroke
            }) = set;
            value.is_some()
        }
        "opacity" => {
            target.opacity = scalar(start.opacity, end.opacity, position).clamp(0.0, 1.0);
            true
        }
        "filter" => {
            target.filters = super::filter::interpolate(&start.filters, &end.filters, position);
            true
        }
        "backdrop-filter" => {
            target.backdrop_filters = super::filter::interpolate(
                &start.backdrop_filters,
                &end.backdrop_filters,
                position,
            );
            true
        }
        "transform" => {
            target.transform = interpolate_transform(&start.transform, &end.transform, position);
            true
        }
        "translate" => {
            target.translate =
                individual(start.translate, end.translate, [Length::ZERO; 2], position).flatten();
            true
        }
        "rotate" => {
            target.rotate = individual(start.rotate, end.rotate, 0.0, position).flatten();
            true
        }
        "scale" => {
            target.scale = individual(start.scale, end.scale, [1.0; 2], position).flatten();
            true
        }
        "box-shadow" => {
            target.box_shadows = box_shadows(&start.box_shadows, &end.box_shadows, position);
            true
        }
        "text-shadow" => {
            target.text_shadows = text_shadows(
                &list(&start.text_shadows),
                &list(&end.text_shadows),
                position,
            );
            true
        }
        "clip-path" => {
            let value = match (&start.clip_path, &end.clip_path) {
                (Some(a), Some(b)) => super::ClipPath::interpolate(a, b, position),
                _ => None,
            };
            let smooth = value.is_some();
            target.clip_path = value
                .map(std::sync::Arc::new)
                .or_else(|| (if position < 0.5 { start } else { end }).clip_path.clone());
            smooth
        }
        "grid-template-columns" | "grid-template-rows" => {
            let field = |style: &ComputedStyle| {
                if name == "grid-template-rows" {
                    style.grid_rows.clone()
                } else {
                    style.grid_columns.clone()
                }
            };
            let value = tracks(&field(start), &field(end), position);
            let smooth = value.is_some();
            let value = value.unwrap_or_else(|| field(if position < 0.5 { start } else { end }));
            if name == "grid-template-rows" {
                target.grid_rows = value;
            } else {
                target.grid_columns = value;
            }
            smooth
        }
        // Shown for the whole time in between.
        "visibility" => {
            target.visible = match (start.visible, end.visible) {
                (true, true) => true,
                (false, false) => false,
                (true, false) => position < 1.0,
                (false, true) => position > 0.0,
            };
            true
        }
        "display" => {
            use super::Display::None as Hidden;
            let source = match (start.display == Hidden, end.display == Hidden) {
                (true, false) => {
                    if position > 0.0 {
                        end
                    } else {
                        start
                    }
                }
                (false, true) => {
                    if position < 1.0 {
                        start
                    } else {
                        end
                    }
                }
                _ => {
                    if position < 0.5 {
                        start
                    } else {
                        end
                    }
                }
            };
            target.display = source.display;
            false
        }
        "transform-origin" => between!(; transform_origin),
        "object-position" => between!(; object_position),
        "offset-distance" => between!(; offset_distance),
        "row-gap" => between!(; row_gap),
        "column-gap" => between!(; column_gap),
        "flex-grow" => between!(; flex_grow),
        "flex-shrink" => between!(; flex_shrink),
        "flex-basis" => between!(; flex_basis),
        "width" => between!(; width),
        "height" => between!(; height),
        "min-width" => between!(; min_width),
        "min-height" => between!(; min_height),
        "max-width" => between!(; max_width),
        "max-height" => between!(; max_height),
        "top" => between!(; inset[0]),
        "right" => between!(; inset[1]),
        "bottom" => between!(; inset[2]),
        "left" => between!(; inset[3]),
        "margin-top" => between!(; margin[0]),
        "margin-right" => between!(; margin[1]),
        "margin-bottom" => between!(; margin[2]),
        "margin-left" => between!(; margin[3]),
        "padding-top" => between!(; padding[0]),
        "padding-right" => between!(; padding[1]),
        "padding-bottom" => between!(; padding[2]),
        "padding-left" => between!(; padding[3]),
        "border-top-width" => between!(; border[0].width),
        "border-right-width" => between!(; border[1].width),
        "border-bottom-width" => between!(; border[2].width),
        "border-left-width" => between!(; border[3].width),
        "border-top-left-radius" => between!(; radius[0]),
        "border-top-right-radius" => between!(; radius[1]),
        "border-bottom-right-radius" => between!(; radius[2]),
        "border-bottom-left-radius" => between!(; radius[3]),
        _ => false,
    }
}

fn interpolate_transform(
    start: &[TransformOp],
    end: &[TransformOp],
    position: f64,
) -> Vec<TransformOp> {
    let scalar = |a: f64, b: f64| a + (b - a) * position;
    let length = |a: Length, b: Length| Length {
        pixels: scalar(a.pixels, b.pixels),
        percent: scalar(a.percent, b.percent),
    };
    use TransformOp::*;
    let identity = |operation| match operation {
        Translate(..) => Translate(Length::ZERO, Length::ZERO),
        Scale(..) => Scale(1.0, 1.0),
        Rotate(..) => Rotate(0.0),
        Matrix(_) => Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
        Translate3(..) => Translate3(Length::ZERO, Length::ZERO, 0.0),
        Scale3(..) => Scale3(1.0, 1.0, 1.0),
        Rotate3(axis, _) => Rotate3(axis, 0.0),
        Matrix3(_) => Matrix3(std::array::from_fn(|i| f64::from(i % 5 == 0))),
        Perspective(_) => Perspective(f64::INFINITY),
    };
    // Two- and three-dimensional forms of a function interpolate together.
    let paired = |a, b| match (a, b) {
        (Translate(x, y), Translate3(..)) => (Translate3(x, y, 0.0), b),
        (Translate3(..), Translate(x, y)) => (a, Translate3(x, y, 0.0)),
        (Scale(x, y), Scale3(..)) => (Scale3(x, y, 1.0), b),
        (Scale3(..), Scale(x, y)) => (a, Scale3(x, y, 1.0)),
        _ => (a, b),
    };
    let transform = (0..start.len().max(end.len()))
        .map(|index| {
            let a = start.get(index).copied();
            let b = end.get(index).copied();
            match paired(
                a.or_else(|| b.map(identity))?,
                b.or_else(|| a.map(identity))?,
            ) {
                (Translate3(x1, y1, z1), Translate3(x2, y2, z2)) => {
                    Some(Translate3(length(x1, x2), length(y1, y2), scalar(z1, z2)))
                }
                (Scale3(x1, y1, z1), Scale3(x2, y2, z2)) => {
                    Some(Scale3(scalar(x1, x2), scalar(y1, y2), scalar(z1, z2)))
                }
                (Rotate3(a, from), Rotate3(b, to)) if a == b || from == 0.0 || to == 0.0 => {
                    Some(Rotate3(if to == 0.0 { a } else { b }, scalar(from, to)))
                }
                (Matrix3(a), Matrix3(b)) => {
                    Some(Matrix3(std::array::from_fn(|i| scalar(a[i], b[i]))))
                }
                (Perspective(a), Perspective(b)) => {
                    // The matrix holds the reciprocal of the distance.
                    let inverse = scalar(1.0 / a.max(1.0), 1.0 / b.max(1.0));
                    Some(Perspective(if inverse > 0.0 {
                        1.0 / inverse
                    } else {
                        f64::INFINITY
                    }))
                }
                (Translate(x1, y1), Translate(x2, y2)) => {
                    Some(Translate(length(x1, x2), length(y1, y2)))
                }
                (Scale(x1, y1), Scale(x2, y2)) => Some(Scale(scalar(x1, x2), scalar(y1, y2))),
                (Rotate(a), Rotate(b)) => Some(Rotate(scalar(a, b))),
                (Matrix(a), Matrix(b)) => Some(Matrix(std::array::from_fn(|i| scalar(a[i], b[i])))),
                _ => None,
            }
        })
        .collect::<Option<Vec<_>>>();
    transform.unwrap_or_else(|| {
        if position < 0.5 {
            start.to_vec()
        } else {
            end.to_vec()
        }
    })
}

// Only resolved values travel to the painter. No document or style tree is retained.
#[derive(Debug)]
pub(crate) struct PaintAnimation {
    animation: Animation,
    epoch: std::time::Instant,
    elapsed: f64,
    pub(super) opacity: Vec<(f64, f64)>,
    pub(super) transform: Vec<(f64, Vec<TransformOp>)>,
    individual: Vec<TransformOp>,
}

impl PaintAnimation {
    pub(super) fn new(animation: Animation, elapsed: f64) -> Self {
        Self {
            animation,
            elapsed,
            epoch: std::time::Instant::now(),
            opacity: Vec::new(),
            transform: Vec::new(),
            individual: Vec::new(),
        }
    }

    pub(super) fn complete(&mut self, base: &ComputedStyle) {
        fn endpoints<T: Clone>(frames: &mut Vec<(f64, T)>, base: &T) {
            if frames.is_empty() {
                return;
            }
            if frames[0].0 > 0.0 {
                frames.insert(0, (0.0, base.clone()));
            }
            if frames.last().unwrap().0 < 1.0 {
                frames.push((1.0, base.clone()));
            }
        }
        endpoints(&mut self.opacity, &base.opacity);
        endpoints(&mut self.transform, &base.transform);
        self.individual = base.individual_transforms().collect();
    }

    fn segment<'a, T>(&self, frames: &'a [(f64, T)], progress: f64) -> Option<(&'a T, &'a T, f64)> {
        let index = frames.partition_point(|(offset, _)| *offset <= progress);
        let (start, from) = frames.get(index.saturating_sub(1))?;
        let Some((end, to)) = frames.get(index) else {
            return Some((from, from, 0.0));
        };
        let fraction = self
            .animation
            .timing
            .map((progress - start) / (end - start));
        Some((from, to, fraction))
    }

    /// The transform at each keyframe; empty if only opacity changes.
    pub(crate) fn transforms(&self) -> Vec<Vec<TransformOp>> {
        self.transform
            .iter()
            .map(|(_, ops)| self.individual.iter().chain(ops).copied().collect())
            .collect()
    }

    pub(crate) fn sample(
        &self,
        time: std::time::Instant,
        opacity: &mut f64,
        transform: &mut Vec<TransformOp>,
    ) {
        let elapsed = self.elapsed + time.saturating_duration_since(self.epoch).as_secs_f64();
        let Some(progress) = self.animation.sample(Some(elapsed)).0 else {
            return;
        };
        if let Some((from, to, fraction)) = self.segment(&self.opacity, progress) {
            *opacity = (from + (to - from) * fraction).clamp(0.0, 1.0);
        }
        if let Some((from, to, fraction)) = self.segment(&self.transform, progress) {
            *transform = interpolate_transform(from, to, fraction);
            transform.splice(..0, self.individual.iter().copied());
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        css::{Cascade, ComputedStyle, Length, Size, TransformOp, Viewport},
        html::parse,
    };

    #[test]
    fn keyframes_interpolate_at_the_sample_time_and_stop_at_the_fill_value() {
        let document = parse(
            r#"
            <style>
            #target { width: 30px; animation: sample 2s linear 500ms both; }
            @keyframes sample {
                from { opacity: 0; transform: translateX(0px); width: 10px }
                50% { opacity: .4; transform: translateX(20px); width: 30px }
                to { opacity: 1; transform: translateX(60px); width: 90px }
            }
            </style>
            <div id=target></div>
        "#,
        );
        let node = document.element_by_id("target").unwrap();
        let viewport = Viewport::default();
        let mut cascade = Cascade::for_viewport_with_styles(
            &document,
            viewport,
            &crate::resources::Resources::default(),
        );
        for (time, opacity, width, translate, active) in [
            (0.0, 0.0, 10.0, 0.0, true),
            (1.0, 0.2, 20.0, 10.0, true),
            (2.0, 0.7, 60.0, 40.0, true),
            (3.0, 1.0, 90.0, 60.0, false),
        ] {
            cascade.animation_time = Some(time);
            cascade.pending_animation.set(false);
            let style = cascade.computed_with_forms(
                &document,
                node,
                &ComputedStyle::default(),
                16.0,
                viewport,
                None,
            );
            assert!((style.opacity - opacity).abs() < 0.0001);
            let Size::Length(width_value) = style.width else {
                panic!("expected length")
            };
            assert!((width_value.pixels - width).abs() < 0.0001);
            let [TransformOp::Translate(x, y)] = style.transform.as_slice() else {
                panic!("expected translation")
            };
            assert!((x.pixels - translate).abs() < 0.0001);
            assert_eq!(*y, Length::ZERO);
            assert_eq!(cascade.pending_animation.get(), active);
        }
    }

    #[test]
    fn unpaintable_keyframes_do_not_schedule_perpetual_layout() {
        let document = parse(
            r#"<style>
            div { animation: pulse 1s infinite; opacity: 1 !important }
            @keyframes pulse { to { opacity: 0; background-position: 9px } }
            </style><div id=target></div>"#,
        );
        let viewport = Viewport::default();
        let mut cascade = Cascade::for_viewport_with_styles(
            &document,
            viewport,
            &crate::resources::Resources::default(),
        );
        cascade.animation_time = Some(0.5);
        let style = cascade.computed_with_forms(
            &document,
            document.element_by_id("target").unwrap(),
            &ComputedStyle::default(),
            16.0,
            viewport,
            None,
        );
        assert_eq!(style.opacity, 1.0);
        assert!(!cascade.pending_animation.get());
    }

    #[test]
    fn decorative_pulse_samples_without_reflow_but_width_still_needs_layout() {
        use crate::{css::PseudoElement, html::forms::FormState};
        for (property, needs_layout) in [("transform: scale(3)", false), ("width: 30px", true)] {
            let document = parse(&format!(
                r#"<style>
                div::before {{ content: ""; display: block; animation: pulse 2s linear infinite }}
                @keyframes pulse {{
                    from {{ opacity: 1; transform: scale(1) }}
                    50% {{ opacity: 0.6 }}
                    to {{ opacity: 0; {property} }}
                }}
                </style><div id=target></div>"#
            ));
            let viewport = Viewport::default();
            let mut cascade = Cascade::for_viewport_with_styles(
                &document,
                viewport,
                &crate::resources::Resources::default(),
            );
            cascade.animation_time = Some(0.0);
            let style = cascade
                .computed_pseudo(
                    &document,
                    document.element_by_id("target").unwrap(),
                    &Default::default(),
                    16.0,
                    viewport,
                    &FormState::default(),
                    PseudoElement::Before,
                )
                .unwrap();
            assert_eq!(cascade.pending_animation.get(), needs_layout);
            assert_eq!(style.paint_animation.is_none(), needs_layout);
            if let Some(paint) = &style.paint_animation {
                let mut opacity = 1.0;
                let mut transform = Vec::new();
                paint.sample(
                    paint.epoch + std::time::Duration::from_secs(1),
                    &mut opacity,
                    &mut transform,
                );
                assert!((opacity - 0.6).abs() < 0.001);
                assert_eq!(transform, vec![TransformOp::Scale(2.0, 2.0)]);
            }
        }
    }
}
