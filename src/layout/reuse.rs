//! Keeps the boxes of unchanged parts of a page for the next layout.
//!
//! A box is reused if everything its layout reads is as it was: the nodes and
//! styles below it, the state of its controls and images, its parent, and
//! the arguments of the call. Boxes positioned against an ancestor also need
//! the styles of all ancestors. `KAZE_LAYOUT_VERIFY` compares the outcome
//! with a layout from scratch.
use std::{rc::Rc, sync::Arc};

use super::{
    CollapsedMargins, ElementBox, Engine, FloatContext, Fragment, FragmentKind, Intrinsic,
    Override, SharedPaint, Space, TextAlignment, TextMeasurer, floats, forms, shared::Fragments,
    svg,
};
use crate::{
    css::{ComputedStyle, Display, ListStyleType, Overflow, Position, Viewport},
    hash::HashMap,
    html::{Document, Node, NodeId, NodeKind},
    resources::RasterImage,
};

/// Generated nodes get identifiers far above those of the document, so the
/// same `::before` keeps its identifier while the document grows.
pub(crate) const GENERATED: usize = 1 << 30;
/// Boxes kept per element, for the sizes that flex and grid layout try.
const VARIANTS: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Role {
    Before,
    BeforeText,
    After,
    AfterText,
    Backdrop,
    /// A missing table part around a run that starts with the owner.
    Wrapper(u8),
}

#[derive(Clone, Default)]
pub(super) struct GeneratedIds {
    slots: HashMap<(NodeId, Role), (usize, u64)>,
    free: Vec<usize>,
    next: usize,
    pass: u64,
    /// Styles of table parts, by the style of their parent.
    wrappers: HashMap<NodeId, (Rc<ComputedStyle>, Rc<ComputedStyle>)>,
}

impl GeneratedIds {
    pub(super) fn id(&mut self, owner: NodeId, role: Role) -> NodeId {
        let slot = self.slots.entry((owner, role)).or_insert_with(|| {
            let slot = self.free.pop().unwrap_or_else(|| {
                self.next += 1;
                self.next - 1
            });
            (slot, 0)
        });
        slot.1 = self.pass;
        NodeId::from_index(GENERATED + slot.0)
    }

    pub(super) fn wrapper_style(
        &mut self,
        id: NodeId,
        parent: &Rc<ComputedStyle>,
        display: Display,
    ) -> Rc<ComputedStyle> {
        if let Some((from, style)) = self.wrappers.get(&id)
            && Rc::ptr_eq(from, parent)
            && style.display == display
        {
            return Rc::clone(style);
        }
        let mut style = ComputedStyle::anonymous(parent);
        style.display = display;
        let style = Rc::new(style);
        self.wrappers
            .insert(id, (Rc::clone(parent), Rc::clone(&style)));
        style
    }

    fn finish_pass(&mut self) {
        let Self {
            slots,
            free,
            wrappers,
            pass,
            ..
        } = self;
        slots.retain(|_, &mut (slot, used)| {
            let keep = used == *pass;
            if !keep {
                free.push(slot);
                wrappers.remove(&NodeId::from_index(GENERATED + slot));
            }
            keep
        });
        *pass += 1;
    }
}

/// Inputs shared by all boxes of a page.
#[derive(Clone, Copy, PartialEq)]
struct Global {
    window: Viewport,
    viewport: Viewport,
    overflow: Option<NodeId>,
    quirks: [bool; 2],
    root_font: f64,
    fonts: u64,
    isolated: bool,
    language: &'static str,
}

/// State of one node that layout reads from outside the document tree.
#[derive(PartialEq)]
struct Special {
    image: Option<Pointer<RasterImage>>,
    natural: Option<(f64, f64)>,
    control: Option<Box<Control>>,
}

#[derive(PartialEq)]
struct Control {
    value: String,
    checked: [bool; 2],
    caret: Option<Option<(usize, usize)>>,
    alignment: Option<TextAlignment>,
}

/// Compares by address. Holding the value keeps the address in use.
struct Pointer<T>(Arc<T>);

impl<T> PartialEq for Pointer<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

struct Fact {
    node: Arc<Node>,
    style: Option<Rc<ComputedStyle>>,
    marker: Option<Rc<ComputedStyle>>,
    placeholder: Option<Rc<ComputedStyle>>,
    special: Option<Box<Special>>,
    number: i64,
}

