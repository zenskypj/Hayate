//! CSSOM scrolling is shared by scripted mutations and native input. Layout
//! boxes remain in document coordinates, so offsetTop and scrollHeight are
//! independent of the position used for painting and client rectangles.
use super::{
    Document, DomState, Error, ErrorKind, NodeId, Realm, RuntimeResult, ScriptPage, Value,
};
use crate::hash::HashMap;
use crate::layout::{LayoutPage, Rect};
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct ScrollState {
    pub(super) offsets: HashMap<NodeId, [f64; 2]>,
    pending: VecDeque<NodeId>,
    viewport_request: bool,
    pub(super) revision: u64,
}

impl DomState {
    pub(super) fn quirks_document(&self, node: NodeId) -> bool {
        if node == Document::ROOT {
            self.document.quirks_mode
        } else {
            self.document_modes.get(&node).is_some_and(|mode| mode.0)
        }
    }

    pub(super) fn flat_parent(&self, node: NodeId) -> Option<NodeId> {
        let parent = self.tree_parent(node, true)?;
        if let Some(root) = self.shadows.get(&parent)
            && !self.shadow_hosts.contains_key(&node)
        {
            let name = self
                .document
                .node(node)
                .attribute("slot")
                .unwrap_or_default();
            if let Some((slot, _)) = self.document.walk(root.root).find(|(_, entry)| {
                crate::html::forms::is_html(entry, "slot")
                    && entry.attribute("name").unwrap_or_default() == name
            }) {
                return Some(slot);
            }
        }
        Some(parent)
    }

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

    pub(crate) fn set_viewport_position(&mut self, position: [f64; 2]) {
        let dom = self.realm.dom.as_mut().unwrap();
        if !dom.scroll.viewport_request && self.realm.window_scroll != position {
            self.realm.window_scroll = position;
            dom.queue_scroll(Document::ROOT);
        }
    }

    pub(crate) fn viewport_scroll_x(&self) -> f64 {
        self.realm.window_scroll[0]
    }

    pub(crate) fn take_viewport_scroll(&mut self) -> Option<[f64; 2]> {
        std::mem::take(&mut self.realm.dom.as_mut().unwrap().scroll.viewport_request)
            .then_some(self.realm.window_scroll)
    }

