//! CSS Animations 1 § 4. Every element plays an animation from the moment it
//! first has it, and scripts hear about its start, iterations and end.
use super::{animation::Animation, transition::TransitionState};
use crate::{css::PseudoElement, hash::HashMap, html::NodeId};

/// A `transition*` or `animation*` event that is waiting to be dispatched.
#[derive(Debug)]
pub(crate) struct MotionEvent {
    pub node: NodeId,
    pub pseudo: Option<PseudoElement>,
    pub kind: &'static str,
    /// The property of a transition, or the name of an animation.
    pub name: String,
    pub elapsed: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Before,
    Active(f64),
    After,
}

#[derive(Debug)]
struct Playing {
    name: String,
    /// Page time when the animation began, moved by the time it was paused.
    start: f64,
    paused: Option<f64>,
    phase: Phase,
    timing: Animation,
}

impl Playing {
    fn elapsed(&self, now: f64) -> f64 {
        self.paused.unwrap_or(now) - self.start
    }

    fn total(&self) -> f64 {
        if self.timing.duration == 0.0 {
            0.0
        } else {
            self.timing.duration * self.timing.iterations
        }
    }

    fn phase_at(&self, now: f64) -> Phase {
        let time = self.elapsed(now) - self.timing.delay;
        if time < 0.0 {
            Phase::Before
        } else if time >= self.total() {
            Phase::After
        } else {
            Phase::Active((time / self.timing.duration).floor())
        }
    }

    /// Page time of the next start or end.
    fn next_change(&self) -> Option<f64> {
        let begins = self.start + self.timing.delay;
        let next = match self.phase {
            _ if self.paused.is_some() => return None,
            Phase::Before => begins,
            Phase::Active(_) => begins + self.total(),
            Phase::After => return None,
        };
        next.is_finite().then_some(next)
    }
}

#[derive(Debug, Default)]
struct Player {
    animations: Vec<Playing>,
    seen: u64,
}

#[derive(Debug, Default)]
pub(super) struct Playback {
    players: HashMap<(NodeId, Option<PseudoElement>), Player>,
    pub events: Vec<MotionEvent>,
}

/// Animations that `Element.animate` places on the page clock itself.
fn scripted(name: &str) -> bool {
    name.starts_with("hayate-anim-")
}

impl Playback {
    // A page that nobody polls must not collect events without limit.
    const MAX_EVENTS: usize = 4096;

    pub(super) fn report(
        &mut self,
        node: NodeId,
        pseudo: Option<PseudoElement>,
        kind: &'static str,
        name: &str,
        elapsed: f64,
    ) {
        if self.events.len() < Self::MAX_EVENTS {
            self.events.push(MotionEvent {
                node,
                pseudo,
                kind,
                name: name.to_owned(),
                elapsed,
            });
        }
    }

    fn cancel(&mut self, key: (NodeId, Option<PseudoElement>), playing: &Playing, now: f64) {
        if playing.phase != Phase::After {
            let elapsed = (playing.elapsed(now) - playing.timing.delay).max(0.0);
            self.report(key.0, key.1, "animationcancel", &playing.name, elapsed);
        }
    }

    pub(super) fn end_frame(&mut self, frame: u64, now: f64) {
        let ended = self
            .players
            .extract_if(|_, player| player.seen != frame)
            .collect::<Vec<_>>();
        for (key, player) in ended {
            for playing in &player.animations {
                self.cancel(key, playing, now);
            }
        }
    }

    pub(super) fn next_change(&self) -> Option<f64> {
        self.players
            .values()
            .flat_map(|player| &player.animations)
            .filter_map(Playing::next_change)
            .min_by(f64::total_cmp)
    }