/// A value per node, for both ranges of identifiers.
struct PerNode<T>([Vec<T>; 2]);

impl<T> Default for PerNode<T> {
    fn default() -> Self {
        Self([Vec::new(), Vec::new()])
    }
}

impl<T> PerNode<T> {
    fn place(id: NodeId) -> (usize, usize) {
        let index = id.index();
        if index < GENERATED {
            (0, index)
        } else {
            (1, index - GENERATED)
        }
    }

    fn get(&self, id: NodeId) -> Option<&T> {
        let (range, index) = Self::place(id);
        self.0[range].get(index)
    }

    fn get_mut(&mut self, id: NodeId) -> Option<&mut T> {
        let (range, index) = Self::place(id);
        self.0[range].get_mut(index)
    }

    fn set(&mut self, id: NodeId, value: T)
    where
        T: Default,
    {
        let (range, index) = Self::place(id);
        let list = &mut self.0[range];
        if list.len() <= index {
            list.resize_with(index + 1, T::default);
        }
        list[index] = value;
    }
}

/// Effects of a layout besides its result.
#[derive(Clone)]
pub(super) enum Effect {
    Viewport(NodeId, [Option<f64>; 2]),
    Nested(NodeId, (NodeId, usize)),
    Tracks(NodeId, Rc<[super::UsedGridAxis; 2]>),
    Escapes,
    Scrollbar(NodeId),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    width: u64,
    height: Option<u64>,
    quirks_height: Option<u64>,
    force: [Option<u64>; 2],
    shrink: bool,
    /// Whether only a height is wanted, of this or of another element.
    measuring: [bool; 2],
    shared: bool,
}

struct Kept {
    key: Key,
    made: u64,
    used: u64,
    /// Levels of nesting below this call.
    levels: usize,
    steps: usize,
    /// The highest edge compared with floats, from the origin of the call.
    floats_from: f64,
    /// Scrollbars known before the call.
    bars: Box<[NodeId]>,
    effects: Box<[Effect]>,
    node: Option<NodeId>,
    generated: Option<NodeId>,
    pointer_events: bool,
    cursor: crate::css::Cursor,
    rect: super::Rect,
    paint: SharedPaint,
    children: Fragments,
    trailing: CollapsedMargins,
    natural_height: f64,
}

#[derive(Clone, Copy, Default)]
struct Span {
    start: u32,
    end: u32,
    /// Something inside can gain a scrollbar.
    scrolls: bool,
}

#[derive(Default)]
pub(crate) struct Boxes {
    pub(super) ids: GeneratedIds,
    disabled: bool,
    /// A layout ran out of budget. Reuse would make the cut-off point vary.
    truncated: bool,
    global: Option<Global>,
    facts: PerNode<Option<Fact>>,
    kept: HashMap<NodeId, Vec<Kept>>,
    intrinsic: HashMap<NodeId, Intrinsic>,
    artwork: HashMap<NodeId, Vec<(Space, Option<Arc<RasterImage>>)>>,
    spans: PerNode<Span>,
    pass: u64,
    counts: [usize; 3],
}

impl std::fmt::Debug for Boxes {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Boxes")
            .field("kept", &self.kept.len())
            .finish_non_exhaustive()
    }
}

impl Boxes {
    /// For a layout from scratch, with the same names for generated nodes.
    pub(super) fn without_reuse(&self) -> Self {
        Self {
            disabled: true,
            ids: self.ids.clone(),
            ..Self::default()
        }
    }

    fn forget(&mut self) {
        self.facts = PerNode::default();
        self.kept.clear();
        self.intrinsic.clear();
        self.artwork.clear();
    }

    pub(super) fn finish_pass(&mut self, truncated: bool, intrinsic: HashMap<NodeId, Intrinsic>) {
        self.ids.finish_pass();
        self.spans = PerNode::default();
        self.pass += 1;
        self.truncated |= truncated;
        if self.disabled || self.truncated {
            self.forget();
        } else {
            self.intrinsic = intrinsic;
        }
    }

    /// Boxes reused, laid out and remembered since the last call.
    pub(super) fn take_counts(&mut self) -> [usize; 3] {
        std::mem::take(&mut self.counts)
    }

