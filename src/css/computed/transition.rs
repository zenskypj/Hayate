//! Stateful CSS transitions. Each document owns one state; cascades can be
//! rebuilt without restarting a running transition or sharing it across tabs.
use crate::hash::HashMap;
use std::rc::Rc;

use super::{
    Component, ComputedStyle, Length, Size, Token,
    animation::{self, PROPERTIES, Timing},
    ident, non_space,
};
use crate::html::NodeId;

#[derive(Clone, Debug)]
pub(super) struct Transitions(Rc<TransitionLists>);

// Nearly every computed style uses the same four initial lists. Share
// those allocations and detach only for a longhand assignment.
#[derive(Clone, Debug)]
pub(super) struct TransitionLists {
    pub properties: Vec<String>,
    pub durations: Vec<f64>,
    pub delays: Vec<f64>,
    pub timings: Vec<Timing>,
    /// Whether to delay changes that have no values in between.
    pub discrete: Vec<bool>,
}

impl Default for Transitions {
    fn default() -> Self {
        thread_local! {
            static INITIAL: Transitions = Transitions(Rc::new(TransitionLists {
                properties: vec!["all".into()],
                durations: vec![0.0],
                delays: vec![0.0],
                timings: vec![Timing::EASE],
                discrete: vec![false],
            }));
        }
        INITIAL.with(Clone::clone)
    }
}

impl std::ops::Deref for Transitions {
    type Target = TransitionLists;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for Transitions {
    fn deref_mut(&mut self) -> &mut Self::Target {
        Rc::make_mut(&mut self.0)
    }
}

pub(super) fn list<T>(
    values: &[Component],
    parse: impl Fn(&Component) -> Option<T>,
) -> Option<Vec<T>> {
    let result = values
        .split(|value| matches!(value, Component::Token(Token::Comma)))
        .map(|group| {
            let group = non_space(group);
            let [value] = group.as_slice() else {
                return None;
            };
            parse(value)
        })
        .collect::<Option<Vec<_>>>()?;
    (!result.is_empty()).then_some(result)
}

pub(super) fn property(value: &Component) -> Option<String> {
    let name = ident(value)?;
    (!["inherit", "initial", "unset", "revert", "revert-layer"]
        .iter()
        .any(|keyword| name.eq_ignore_ascii_case(keyword)))
    .then(|| name.to_ascii_lowercase())
}

pub(super) fn behavior(value: &Component) -> Option<bool> {
    match ident(value)?.to_ascii_lowercase().as_str() {
        "normal" => Some(false),
        "allow-discrete" => Some(true),
        _ => None,
    }
}

impl Transitions {
    pub(super) fn shorthand(input: &[Component]) -> Option<Self> {
        let mut result = TransitionLists {
            properties: Vec::new(),
            durations: Vec::new(),
            delays: Vec::new(),
            timings: Vec::new(),
            discrete: Vec::new(),
        };
        for group in input.split(|value| matches!(value, Component::Token(Token::Comma))) {
            let values = non_space(group);
            if values.is_empty() {
                return None;
            }
            let mut property_name = None;
            let mut duration = None;
            let mut delay = None;
            let mut timing = None;
            let mut discrete = None;
            for value in values {
                if let Some(time) = animation::seconds(value) {
                    if duration.is_none() && time >= 0.0 {
                        duration = Some(time);
                    } else if duration.is_some() && delay.is_none() {
                        delay = Some(time);
                    } else {
                        return None;
                    }
                } else if let Some(parsed) = Timing::parse(value) {
                    if timing.replace(parsed).is_some() {
                        return None;
                    }
                } else if let Some(parsed) = behavior(value) {
                    if discrete.replace(parsed).is_some() {
                        return None;
                    }
                } else if property_name.replace(property(value)?).is_some() {
                    return None;
                }
            }
            result
                .properties
                .push(property_name.unwrap_or_else(|| "all".into()));
            result.durations.push(duration.unwrap_or(0.0));
            result.delays.push(delay.unwrap_or(0.0));
            result.timings.push(timing.unwrap_or(Timing::EASE));
            result.discrete.push(discrete.unwrap_or(false));
        }
        if result.properties.len() > 1 && result.properties.iter().any(|name| name == "none") {
            return None;
        }
        Some(Self(Rc::new(result)))
    }

