//! Stateful CSS transitions. Each document owns one state; cascades can be
//! rebuilt without restarting a running transition or sharing it across tabs.
use std::{collections::HashMap, rc::Rc};

use super::{
    Component, ComputedStyle, Token,
    animation::{self, Timing},
    ident, non_space,
};
use crate::html::NodeId;

const PROPERTIES: &[&str] = &["opacity", "color", "background-color", "transform"];

#[derive(Clone, Debug)]
pub(super) struct Transitions {
    pub properties: Vec<String>,
    pub durations: Vec<f64>,
    pub delays: Vec<f64>,
    pub timings: Vec<Timing>,
}

impl Default for Transitions {
    fn default() -> Self {
        Self {
            properties: vec!["all".into()],
            durations: vec![0.0],
            delays: vec![0.0],
            timings: vec![Timing::EASE],
        }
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

impl Transitions {
    pub(super) fn shorthand(input: &[Component]) -> Option<Self> {
        let mut result = Self {
            properties: Vec::new(),
            durations: Vec::new(),
            delays: Vec::new(),
            timings: Vec::new(),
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
        }
        if result.properties.len() > 1 && result.properties.iter().any(|name| name == "none") {
            return None;
        }
        Some(result)
    }

    fn for_property(&self, name: &str) -> Option<(f64, f64, Timing)> {
        let index = self
            .properties
            .iter()
            .rposition(|property| property == "all" || property == name)?;
        let duration = self.durations[index % self.durations.len()];
        let delay = self.delays[index % self.delays.len()];
        (duration > 0.0 && duration + delay > 0.0).then_some((
            duration,
            delay,
            self.timings[index % self.timings.len()],
        ))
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
#[derive(Debug)]
struct Previous {
    opacity: f64,
    color: super::Color,
    background: super::Color,
    transform: Vec<super::TransformOp>,
}

impl Previous {
    fn capture(style: &ComputedStyle) -> Self {
        Self {
            opacity: style.opacity,
            color: style.color,
            background: style.background,
            transform: style.transform.clone(),
        }
    }

    fn matches(&self, name: &str, style: &ComputedStyle) -> bool {
        match name {
            "opacity" => self.opacity == style.opacity,
            "color" => self.color == style.color,
            "background-color" => self.background == style.background,
            "transform" => self.transform == style.transform,
            _ => unreachable!(),
        }
    }

    fn restore(&self, style: &mut ComputedStyle) {
        style.opacity = self.opacity;
        style.color = self.color;
        style.background = self.background;
        style.transform.clone_from(&self.transform);
    }
}

#[derive(Debug)]
struct Entry {
    target: Previous,
    running: Vec<Running>,
    seen: u64,
}

#[derive(Debug, Default)]
pub(crate) struct TransitionState {
    entries: HashMap<NodeId, Entry>,
    frame: u64,
}

impl TransitionState {
    pub(crate) fn begin_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
    }
    pub(crate) fn end_frame(&mut self) {
        self.entries.retain(|_, entry| entry.seen == self.frame);
    }

    pub(super) fn sample_shared(
        &mut self,
        node: NodeId,
        target: Rc<ComputedStyle>,
        now: Option<f64>,
        reduced_motion: bool,
    ) -> (Rc<ComputedStyle>, bool) {
        let entry = self.entries.entry(node).or_insert_with(|| Entry {
            target: Previous::capture(&target),
            running: Vec::new(),
            seen: self.frame,
        });
        entry.seen = self.frame;
        let Some(now) = now.filter(|now| now.is_finite()) else {
            entry.target = Previous::capture(&target);
            entry.running.clear();
            return (target, false);
        };
        if reduced_motion || target.display == super::Display::None {
            entry.target = Previous::capture(&target);
            entry.running.clear();
            return (target, false);
        }
        let changed = PROPERTIES
            .iter()
            .any(|name| !entry.target.matches(name, &target));
        if changed {
            let mut current = (*target).clone();
            entry.target.restore(&mut current);
            for running in &entry.running {
                running.apply(&mut current, now);
            }
            let from = Rc::new(current);
            for &name in PROPERTIES {
                if entry.target.matches(name, &target) {
                    continue;
                }
                entry.running.retain(|running| running.name != name);
                if let Some((duration, delay, timing)) = target.transition.for_property(name) {
                    if !equal_property(name, &from, &target) {
                        entry.running.push(Running {
                            name,
                            from: Rc::clone(&from),
                            to: Rc::clone(&target),
                            start: now,
                            duration,
                            delay,
                            timing,
                        });
                    }
                }
            }
        }
        entry.running.retain(|running| {
            running.active(now) && target.transition.for_property(running.name).is_some()
        });
        if changed {
            entry.target = Previous::capture(&target);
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
    match name {
        "opacity" => a.opacity == b.opacity,
        "color" => a.color == b.color,
        "background-color" => a.background == b.background,
        "transform" => a.transform == b.transform,
        _ => true,
    }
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
