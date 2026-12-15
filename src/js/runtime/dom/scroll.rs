//! CSSOM scrolling is shared by scripted mutations and native input. Layout
//! boxes remain in document coordinates, so offsetTop and scrollHeight are
//! independent of the position used for painting and client rectangles.
use super::{
    Document, DomState, Error, ErrorKind, NodeId, Realm, RuntimeResult, ScriptPage, Value,
};
use crate::layout::{LayoutPage, Rect};
use std::collections::{HashMap, VecDeque};

#[derive(Default)]
pub(super) struct ScrollState {
    pub(super) offsets: HashMap<NodeId, [f64; 2]>,
    pending: VecDeque<NodeId>,
    viewport_request: bool,
    pub(super) revision: u64,
}

impl DomState {
    fn queue_scroll(&mut self, node: NodeId) {
        self.scroll.revision = self.scroll.revision.wrapping_add(1);
        if !self.scroll.pending.contains(&node) {
            self.scroll.pending.push_back(node);
        }
    }

    fn update_element_scroll(&mut self, node: NodeId, offset: [f64; 2]) {
        if self.scroll.offsets.get(&node).copied().unwrap_or_default() == offset {
            return;
        }
        if offset == [0.0; 2] {
            self.scroll.offsets.remove(&node);
        } else {
            self.scroll.offsets.insert(node, offset);
        }
        self.queue_scroll(node);
    }

    pub(super) fn has_scroll_events(&self) -> bool {
        !self.scroll.pending.is_empty()
    }
}

impl ScriptPage {
    pub(crate) fn element_scroll(&self, node: NodeId) -> [f64; 2] {
        self.realm
            .dom
            .as_ref()
            .unwrap()
            .scroll
            .offsets
            .get(&node)
            .copied()
            .unwrap_or_default()
    }

    /// The desktop has already clamped this offset to its last painted frame.
    pub(crate) fn set_element_scroll(&mut self, node: NodeId, offset: [f64; 2]) {
        self.realm
            .dom
            .as_mut()
            .unwrap()
            .update_element_scroll(node, offset);
    }

    pub(crate) fn set_viewport_scroll(&mut self, top: f64) {
        let dom = self.realm.dom.as_mut().unwrap();
        if !dom.scroll.viewport_request && self.realm.window_scroll[1] != top {
            self.realm.window_scroll[1] = top;
            dom.queue_scroll(Document::ROOT);
        }
    }

    pub(crate) fn take_viewport_scroll(&mut self) -> Option<f64> {
        std::mem::take(&mut self.realm.dom.as_mut().unwrap().scroll.viewport_request)
            .then_some(self.realm.window_scroll[1])
    }

    pub(super) fn apply_element_scroll(&mut self, layout: &mut LayoutPage) {
        let dom = self.realm.dom.as_mut().unwrap();
        if dom.scroll.offsets.is_empty() {
            return;
        }
        let regions: HashMap<_, _> = layout.scroll_regions().collect();
        dom.scroll.offsets.retain(|id, offset| {
            let Some(maximum) = regions.get(id) else {
                return false;
            };
            *offset = [0, 1].map(|axis| offset[axis].min(maximum[axis]));
            *offset != [0.0; 2]
        });
        layout.offset_scroll_contents(|node| dom.scroll.offsets.get(&node).copied());
    }
}

impl Realm {
    pub(super) fn poll_scroll_event(&mut self) -> bool {
        let Some(node) = self.dom.as_mut().unwrap().scroll.pending.pop_front() else {
            return false;
        };
        self.reset_budget();
        if let Ok(target) = self.dom_wrapper(node) {
            self.dispatch_event_with(target, "scroll", node == Document::ROOT, None, &[]);
        }
        true
    }

    fn viewport_element(&self, node: NodeId) -> bool {
        let document = &self.dom.as_ref().unwrap().document;
        document.node(node).parent == Some(Document::ROOT)
            && document.node(node).name() == Some("html")
    }