    fn for_property(&self, name: &str) -> Option<(f64, f64, Timing, bool)> {
        let index = self
            .properties
            .iter()
            .rposition(|property| property == "all" || animation::covers(property, name))?;
        let duration = self.durations[index % self.durations.len()];
        let delay = self.delays[index % self.delays.len()];
        (duration > 0.0 && duration + delay > 0.0).then(|| {
            (
                duration,
                delay,
                self.timings[index % self.timings.len()].clone(),
                self.discrete[index % self.discrete.len()],
            )
        })
    }

    fn any(&self) -> bool {
        self.durations.iter().any(|duration| *duration > 0.0)
    }
}

#[derive(Debug)]
struct Running {
    name: &'static str,
    from: Rc<ComputedStyle>,
    to: Rc<ComputedStyle>,
    start: f64,
    duration: f64,
    delay: f64,
    timing: Timing,
    /// Whether the delay has passed.
    started: bool,
}

impl Running {
    fn apply(&self, target: &mut ComputedStyle, now: f64) {
        let progress = ((now - self.start - self.delay) / self.duration).clamp(0.0, 1.0);
        animation::interpolate(
            target,
            self.name,
            &self.from,
            &self.to,
            self.timing.map(progress),
        );
    }
    fn active(&self, now: f64) -> bool {
        now < self.start + self.delay + self.duration
    }
}

// Keep only values that can start a transition. Retaining complete
// computed styles also kept inherited variable maps alive between frames.
macro_rules! previous {
    ($($field:ident: $type:ty,)*) => {
        #[derive(Debug)]
        struct Previous {
            $($field: $type,)*
        }

        impl Previous {
            fn capture(style: &ComputedStyle) -> Self {
                Self {
                    $($field: style.$field.clone(),)*
                }
            }

            fn unchanged(&self, style: &ComputedStyle) -> bool {
                $(self.$field == style.$field)&&*
            }

            fn restore(&self, style: &mut ComputedStyle) {
                $(style.$field.clone_from(&self.$field);)*
            }
        }
    };
}

previous! {
    opacity: f64,
    color: super::Color,
    background: super::Color,
    display: super::Display,
    visible: bool,
    transform: Vec<super::TransformOp>,
    translate: Option<[Length; 2]>,
    rotate: Option<f64>,
    scale: Option<[f64; 2]>,
    transform_origin: [Length; 2],
    border: [super::Border; 4],
    radius: [[Length; 2]; 4],
    svg_fill: Option<super::Color>,
    svg_stroke: Option<super::Color>,
    width: Size,
    height: Size,
    min_width: Size,
    min_height: Size,
    max_width: Size,
    max_height: Size,
    inset: [Size; 4],
    margin: [Size; 4],
    padding: [Size; 4],
    row_gap: Length,
    column_gap: Length,
    flex_basis: Size,
    flex_grow: f64,
    flex_shrink: f64,
    grid_columns: Vec<super::Track>,
    grid_rows: Vec<super::Track>,
    filters: Vec<super::ColorFilter>,
    backdrop_filters: Vec<super::ColorFilter>,
    box_shadows: Vec<super::BoxShadow>,
    text_shadows: Option<std::sync::Arc<Vec<super::InkShadow>>>,
    clip_path: Option<std::sync::Arc<super::ClipPath>>,
    object_position: [Length; 2],
    offset_distance: Length,
}

macro_rules! same {
    ($a:expr, $b:expr; $($field:tt)+) => {
        $a.$($field)+ == $b.$($field)+
    };
}

impl Previous {
    fn matches(&self, name: &str, style: &ComputedStyle) -> bool {
        animation::with_field!(name, true, same!(self, style))
    }
}

#[derive(Debug)]
struct Entry {
    target: Rc<Previous>,
    running: Vec<Running>,
    seen: u64,
}

/// Most elements of a page look like many others. Each combination of values
/// is stored once, however many elements have it.
#[derive(Debug, Default)]
struct Known {
    values: HashMap<u64, Vec<Rc<Previous>>>,
    count: usize,
    prune_at: usize,
}

impl Known {
    /// Compare at most this many combinations with the same key.
    const DEPTH: usize = 16;