    pub(crate) fn apply_element_scroll(&mut self, layout: &mut LayoutPage) {
        let dom = self.realm.dom.as_mut().unwrap();
        if dom.scroll.offsets.is_empty() {
            return;
        }
        let regions: HashMap<_, _> = layout.scroll_limits(false).collect();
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

    // cssom-view §5. In quirks mode an independently scrollable body is
    // not an alias for the viewport. Detached and frame documents must use
    // their own mode, never the host document's body.
    pub(super) fn scrolling_element(&mut self, document: NodeId) -> RuntimeResult<Option<NodeId>> {
        use crate::{
            css::{Display, Overflow},
            html::forms::is_html,
        };
        let dom = self.dom.as_ref().unwrap();
        let Some(root) = dom.document.document_element(document) else {
            return Ok(None);
        };
        if !dom.quirks_document(document) {
            return Ok(Some(root));
        }
        if !is_html(dom.document.node(root), "html") {
            return Ok(None);
        }
        let Some(&body) = dom
            .document
            .dom_children(root)
            .iter()
            .find(|&&child| is_html(dom.document.node(child), "body"))
        else {
            return Ok(None);
        };
        if let Some(html) = self.computed_css(Some((root, None)))?
            && html.display != Display::None
            && (html.overflow_x != Overflow::Visible || html.overflow_y != Overflow::Visible)
            && let Some(style) = self.computed_css(Some((body, None)))?
            && !matches!(style.display, Display::None | Display::Contents)
            && ((html.overflow_x != Overflow::Visible && style.overflow_x.scrollable())
                || (html.overflow_y != Overflow::Visible && style.overflow_y.scrollable()))
        {
            return Ok(None);
        }
        Ok(Some(body))
    }

    fn viewport_element(&mut self, node: NodeId) -> RuntimeResult<bool> {
        let document = &self.dom.as_ref().unwrap().document;
        if !document.quirks_mode {
            return Ok(document.node(node).parent == Some(Document::ROOT)
                && document.node(node).name().is_some());
        }
        Ok(document.node(node).name() == Some("body")
            && self.scrolling_element(Document::ROOT)? == Some(node))
    }

    // Walk the containing block chain. Absolute and fixed descendants
    // bypass scroll containers between them and their containing block.
    // Keep the root as a viewport sentinel even in quirks mode, where
    // scrollingElement can be body or null.
    fn scroll_chain(&mut self, node: NodeId) -> RuntimeResult<Vec<(NodeId, bool)>> {
        use crate::css::{Display, Position};
        let mut result = vec![];
        let dom = self.dom.as_ref().unwrap();
        let document = dom.tree_root(node, true);
        let Some(root) = dom.document.document_element(document) else {
            return Ok(result);
        };
        if node == root || self.node_geometry(node)?.viewport_fixed {
            return Ok(result);
        }
        let mut position = self
            .computed_css(Some((node, None)))?
            .map_or(Position::Static, |style| style.position);
        let mut current = node;
        while let Some(id) = self.dom.as_ref().unwrap().flat_parent(current) {
            current = id;
            let dom = self.dom.as_ref().unwrap();
            if dom.document.node(id).name().is_none() {
                continue;
            }
            if id == root {
                if position != Position::Fixed
                    || self
                        .computed_css(Some((root, None)))?
                        .is_some_and(|style| style.establishes_containing_block())
                {
                    result.push((root, true));
                }
                break;
            }
            let Some(style) = self.computed_css(Some((id, None)))? else {
                continue;
            };
            if style.display == Display::Contents
                || match position {
                    Position::Fixed => !style.establishes_containing_block(),
                    Position::Absolute => {
                        style.position == Position::Static && !style.establishes_containing_block()
                    }
                    _ => style.display == Display::Inline && style.position == Position::Static,
                }
            {
                continue;
            }
            let geometry = self.cached_node_geometry(id);
            if geometry.scroll_container {
                result.push((id, false));
            }
            if geometry.viewport_fixed {
                break;
            }
            position = style.position;
        }
        Ok(result)
    }

    pub(super) fn scroll_parent(&mut self, node: NodeId) -> RuntimeResult<Option<NodeId>> {
        let dom = self.dom.as_ref().unwrap();
        let document = dom.tree_root(node, true);
        if crate::html::forms::is_html(dom.document.node(node), "body") {
            return Ok(None);
        }
        let geometry = self.node_geometry(node)?;
        if !geometry.layout_box && geometry.border == Rect::default() {
            return Ok(None);
        }
        for (id, viewport) in self.scroll_chain(node)? {
            if viewport {
                return self.scrolling_element(document);
            }
            let dom = self.dom.as_ref().unwrap();
            let mut root = dom.tree_root(id, false);
            let mut hidden = false;
            while let Some(&host) = dom.shadow_hosts.get(&root) {
                if !dom.shadows[&host].open
                    && !std::iter::successors(Some(node), |&id| dom.tree_parent(id, true))
                        .any(|id| id == root)
                {
                    hidden = true;
                    break;
                }
                root = dom.tree_root(host, false);
            }
            if !hidden {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    pub(super) fn viewport_extent(&mut self) -> RuntimeResult<[f64; 2]> {
        let dom = self.dom.as_ref().unwrap();
        let Some(root) = dom.document.document_element(Document::ROOT) else {
            return Ok([dom.viewport.width, dom.viewport.height]);
        };
        self.node_geometry(root)?;
        Ok(self.dom.as_ref().unwrap().geometry.as_ref().unwrap().extent)
    }

    pub(super) fn element_scroll_position(&mut self, node: NodeId) -> RuntimeResult<[f64; 2]> {
        if self.viewport_element(node)? {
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
        Ok(geometry.clamp_scroll(offset))
    }

    pub(in crate::js::runtime) fn request_window_scroll(
        &mut self,
        position: [f64; 2],
    ) -> RuntimeResult<()> {
        let viewport = self.dom.as_ref().unwrap().viewport;
        let size = [viewport.width, viewport.height];
        let extent = self.viewport_extent()?;
        let next = [0, 1].map(|axis| position[axis].clamp(0., (extent[axis] - size[axis]).max(0.)));
        if self.window_scroll != next {
            self.window_scroll = next;
            let dom = self.dom.as_mut().unwrap();
            dom.scroll.viewport_request = true;
            dom.queue_scroll(Document::ROOT);
        }
        Ok(())
    }

    pub(super) fn move_element_scroll(
        &mut self,
        node: NodeId,
        position: [f64; 2],
    ) -> RuntimeResult<()> {
        if self.viewport_element(node)? {
            return self.request_window_scroll(position);
        }
        let geometry = self.node_geometry(node)?;
        self.dom
            .as_mut()
            .unwrap()
            .update_element_scroll(node, geometry.clamp_scroll(position));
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
        if let Some(rect) = self.svg_client_rect(node)? {
            return Ok(rect);
        }
        let geometry = self.node_geometry(node)?;
        if !geometry.layout_box && geometry.border == Rect::default() {
            return Ok(geometry.border);
        }
        Ok(self.client_matrix(node, false)?.bounds(geometry.border))
    }

    /// Every client rectangle of an element, one for each line or column
    /// that it is broken into.
    pub(super) fn client_rects(&mut self, node: NodeId) -> RuntimeResult<Vec<Rect>> {
        let rect = self.client_rect(node)?;
        if rect == Rect::default() && !self.cached_node_geometry(node).layout_box {
            return Ok(Vec::new());
        }
        let Some(pieces) = self
            .geometry_for(node)
            .and_then(|geometry| geometry.pieces.get(&node))
            .cloned()
        else {
            return Ok(vec![rect]);
        };
        let matrix = self.client_matrix(node, false)?;
        Ok(pieces.into_iter().map(|rect| matrix.bounds(rect)).collect())
    }

    /// Maps layout coordinates of a box to the viewport. `inside` also
    /// applies the scroll position of the box itself, for its contents.
    pub(super) fn client_matrix(
        &mut self,
        node: NodeId,
        inside: bool,
    ) -> RuntimeResult<crate::layout::Affine> {
        // CSSOM View uses the transformed border box. Compose all ancestors
        // before taking the bounds so opposite rotations cancel correctly.
        use crate::layout::Affine;
        let mut matrix = Affine::IDENTITY;
        let mut current = node;
        let fixed = loop {
            let entry = self.cached_node_geometry(current);
            if (inside || current != node)
                && let Some(offset) = self.dom.as_ref().unwrap().scroll.offsets.get(&current)
            {
                let [left, top] = entry.clamp_scroll(*offset);
                matrix = Affine::translate(-left, -top).multiply(matrix);
            }
            if let Some(transform) = entry.transform {
                matrix = transform.multiply(matrix);
            }
            if entry.sticky {
                self.ensure_hit_scene()?;
                let [x, y] = self.cached_node_geometry(current).sticky_offset;
                matrix = Affine::translate(x, y).multiply(matrix);
            }
            if entry.viewport_fixed {
                break true;
            }
            let Some(parent) = entry
                .positioned_parent
                .or_else(|| self.dom.as_ref().unwrap().flat_parent(current))
            else {
                break false;
            };
            current = parent;
        };
        Ok(if fixed {
            matrix
        } else {
            Affine::translate(-self.window_scroll[0], -self.window_scroll[1]).multiply(matrix)
        })
    }
}

impl Realm {
    pub(super) fn check_visibility(&mut self, node: NodeId, options: Value) -> RuntimeResult<bool> {
        use crate::css::Display;
        let mut check_opacity = false;
        let mut check_visibility = false;
        if !options.nullish() {
            if !matches!(options, Value::Object(_)) {
                return Err(Error::new(ErrorKind::Type, "expected visibility options").into());
            }
            for name in [
                "checkOpacity",
                "checkVisibilityCSS",
                "contentVisibilityAuto",
                "opacityProperty",
                "visibilityProperty",
            ] {
                let flag = self.read_property(&options, &name.into())?.truthy();
                match name {
                    "checkOpacity" | "opacityProperty" => check_opacity |= flag,
                    "checkVisibilityCSS" | "visibilityProperty" => check_visibility |= flag,
                    _ => {}
                }
            }
        }
        if self.dom.as_ref().unwrap().tree_root(node, true) != Document::ROOT {
            return Ok(false);
        }
        let mut current = Some(node);
        while let Some(id) = current.filter(|&id| id != Document::ROOT) {
            let dom = self.dom.as_ref().unwrap();
            current = dom.tree_parent(id, true);
            if dom.document.node(id).name().is_none() {
                continue;
            }
            let Some(style) = self.computed_css(Some((id, None)))? else {
                return Ok(false);
            };
            if style.display == Display::None
                || (id == node
                    && (style.display == Display::Contents || (check_visibility && !style.visible)))
                || (id != node && style.skips_contents())
                || (check_opacity && style.opacity == 0.0)
            {
                return Ok(false);
            }
        }
        let geometry = self.node_geometry(node)?;
        Ok(geometry.layout_box
            || geometry.border != Rect::default()
            || self
                .dom
                .as_ref()
                .unwrap()
                .document
                .node(node)
                .children
                .is_empty())
    }

    pub(super) fn scroll_element_into_view(
        &mut self,
        node: NodeId,
        options: Value,
        if_needed: bool,
    ) -> RuntimeResult<()> {
        let mut block = Alignment::Start;
        let mut inline = Alignment::Nearest;
        let mut nearest = false;
        if if_needed {
            block = if options == Value::Undefined || options.truthy() {
                Alignment::Center
            } else {
                Alignment::Nearest
            };
            inline = block;
        } else if matches!(options, Value::Object(_)) {
            for name in ["behavior", "block", "container", "inline"] {
                let value = self.read_property(&options, &name.into())?;
                if value == Value::Undefined {
                    continue;
                }
                let word = self.as_string(value)?.to_string_lossy();
                match name {
                    "behavior" if matches!(word.as_str(), "instant" | "smooth" | "auto") => {}
                    "container" if matches!(word.as_str(), "nearest" | "all") => {
                        nearest = word == "nearest"
                    }
                    "block" => block = Alignment::parse(&word)?,
                    "inline" => inline = Alignment::parse(&word)?,
                    _ => {
                        return Err(
                            Error::new(ErrorKind::Type, "invalid scrollIntoView option").into()
                        );
                    }
                }
            }
        } else if !options.nullish() && !options.truthy() {
            block = Alignment::End;
        }
        let target = self.node_geometry(node)?;
        if !target.layout_box && target.border == Rect::default() || target.viewport_fixed {
            return Ok(());
        }
        let Some(target_style) = self.computed_css(Some((node, None)))? else {
            return Ok(());
        };
        let margin = target_style
            .scroll_margin
            .map(|v| v.resolve(0.0).unwrap_or_default());
        for (id, viewport) in self.scroll_chain(node)? {
            let Some(style) = self.computed_css(Some((id, None)))? else {
                continue;
            };
            let container = self.node_geometry(id)?;
            let (origin, size) = if viewport {
                let viewport = self.dom.as_ref().unwrap().viewport;
                ([0.0, 0.0], [viewport.width, viewport.height])
            } else {
                let bounds = self.client_rect(id)?;
                (
                    [
                        bounds.x + container.client_origin[0],
                        bounds.y + container.client_origin[1],
                    ],
                    container.client,
                )
            };
            let rect = self.client_rect(node)?;
            let position = if viewport {
                self.window_scroll
            } else {
                self.element_scroll_position(id)?
            };
            let vertical = style.writing_mode != crate::css::WritingMode::HorizontalTb;
            let next = [0, 1].map(|i| {
                let (start, end) = [(3, 1), (0, 2)][i];
                let a = [rect.x, rect.y][i] - margin[start];
                let b = [rect.right(), rect.bottom()][i] + margin[end];
                let left = origin[i]
                    + style.scroll_padding[start]
                        .resolve(size[i])
                        .unwrap_or_default();
                let right = origin[i] + size[i]
                    - style.scroll_padding[end]
                        .resolve(size[i])
                        .unwrap_or_default();
                if if_needed && a >= left && b <= right {
                    return position[i];
                }
                let (align, reverse) = if (i == 0) != vertical {
                    (inline, style.right_to_left)
                } else {
                    (
                        block,
                        style.writing_mode == crate::css::WritingMode::VerticalRl,
                    )
                };
                position[i] + align.offset(a - left, b - right, reverse)
            });
            if viewport {
                self.request_window_scroll(next)?;
            } else {
                self.move_element_scroll(id, next)?;
            }
            if nearest || container.viewport_fixed {
                break;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Alignment {
    Start,
    End,
    Center,
    Nearest,
}

impl Alignment {
    fn parse(value: &str) -> RuntimeResult<Self> {
        Ok(match value {
            "start" => Self::Start,
            "end" => Self::End,
            "center" => Self::Center,
            "nearest" => Self::Nearest,
            _ => return Err(Error::new(ErrorKind::Type, "invalid scroll alignment").into()),
        })
    }

    fn offset(self, near: f64, far: f64, reverse: bool) -> f64 {
        match self {
            Self::Start => {
                if reverse {
                    far
                } else {
                    near
                }
            }
            Self::End => {
                if reverse {
                    near
                } else {
                    far
                }
            }
            Self::Center => (near + far) / 2.0,
            Self::Nearest if near * far <= 0.0 => 0.0,
            Self::Nearest if near.abs() < far.abs() => near,
            Self::Nearest => far,
        }
    }
}