    /// The local time of each animation in a list.
    fn play(
        &mut self,
        key: (NodeId, Option<PseudoElement>),
        list: &[Animation],
        now: f64,
        frame: u64,
    ) -> Vec<f64> {
        if list.is_empty() {
            if !self.players.is_empty()
                && let Some(player) = self.players.remove(&key)
            {
                for playing in &player.animations {
                    self.cancel(key, playing, now);
                }
            }
            return Vec::new();
        }
        let mut before = std::mem::take(&mut self.players.entry(key).or_default().animations);
        let mut animations = Vec::with_capacity(list.len());
        let mut times = Vec::with_capacity(list.len());
        for animation in list {
            let name = animation.name.as_deref().unwrap_or_default();
            if scripted(name) {
                times.push(if animation.paused { 0.0 } else { now });
                continue;
            }
            let index = before.iter().position(|playing| playing.name == name);
            let mut playing = index.map_or_else(
                || Playing {
                    name: name.to_owned(),
                    start: now,
                    paused: None,
                    phase: Phase::Before,
                    timing: animation.clone(),
                },
                |index| before.remove(index),
            );
            playing.timing = animation.clone();
            match (animation.paused, playing.paused) {
                (true, None) => playing.paused = Some(now),
                (false, Some(since)) => {
                    playing.start += now - since;
                    playing.paused = None;
                }
                _ => {}
            }
            let phase = playing.phase_at(now);
            let begin = (-animation.delay).max(0.0).min(playing.total());
            let mut report = |kind, elapsed| self.report(key.0, key.1, kind, name, elapsed);
            match (playing.phase, phase) {
                (Phase::Before, Phase::Active(_)) => report("animationstart", begin),
                (Phase::Before, Phase::After) => {
                    report("animationstart", begin);
                    report("animationend", playing.total());
                }
                (Phase::Active(from), Phase::Active(to)) if from != to => {
                    report("animationiteration", to * animation.duration);
                }
                (Phase::Active(_), Phase::After) => report("animationend", playing.total()),
                _ => {}
            }
            playing.phase = phase;
            times.push(playing.elapsed(now));
            animations.push(playing);
        }
        for playing in &before {
            self.cancel(key, playing, now);
        }
        let player = self.players.get_mut(&key).unwrap();
        player.animations = animations;
        player.seen = frame;
        times
    }
}

impl TransitionState {
    /// The local time of each animation that the style of an element names.
    /// An empty list ends those it had.
    pub(super) fn play(
        &mut self,
        node: NodeId,
        pseudo: Option<PseudoElement>,
        list: &[Animation],
        now: f64,
    ) -> Vec<f64> {
        let frame = self.frame;
        self.playback.play((node, pseudo), list, now, frame)
    }

    /// Page time at which an animation starts or ends without being painted.
    pub(crate) fn next_change(&self) -> Option<f64> {
        self.playback.next_change()
    }

    pub(crate) fn has_events(&self) -> bool {
        !self.playback.events.is_empty()
    }

    pub(crate) fn take_events(&mut self) -> Vec<MotionEvent> {
        std::mem::take(&mut self.playback.events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn animation(duration: f64, delay: f64, iterations: f64) -> Animation {
        Animation {
            name: Some("fade".into()),
            duration,
            delay,
            iterations,
            ..Animation::default()
        }
    }

    fn kinds(state: &mut TransitionState) -> Vec<(&'static str, f64)> {
        let events = state.take_events();
        events
            .iter()
            .map(|event| (event.kind, event.elapsed))
            .collect()
    }

    #[test]
    fn animations_start_when_they_are_first_seen_and_report_each_phase() {
        let mut state = TransitionState::default();
        let node = crate::html::Document::ROOT;
        let mut list = [animation(2.0, 1.0, 2.0)];
        assert_eq!(state.play(node, None, &list, 10.0), [0.0]);
        assert!(!state.has_events());
        assert_eq!(state.next_change(), Some(11.0));
        assert_eq!(state.play(node, None, &list, 11.5), [1.5]);
        assert_eq!(kinds(&mut state), [("animationstart", 0.0)]);
        assert_eq!(state.next_change(), Some(15.0));
        state.play(node, None, &list, 13.5);
        assert_eq!(kinds(&mut state), [("animationiteration", 2.0)]);
        list[0].paused = true;
        state.play(node, None, &list, 14.0);
        assert_eq!(state.play(node, None, &list, 20.0), [4.0]);
        assert_eq!(state.next_change(), None);
        list[0].paused = false;
        assert_eq!(state.play(node, None, &list, 21.0), [4.0]);
        state.play(node, None, &list, 23.0);
        assert_eq!(kinds(&mut state), [("animationend", 4.0)]);
        // Removing and adding it again plays it from the start.
        state.play(node, None, &[], 24.0);
        assert!(!state.has_events());
        assert_eq!(state.play(node, None, &list, 25.0), [0.0]);
        state.play(node, None, &[], 26.0);
        assert_eq!(kinds(&mut state), [("animationcancel", 0.0)]);
    }
}