    fn key(style: &ComputedStyle) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::hash::DefaultHasher::new();
        let mut size = |size: &Size| {
            std::mem::discriminant(size).hash(&mut hasher);
            if let Size::Length(length) = size {
                length.pixels.to_bits().hash(&mut hasher);
                length.percent.to_bits().hash(&mut hasher);
            }
        };
        [
            &style.width,
            &style.height,
            &style.min_width,
            &style.min_height,
        ]
        .into_iter()
        .chain([&style.max_width, &style.max_height])
        .chain(&style.inset)
        .chain(&style.margin)
        .chain(&style.padding)
        .for_each(&mut size);
        for color in [style.color, style.background] {
            (color.0, color.1, color.2, color.3).hash(&mut hasher);
        }
        std::mem::discriminant(&style.display).hash(&mut hasher);
        style.visible.hash(&mut hasher);
        style.opacity.to_bits().hash(&mut hasher);
        hasher.finish()
    }

    fn capture(&mut self, style: &ComputedStyle) -> Rc<Previous> {
        let list = self.values.entry(Self::key(style)).or_default();
        if let Some(known) = list
            .iter()
            .rev()
            .take(Self::DEPTH)
            .find(|known| known.unchanged(style))
        {
            return Rc::clone(known);
        }
        let new = Rc::new(Previous::capture(style));
        list.push(Rc::clone(&new));
        self.count += 1;
        new
    }

    fn update(&mut self, target: &mut Rc<Previous>, style: &ComputedStyle) {
        if !target.unchanged(style) {
            *target = self.capture(style);
        }
    }

    /// Forgets combinations that no element has any more.
    fn prune(&mut self) {
        if self.count <= self.prune_at {
            return;
        }
        self.values.retain(|_, list| {
            list.retain(|known| Rc::strong_count(known) > 1);
            !list.is_empty()
        });
        self.count = self.values.values().map(Vec::len).sum();
        self.prune_at = self.count * 2 + 64;
    }
}

#[derive(Debug, Default)]
pub(crate) struct TransitionState {
    entries: HashMap<NodeId, Entry>,
    known: Known,
    pub(super) frame: u64,
    pub(super) playback: super::playback::Playback,
    /// Page time of the last style that was sampled.
    time: f64,
}

/// Transitions that stop before their end.
fn cancel(
    playback: &mut super::playback::Playback,
    node: NodeId,
    running: impl IntoIterator<Item = Running>,
    now: f64,
) {
    for running in running {
        let elapsed = (now - running.start - running.delay).max(0.0);
        playback.report(node, None, "transitioncancel", running.name, elapsed);
    }
}