    pub(super) fn record_artwork(
        &mut self,
        id: NodeId,
        space: Space,
        image: Option<&Arc<RasterImage>>,
    ) {
        let list = self.artwork.entry(id).or_default();
        if !list.iter().any(|(known, _)| known.same(space)) {
            list.push((space, image.cloned()));
        }
    }
}

impl Space {
    fn same(self, other: Self) -> bool {
        let bits = |space: Self| {
            (
                space.width.to_bits(),
                space.height.map(f64::to_bits),
                space.quirks_height.map(f64::to_bits),
            )
        };
        bits(self) == bits(other)
    }
}

fn same_style(a: Option<&Rc<ComputedStyle>>, b: Option<&Rc<ComputedStyle>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

fn same_node(a: &Arc<Node>, b: &Arc<Node>) -> bool {
    Arc::ptr_eq(a, b) || a.parent == b.parent && a.children == b.children && a.kind == b.kind
}

/// What the layout of a subtree reads from its ancestors.
#[derive(Clone, Copy, Default)]
struct Outward {
    absolute: bool,
    fixed: bool,
    sticky: bool,
}

/// Progress of the enclosing call, put aside while an element is laid out.
pub(super) struct Attempt {
    key: Key,
    bars: Box<[NodeId]>,
    effects: usize,
    budget: usize,
    deepest: usize,
    floats: Option<(Option<f64>, usize)>,
}

impl<M: TextMeasurer> Engine<'_, M> {
    fn special(&self, id: NodeId, node: &Node) -> Option<Box<Special>> {
        let NodeKind::Element { name, .. } = &node.kind else {
            return None;
        };
        let image = match name.as_str() {
            "canvas" => self.document.canvas_images.get(&id),
            _ => None,
        }
        .or_else(|| self.resources.images.get(&id));
        let natural = (name == "img" || forms::is_image_submitter(node))
            .then(|| self.image_dimensions(id))
            .flatten();
        let control = if forms::input(node).is_some() {
            let mut value = self.forms.value(self.document, id).to_string();
            for file in self.forms.files(id) {
                value.push('\0');
                value.push_str(&file.name);
            }
            Some(value)
        } else if forms::is_html(node, "select") {
            let options = forms::select_options(self.document, id);
            let selected = self.forms.selection(self.document, id, &options);
            let mut value = String::new();
            for &option in options
                .iter()
                .take(64)
                .chain(selected.first())
            {
                value.push(if selected.contains(&option) { '1' } else { '0' });
                value.push_str(&forms::option_label(self.document, option));
                value.push('\0');
            }
            Some(value)
        } else {
            None
        };
        let control = control.map(|value| {
            Box::new(Control {
                value,
                checked: [
                    self.forms.checked(self.document, id),
                    self.forms.indeterminate.contains(&id),
                ],
                caret: (self.forms.focus == Some(id)).then(|| {
                    self.forms
                        .caret
                        .filter(|(node, _, _)| *node == id)
                        .map(|(_, anchor, caret)| (anchor, caret))
                }),
                alignment: self.forms.text_alignments.get(&id).copied(),
            })
        });
        (image.is_some() || natural.is_some() || control.is_some()).then(|| {
            Box::new(Special {
                image: image.cloned().map(Pointer),
                natural,
                control,
            })
        })
    }

    /// Compares the page with the previous layout and drops every box that
    /// does not apply any more.
    pub(super) fn prepare_reuse(&mut self, window: Viewport) {
        if self.boxes.disabled || self.boxes.truncated {
            return;
        }
        let document = self.document;
        if !document.translations.is_empty() {
            self.boxes.forget();
            self.boxes.global = None;
            return;
        }
        let global = Global {
            window,
            viewport: self.viewport,
            overflow: self.viewport_overflow,
            quirks: [document.quirks_mode, document.limited_quirks_mode],
            root_font: document
                .document_element(Document::ROOT)
                .and_then(|id| self.styles.get(&id))
                .map_or(16.0, |style| style.font.size),
            fonts: self.measure.revision(),
            isolated: self.resources.isolate_images,
            language: crate::ui!("送信", "Submit"),
        };
        if self.boxes.global != Some(global) {
            self.boxes.forget();
            self.boxes.global = Some(global);
        }
        let mut old = std::mem::take(&mut self.boxes.facts);
        let mut facts = PerNode::<Option<Fact>>::default();
        let mut order = Vec::new();
        let mut places = PerNode::<u32>::default();
        // Same node and style, same parent, same ancestors.
        let mut same = Vec::<[bool; 4]>::new();
        for (id, _) in document.walk(Document::ROOT) {
            let node = document.shared_nodes().shared(id.index()).unwrap();
            let style = self.styles.get(&id).cloned();
            let style = style.as_ref();
            let number = if style.is_some_and(|style| {
                style.display == Display::ListItem
                    && !matches!(
                        style.list_style_type,
                        ListStyleType::None
                            | ListStyleType::Disc
                            | ListStyleType::Circle
                            | ListStyleType::Square
                    )
            }) {
                self.list_number(id)
            } else {
                0
            };
            let marker = self.marker_styles.get(&id);
            let placeholder = self.placeholders.get(&id);
            let special = self.special(id, node);
            let before = old.get_mut(id).and_then(Option::take);
            let styled = before.as_ref().is_some_and(|before| {
                same_style(before.style.as_ref(), style) && before.node.parent == node.parent
            });
            let same_facts = styled
                && before.as_ref().is_some_and(|before| {
                    same_node(&before.node, node)
                        && same_style(before.marker.as_ref(), marker)
                        && same_style(before.placeholder.as_ref(), placeholder)
                        && before.special == special
                        && before.number == number
                });
            let own = same_facts
                // Playback state changes without a trace in the document.
                && !matches!(node.name(), Some("video" | "audio"))
                && style.is_none_or(|style| !style.subgrid_columns && !style.subgrid_rows);
            let fact = match before {
                Some(before) if same_facts => before,
                _ => Fact {
                    node: Arc::clone(node),
                    style: style.cloned(),
                    marker: marker.cloned(),
                    placeholder: placeholder.cloned(),
                    special,
                    number,
                },
            };
            let above = node.parent.and_then(|parent| {
                let place = *places.get(parent)? as usize;
                Some((same[place], self.styles.get(&parent)?.display))
            });
            let (parent, ancestors) = match above {
                Some(([_, styled, parent, ancestors], display)) => (
                    styled && (parent || !matches!(display, Display::Inline | Display::Contents)),
                    styled && ancestors,
                ),
                None => (true, true),
            };
            places.set(id, order.len() as u32);
            order.push(id);
            same.push([own, styled, parent, ancestors]);
            facts.set(id, Some(fact));
        }
        // Children come after their parents, so walk backwards to sum up.
        let count = order.len();
        let mut clean = same.iter().map(|same| same[0]).collect::<Vec<_>>();
        let mut outward = vec![Outward::default(); count];
        let mut scrolls = vec![false; count];
        let mut ends = (1..=count as u32).collect::<Vec<_>>();
        let mut spans = PerNode::<Span>::default();
        let mut kept = std::mem::take(&mut self.boxes.kept);
        let mut intrinsic = std::mem::take(&mut self.boxes.intrinsic);
        let mut artwork = std::mem::take(&mut self.boxes.artwork);
        let mut next_kept = HashMap::default();
        for index in (0..count).rev() {
            let id = order[index];
            let node = document.node(id);
            let style = self.styles.get(&id).cloned();
            let hidden = style
                .as_ref()
                .is_some_and(|style| style.display == Display::None);
            if hidden && node.namespace() == Some(crate::html::Namespace::Html) {
                // Nothing in here takes part in layout.
                clean[index] = same[index][1];
                outward[index] = Outward::default();
                scrolls[index] = false;
            }
            if clean[index] && svg::is_root(node) {
                // Artwork can also refer to other parts of the document.
                let drawn = artwork.remove(&id).unwrap_or_default();
                let mut cache = self
                    .resources
                    .svg
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                clean[index] = drawn.iter().all(|(space, image)| {
                    let now = cache.render(
                        document,
                        id,
                        *space,
                        &self.styles,
                        self.resources,
                        self.measure,
                    );
                    now.as_ref().map(Arc::as_ptr) == image.as_ref().map(Arc::as_ptr)
                });
                if clean[index] && !drawn.is_empty() {
                    self.boxes.artwork.insert(id, drawn);
                }
            }
            let mut needs = outward[index];
            let position = style
                .as_ref()
                .filter(|_| node.name().is_some())
                .map_or(Position::Static, |style| style.position);
            if let Some(style) = &style {
                scrolls[index] |= style.overflow_y == Overflow::Auto;
                if style.establishes_containing_block() {
                    needs.absolute = false;
                    needs.fixed = false;
                } else if position != Position::Static {
                    needs.absolute = false;
                }
            }
            needs.sticky |= position == Position::Sticky;
            let [_, _, parent_same, ancestors_same] = same[index];
            if clean[index] {
                if let Some(value) = intrinsic.remove(&id) {
                    self.intrinsic.insert(id, value);
                }
                if parent_same
                    && (ancestors_same || !(needs.absolute || needs.fixed || needs.sticky))
                    && let Some(list) = kept.remove(&id)
                {
                    next_kept.insert(id, list);
                }
            }
            spans.set(
                id,
                Span {
                    start: index as u32,
                    end: ends[index],
                    scrolls: scrolls[index],
                },
            );
            needs.absolute |= position == Position::Absolute;
            needs.fixed |= position == Position::Fixed;
            if let Some(&parent) = node.parent.and_then(|parent| places.get(parent))
                && (parent as usize) < index
            {
                let parent = parent as usize;
                clean[parent] &= clean[index];
                scrolls[parent] |= scrolls[index];
                ends[parent] = ends[parent].max(ends[index]);
                let above = &mut outward[parent];
                above.absolute |= needs.absolute;
                above.fixed |= needs.fixed;
                above.sticky |= needs.sticky;
            }
        }
        self.boxes.kept = next_kept;
        self.boxes.facts = facts;
        self.boxes.spans = spans;
    }

    fn known_bars(&self, id: NodeId) -> Box<[NodeId]> {
        let Some(span) = self.boxes.spans.get(id).filter(|span| span.scrolls) else {
            return Box::default();
        };
        let mut bars = self
            .auto_scrollbars
            .iter()
            .copied()
            .filter(|&bar| {
                self.boxes
                    .spans
                    .get(bar)
                    .is_some_and(|bar| (span.start..span.end).contains(&bar.start))
            })
            .collect::<Vec<_>>();
        bars.sort_unstable();
        bars.into()
    }

    /// Finds a box for this call, or starts to watch its layout.
    /// `Err(None)` stands for a layout that cannot be kept.
    pub(super) fn recall(
        &mut self,
        id: NodeId,
        space: Space,
        force: Override,
        depth: usize,
        shared: &mut Option<FloatContext<'_>>,
    ) -> Result<ElementBox, Option<Attempt>> {
        if self.boxes.disabled
            || self.boxes.truncated
            || self.boxes.global.is_none()
            || !self.subgrids.is_empty()
        {
            return Err(None);
        }
        let key = Key {
            width: space.width.to_bits(),
            height: space.height.map(f64::to_bits),
            quirks_height: space.quirks_height.map(f64::to_bits),
            force: [force.width, force.height].map(|size| size.map(f64::to_bits)),
            shrink: force.shrink_width,
            measuring: [
                self.measuring_height == Some(id),
                self.measuring_height.is_some(),
            ],
            shared: shared.is_some(),
        };
        let bars = self.known_bars(id);
        let floats = shared
            .as_mut()
            .map(|context| context.exclusions.watch());
        let pass = self.boxes.pass;
        let style = &self.styles[&id];
        // Collapsed borders replace the styles of table parts after the page
        // was compared.
        let as_compared = self
            .boxes
            .facts
            .get(id)
            .and_then(Option::as_ref)
            .is_some_and(|fact| same_style(fact.style.as_ref(), Some(style)));
        let found = self.boxes.kept.get_mut(&id).and_then(|list| {
            list.iter_mut().find(|kept| {
                kept.key == key
                    && kept.bars == bars
                    && (kept.made == pass || as_compared)
                    && depth + kept.levels < super::MAX_LAYOUT_DEPTH
                    && kept.steps <= self.budget
                    && shared.as_ref().is_none_or(|context| {
                        let top = context.exclusions.absolute(context.y);
                        context.exclusions.clear_from(top + kept.floats_from)
                    })
            })
        });
        let Some(kept) = found else {
            self.boxes.counts[1] += 1;
            return Err(Some(Attempt {
                key,
                bars,
                effects: self.effects.len(),
                budget: self.budget,
                deepest: std::mem::replace(&mut self.deepest, depth),
                floats,
            }));
        };
        kept.used = pass;
        self.boxes.counts[0] += 1;
        let result = ElementBox {
            fragment: Fragment {
                node: kept.node,
                generated: kept.generated,
                pointer_events: kept.pointer_events,
                cursor: kept.cursor,
                rect: kept.rect,
                kind: FragmentKind::Box(kept.paint.clone()),
                children: kept.children.clone(),
            },
            trailing: kept.trailing,
            natural_height: kept.natural_height,
            edges: Self::edges(style, space.width),
        };
        self.budget -= kept.steps;
        self.deepest = self.deepest.max(depth + kept.levels);
        if let (Some(context), Some((reached, _))) = (shared, floats) {
            let from = context.exclusions.absolute(context.y) + kept.floats_from;
            context.exclusions.unwatch(reached, from);
        }
        for effect in kept.effects.clone() {
            self.apply(effect);
        }
        Ok(result)
    }

    pub(super) fn apply(&mut self, effect: Effect) {
        match &effect {
            Effect::Viewport(id, position) => {
                self.viewport_positions.insert(*id, *position);
            }
            Effect::Nested(id, place) => {
                self.nested_positions.insert(*id, *place);
            }
            Effect::Tracks(id, tracks) => {
                self.grid_tracks.insert(*id, Rc::clone(tracks));
            }
            Effect::Escapes => self.escapes_clip = true,
            Effect::Scrollbar(id) => {
                self.auto_scrollbars.insert(*id);
            }
        }
        self.effects.push(effect);
    }

    /// Ends the watch and keeps the result if it can serve again.
    pub(super) fn remember(
        &mut self,
        id: NodeId,
        depth: usize,
        attempt: Attempt,
        exclusions: Option<(&mut floats::Exclusions, f64)>,
        result: Option<&ElementBox>,
    ) {
        let levels = self.deepest.saturating_sub(depth);
        self.deepest = self.deepest.max(attempt.deepest);
        let mut floats_from = f64::INFINITY;
        let mut alone = true;
        if let (Some((exclusions, y)), Some((reached, count))) = (exclusions, attempt.floats) {
            let lowest = exclusions.watched();
            floats_from = lowest - y;
            alone = exclusions.count() == count && exclusions.clear_from(lowest);
            exclusions.unwatch(reached, lowest);
        }
        let Some(result) = result.filter(|_| alone && !self.truncated) else {
            return;
        };
        let FragmentKind::Box(paint) = &result.fragment.kind else {
            return;
        };
        let pass = self.boxes.pass;
        let kept = Kept {
            key: attempt.key,
            made: pass,
            used: pass,
            levels,
            steps: attempt.budget - self.budget,
            floats_from,
            bars: attempt.bars,
            effects: self.effects[attempt.effects..].into(),
            node: result.fragment.node,
            generated: result.fragment.generated,
            pointer_events: result.fragment.pointer_events,
            cursor: result.fragment.cursor,
            rect: result.fragment.rect,
            paint: paint.clone(),
            children: result.fragment.children.clone(),
            trailing: result.trailing,
            natural_height: result.natural_height,
        };
        self.boxes.counts[2] += 1;
        let list = self.boxes.kept.entry(id).or_default();
        let place = list
            .iter()
            .position(|old| old.key == kept.key && old.bars == kept.bars)
            .or_else(|| {
                (list.len() >= VARIANTS)
                    .then(|| (0..list.len()).min_by_key(|&index| list[index].used))
                    .flatten()
            });
        match place {
            Some(place) => list[place] = kept,
            None => {
                // Most elements need one. Growing by doubling would waste more
                // memory than the boxes take.
                list.reserve_exact(1);
                list.push(kept);
            }
        }
    }

    /// Hides the generated nodes of the layout tree from users of the page.
    pub(super) fn settle(&self, fragments: &mut [Fragment]) {
        if self.owners.is_empty() {
            return;
        }
        for fragment in fragments {
            if fragment.generated.is_none()
                && let Some(node) = fragment.node.filter(|node| node.index() >= GENERATED)
                && let Some(&owner) = self.owners.get(&node)
            {
                fragment.node = Some(owner);
                fragment.generated = Some(node);
                match &mut fragment.kind {
                    FragmentKind::Box(paint) => paint.generated = true,
                    FragmentKind::Text(text) => text.searchable = false,
                    _ => {}
                }
            }
        }
    }
}
