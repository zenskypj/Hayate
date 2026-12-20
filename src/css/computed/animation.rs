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

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Timing {
    Bezier([f64; 4]),
    Steps(f64, bool),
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
            Some(elapsed) => (if self.paused { 0.0 } else { elapsed }) - self.delay,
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
                "step-start" => Self::Steps(1.0, true),
                "step-end" => Self::Steps(1.0, false),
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
                let start = if let Some(&[position]) = groups.get(1) {
                    match ident(position)?.to_ascii_lowercase().as_str() {
                        "start" | "jump-start" => true,
                        "end" | "jump-end" => false,
                        _ => return None,
                    }
                } else {
                    false
                };
                let count = number(value).filter(|count| *count > 0.0 && count.fract() == 0.0)?;
                Some(Self::Steps(count, start))
            }
            _ => None,
        }
    }

    pub(super) fn map(self, position: f64) -> f64 {
        match self {
            Self::Steps(steps, start) => {
                (((steps * position).floor() + f64::from(start)) / steps).min(1.0)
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

pub(super) const PROPERTIES: &[&str] = &[
    "opacity",
    "transform",
    "width",
    "height",
    "color",
    "background-color",
    "filter",
];

pub(super) fn interpolate(
    target: &mut ComputedStyle,
    name: &str,
    start: &ComputedStyle,
    end: &ComputedStyle,
    position: f64,
) {
    let scalar = |a: f64, b: f64| a + (b - a) * position;
    let length = |a: Length, b: Length| Length {
        pixels: scalar(a.pixels, b.pixels),
        percent: scalar(a.percent, b.percent),
    };
    let size = |a, b| match (a, b) {
        (Size::Length(a), Size::Length(b)) => Size::Length(length(a, b)),
        _ if position < 0.5 => a,
        _ => b,
    };
    match name {
        "color" | "background-color" => {
            let (a, b) = if name == "color" {
                (start.color, end.color)
            } else {
                (start.background, end.background)
            };
            let alpha = scalar(a.3 as f64, b.3 as f64).clamp(0.0, 255.0);
            let channel = |a_channel: u8, b_channel: u8| {
                if alpha == 0.0 {
                    0
                } else {
                    (scalar(a_channel as f64 * a.3 as f64, b_channel as f64 * b.3 as f64) / alpha)
                        .round()
                        .clamp(0.0, 255.0) as u8
                }
            };
            let color = super::Color(
                channel(a.0, b.0),
                channel(a.1, b.1),
                channel(a.2, b.2),
                alpha.round() as u8,
            );
            if name == "color" {
                target.color = color;
                target.precise_color = None;
            } else {
                target.background = color;
                target.precise_background = None;
            }
        }
        "opacity" => target.opacity = scalar(start.opacity, end.opacity).clamp(0.0, 1.0),
        "filter" => {
            target.filters = super::filter::interpolate(&start.filters, &end.filters, position);
        }
        "width" => target.width = size(start.width, end.width),
        "height" => target.height = size(start.height, end.height),
        "transform" => {
            target.transform = interpolate_transform(&start.transform, &end.transform, position);
        }
        _ => {}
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
    };
    let transform = (0..start.len().max(end.len()))
        .map(|index| {
            let a = start.get(index).copied();
            let b = end.get(index).copied();
            match (
                a.or_else(|| b.map(identity))?,
                b.or_else(|| a.map(identity))?,
            ) {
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
            @keyframes pulse { to { opacity: 0; box-shadow: 0 0 10px red } }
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
                    &ComputedStyle::default(),
                    16.0,
                    viewport,
                    &FormState::default(),
                    PseudoElement::Before,
                )
                .unwrap();
            assert_eq!(cascade.pending_animation.get(), needs_layout);
            assert_eq!(style.paint_animation.is_none(), needs_layout);
            if let Some(paint) = style.paint_animation {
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