impl TransitionState {
    pub(crate) fn begin_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
    }
    pub(crate) fn end_frame(&mut self) {
        let frame = self.frame;
        for (node, mut entry) in self.entries.extract_if(|_, entry| entry.seen != frame) {
            cancel(&mut self.playback, node, entry.running.drain(..), self.time);
        }
        self.playback.end_frame(frame, self.time);
        self.known.prune();
    }

    pub(super) fn sample_shared(
        &mut self,
        node: NodeId,
        target: Rc<ComputedStyle>,
        now: Option<f64>,
        reduced_motion: bool,
    ) -> (Rc<ComputedStyle>, bool) {
        let entry = self.entries.entry(node).or_insert_with(|| Entry {
            target: self.known.capture(&target),
            running: Vec::new(),
            seen: self.frame,
        });
        entry.seen = self.frame;
        let Some(now) = now.filter(|now| now.is_finite()) else {
            self.known.update(&mut entry.target, &target);
            entry.running.clear();
            return (target, false);
        };
        self.time = now;
        let playback = &mut self.playback;
        // A box that is about to disappear can still finish its transitions.
        let hidden = target.display == super::Display::None
            && !target
                .transition
                .for_property("display")
                .is_some_and(|(.., discrete)| discrete);
        if reduced_motion || hidden {
            self.known.update(&mut entry.target, &target);
            cancel(playback, node, entry.running.drain(..), now);
            return (target, false);
        }
        let changed = !entry.target.unchanged(&target);
        if changed && target.transition.any() {
            let mut current = (*target).clone();
            entry.target.restore(&mut current);
            for running in &entry.running {
                running.apply(&mut current, now);
            }
            let from = Rc::new(current);
            // Boxes that were not displayed have no style to start from.
            let shown = from.display != super::Display::None;
            for &name in PROPERTIES {
                if entry.target.matches(name, &target) {
                    continue;
                }
                let old = entry.running.extract_if(.., |running| running.name == name);
                cancel(playback, node, old, now);
                if (shown || name == "display")
                    && let Some((duration, delay, timing, discrete)) =
                        target.transition.for_property(name)
                    && !equal_property(name, &from, &target)
                    && (discrete
                        || animation::interpolate(
                            &mut ComputedStyle::clone(&target),
                            name,
                            &from,
                            &target,
                            0.5,
                        ))
                {
                    let passed = (-delay).max(0.0).min(duration);
                    playback.report(node, None, "transitionrun", name, passed);
                    entry.running.push(Running {
                        name,
                        from: Rc::clone(&from),
                        to: Rc::clone(&target),
                        start: now,
                        duration,
                        delay,
                        timing,
                        started: false,
                    });
                }
            }
        }
        entry.running.retain_mut(|running| {
            if target.transition.for_property(running.name).is_none() {
                let elapsed = (now - running.start - running.delay).max(0.0);
                playback.report(node, None, "transitioncancel", running.name, elapsed);
                return false;
            }
            if !running.started && now >= running.start + running.delay {
                running.started = true;
                let passed = (-running.delay).max(0.0).min(running.duration);
                playback.report(node, None, "transitionstart", running.name, passed);
            }
            let active = running.active(now);
            if !active {
                playback.report(node, None, "transitionend", running.name, running.duration);
            }
            active
        });
        if changed {
            self.known.update(&mut entry.target, &target);
        }
        if entry.running.is_empty() {
            return (target, false);
        }
        let mut sampled = (*target).clone();
        for running in &entry.running {
            running.apply(&mut sampled, now);
        }
        (Rc::new(sampled), true)
    }

    #[cfg(test)]
    fn sample(
        &mut self,
        node: NodeId,
        target: &mut ComputedStyle,
        now: Option<f64>,
        reduced_motion: bool,
    ) -> bool {
        let (sampled, active) =
            self.sample_shared(node, Rc::new(target.clone()), now, reduced_motion);
        *target = (*sampled).clone();
        active
    }
}

