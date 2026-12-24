//! `transition*` and `animation*` events, reported by the style sampler.
use super::{DomState, Realm, Value};
use crate::css::PseudoElement;

impl DomState {
    /// A position that was measured while something moved is only kept for
    /// about one frame.
    pub(in crate::js::runtime) fn forget_moving_geometry(&mut self) {
        if self
            .geometry_moving
            .is_some_and(|time| time.elapsed() >= std::time::Duration::from_millis(12))
        {
            self.geometry_moving = None;
            self.geometry = None;
        }
    }
}

impl Realm {
    pub(super) fn has_motion_events(&self) -> bool {
        self.dom
            .as_ref()
            .is_some_and(|dom| dom.css_transitions.borrow().has_events())
    }

    pub(super) fn poll_motion_events(&mut self) -> bool {
        if !self.has_motion_events() {
            return false;
        }
        let events = self
            .dom
            .as_ref()
            .unwrap()
            .css_transitions
            .borrow_mut()
            .take_events();
        self.reset_budget();
        for event in events {
            if self.dom.as_ref().unwrap().tree_root(event.node, true) != crate::html::Document::ROOT
            {
                continue;
            }
            let Ok(target) = self.dom_wrapper(event.node) else {
                continue;
            };
            let pseudo = match event.pseudo {
                Some(PseudoElement::Before) => "::before",
                Some(PseudoElement::After) => "::after",
                Some(PseudoElement::Marker) => "::marker",
                Some(PseudoElement::Backdrop) => "::backdrop",
                _ => "",
            };
            let key = if event.kind.starts_with("animation") {
                "animationName"
            } else {
                "propertyName"
            };
            let extra = [
                (key, Value::String(event.name.as_str().into())),
                ("elapsedTime", Value::Number(event.elapsed)),
                ("pseudoElement", Value::String(pseudo.into())),
            ];
            self.dispatch_event_with(target, event.kind, true, None, &extra);
        }
        true
    }
}