    pub(super) fn element_scroll_position(&mut self, node: NodeId) -> RuntimeResult<[f64; 2]> {
        if self.viewport_element(node) {
            return Ok(self.window_scroll);
        }
        let Some(offset) = self
            .dom
            .as_ref()
            .unwrap()
            .scroll
            .offsets
            .get(&node)
            .copied()
        else {
            return Ok([0.0; 2]);
        };
        let geometry = self.node_geometry(node)?;
        Ok([0, 1]
            .map(|axis| offset[axis].min((geometry.scroll[axis] - geometry.client[axis]).max(0.0))))
    }

    pub(in crate::js::runtime) fn request_window_scroll(&mut self, position: [f64; 2]) {
        let next = position.map(|value| value.max(0.0));
        if self.window_scroll != next {
            self.window_scroll = next;
            let dom = self.dom.as_mut().unwrap();
            dom.scroll.viewport_request = true;
            dom.queue_scroll(Document::ROOT);
        }
    }

    pub(super) fn move_element_scroll(
        &mut self,
        node: NodeId,
        position: [f64; 2],
    ) -> RuntimeResult<()> {
        let geometry = self.node_geometry(node)?;
        if self.viewport_element(node) {
            let viewport = self.dom.as_ref().unwrap().viewport;
            let size = [viewport.width, viewport.height];
            let offset = [0, 1].map(|axis| {
                position[axis].clamp(0.0, (geometry.overflow[axis] - size[axis]).max(0.0))
            });
            self.request_window_scroll(offset);
        } else {
            let offset = [0, 1].map(|axis| {
                position[axis].clamp(
                    0.0,
                    (geometry.scroll[axis] - geometry.client[axis]).max(0.0),
                )
            });
            self.dom
                .as_mut()
                .unwrap()
                .update_element_scroll(node, offset);
        }
        Ok(())
    }

    pub(in crate::js::runtime) fn scroll_arguments(
        &mut self,
        current: [f64; 2],
        absolute: bool,
        arguments: &[Value],
    ) -> RuntimeResult<[f64; 2]> {
        let mut next = current;
        if let [Value::Object(_)] = arguments {
            let behavior = self.read_property(&arguments[0], &"behavior".into())?;
            if behavior != Value::Undefined {
                let behavior = self.as_string(behavior)?.to_string_lossy();
                if !matches!(behavior.as_str(), "auto" | "smooth" | "instant") {
                    return Err(Error::new(ErrorKind::Type, "invalid scroll behavior").into());
                }
            }
        } else if arguments.len() == 1 && !arguments[0].nullish() {
            return Err(Error::new(ErrorKind::Type, "expected scroll options or x and y").into());
        }
        for (axis, name) in ["left", "top"].into_iter().enumerate() {
            let value = if arguments.len() < 2 {
                if arguments.is_empty() || arguments[0].nullish() {
                    continue;
                }
                let field = self.read_property(&arguments[0], &name.into())?;
                if field == Value::Undefined {
                    continue;
                }
                field
            } else {
                arguments[axis].clone()
            };
            let number = self.as_number(value)?;
            let number = if number.is_finite() { number } else { 0.0 };
            next[axis] = if absolute {
                number
            } else {
                current[axis] + number
            };
        }
        Ok(next)
    }

    pub(in crate::js::runtime) fn client_rect(&mut self, node: NodeId) -> RuntimeResult<Rect> {
        let geometry = self.node_geometry(node)?;
        let dom = self.dom.as_ref().unwrap();
        let mut rect = geometry.border;
        if !geometry.viewport_fixed
            && (geometry.layout_box || rect.width > 0.0 || rect.height > 0.0)
        {
            rect = rect.offset(-self.window_scroll[0], -self.window_scroll[1]);
            if !dom.scroll.offsets.is_empty() {
                let mut current = dom.tree_parent(node, true);
                while let Some(parent) = current {
                    if let Some([left, top]) = dom.scroll.offsets.get(&parent) {
                        rect = rect.offset(-left, -top);
                    }
                    if self.cached_node_geometry(parent).viewport_fixed {
                        break;
                    }
                    current = dom.tree_parent(parent, true);
                }
            }
        }
        Ok(rect)
    }
}