fn equal_property(name: &str, a: &ComputedStyle, b: &ComputedStyle) -> bool {
    animation::with_field!(name, true, same!(a, b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::{Color, parse_inline_declarations};

    fn transitions(text: &str) -> Transitions {
        let declarations = parse_inline_declarations(&format!("transition:{text}"));
        Transitions::shorthand(&declarations[0].value).unwrap()
    }

    #[test]
    fn default_lists_detach_only_on_mutation() {
        let a = Transitions::default();
        let mut b = Transitions::default();
        assert!(Rc::ptr_eq(&a.0, &b.0));
        b.durations[0] = 2.0;
        assert_eq!(a.durations, [0.0]);
        assert_eq!(b.durations, [2.0]);
        assert_eq!(Transitions::default().durations, [0.0]);
    }

    #[test]
    fn equal_elements_share_what_their_transitions_compare() {
        let mut state = TransitionState::default();
        let node = crate::html::NodeId::from_index;
        let plain = || Rc::new(ComputedStyle::default());
        state.begin_frame();
        for index in 0..100 {
            state.sample_shared(node(index), plain(), Some(0.0), false);
        }
        let mut other = ComputedStyle::default();
        other.opacity = 0.5;
        state.sample_shared(node(7), Rc::new(other), Some(0.0), false);
        state.end_frame();
        assert_eq!(state.known.count, 2);
        assert_eq!(state.entries[&node(7)].target.opacity, 0.5);
        assert_eq!(state.entries[&node(8)].target.opacity, 1.0);
        state.known.prune_at = 0;
        state.begin_frame();
        state.sample_shared(node(8), plain(), Some(1.0), false);
        state.end_frame();
        assert_eq!((state.entries.len(), state.known.count), (1, 1));
        println!("{} bytes", size_of::<Previous>());
    }

    #[test]
    fn idle_sampling_preserves_shared_styles_and_detached_nodes_are_pruned() {
        let mut state = TransitionState::default();
        let node = crate::html::Document::ROOT;
        let style = Rc::new(ComputedStyle::default());
        state.begin_frame();
        let (sampled, active) = state.sample_shared(node, Rc::clone(&style), Some(0.0), false);
        assert!(!active);
        assert!(Rc::ptr_eq(&style, &sampled));
        state.end_frame();
        assert_eq!(state.entries.len(), 1);
        state.begin_frame();
        state.end_frame();
        assert!(state.entries.is_empty());
    }

    #[test]
    fn changes_sample_from_the_current_value_and_stop_scheduling() {
        let mut state = TransitionState::default();
        let node = crate::html::Document::ROOT;
        let mut old = ComputedStyle::default();
        old.transition = transitions("opacity 2s linear, color 1s linear 1s");
        assert!(!state.sample(node, &mut old, Some(0.0), false));
        let mut target = old.clone();
        target.opacity = 0.0;
        target.color = Color(255, 255, 255, 255);
        let mut start = target.clone();
        assert!(state.sample(node, &mut start, Some(1.0), false));
        assert_eq!(start.opacity, 1.0);
        let mut halfway = target.clone();
        assert!(state.sample(node, &mut halfway, Some(2.0), false));
        assert_eq!(halfway.opacity, 0.5);
        assert_eq!(halfway.color, Color::BLACK);
        let mut reversed = target.clone();
        reversed.opacity = 1.0;
        assert!(state.sample(node, &mut reversed, Some(2.0), false));
        assert_eq!(reversed.opacity, 0.5);
        let mut done = target.clone();
        done.opacity = 1.0;
        assert!(!state.sample(node, &mut done, Some(5.0), false));
        assert_eq!(done.opacity, 1.0);
        assert_eq!(done.color, Color::WHITE);
    }

    #[test]
    fn negative_delays_and_reduced_motion_are_honored() {
        let mut state = TransitionState::default();
        let node = crate::html::Document::ROOT;
        let mut old = ComputedStyle::default();
        old.transition = transitions("opacity 2s linear -1s");
        state.sample(node, &mut old, Some(0.0), false);
        let mut target = old.clone();
        target.opacity = 0.0;
        assert!(state.sample(node, &mut target, Some(1.0), false));
        assert_eq!(target.opacity, 0.5);
        target.opacity = 0.0;
        assert!(!state.sample(node, &mut target, Some(1.1), true));
        assert_eq!(target.opacity, 0.0);
    }
}
