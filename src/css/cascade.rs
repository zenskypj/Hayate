use crate::hash::{HashMap, HashSet};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

use super::{
    Component, Declaration, Rule, Stylesheet, Token,
    layers::{LayerId, Layers, layer_block, layer_statement},
    media::media_matches,
    nesting, parse_stylesheet, quirks,
    selectors::{
        Namespaces, Selector, Specificity, Subject, class_bit, nested_selectors,
        stylesheet_selectors,
    },
    syntax::{group, rules_from_components},
};
use crate::html::{Document, Namespace, NodeId, forms::FormState};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Viewport {
    pub width: f64,
    pub height: f64,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            width: 800.0,
            height: 600.0,
        }
    }
}

pub(crate) const USER_AGENT_CSS: &str = include_str!("../layout/default.css");

thread_local! {
    static NEXT_SHEET: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
    /// Diagnostic accumulators for `KAZE_TRACE` (single-threaded layout).
    pub(crate) static ORDERED_NANOS: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
    pub(crate) static ORDERED_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    pub(crate) static MATCH_NANOS: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
    pub(crate) static CANDIDATES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    pub(crate) static SELECTORS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[derive(Default, Debug)]
pub struct Cascade {
    quirks: bool,
    rules: Vec<StyleRule>,
    subjects: HashMap<Option<super::PseudoElement>, Subjects>,
    ancestor_classes: HashMap<NodeId, u64>,
    building_queries: Vec<super::ContainerQueries>,
    building_scope: Option<Arc<super::selectors::Scoping>>,
    building_namespaces: Option<Arc<Namespaces>>,
    pub(crate) has_container_queries: bool,
    pub(super) has_container_rules: bool,
    /// Style queries can target any ancestor, including display: contents.
    /// Keep their computed inputs separately from measured content boxes.
    pub(super) query_styles: RefCell<HashMap<NodeId, super::computed::QueryStyle>>,
    pub(crate) containers: HashMap<NodeId, QueryContainer>,
    viewport: Option<Viewport>,
    pub(super) web_font_context: Option<u64>,
    layers: [Layers; 2],
    pub(crate) has_generated_rules: bool,
    pub(crate) has_placeholder_rules: bool,
    pub(crate) has_marker_rules: bool,
    /// Whether the page itself styles the button of file inputs.
    pub(crate) has_file_button_rules: bool,
    pub(super) registrations: HashMap<String, super::Registration>,
    pub(super) keyframes: HashMap<String, Vec<(f64, Declaration)>>,
    pub(crate) animation_time: Option<f64>,
    pub(crate) transitions: Option<Rc<RefCell<super::TransitionState>>>,
    pub(crate) pending_animation: Cell<bool>,
    /// Custom-property maps shared between siblings that declare the same
    /// values on top of the same parent style. The second map is the parent,
    /// whose address in the key must not be reused.
    pub(super) custom_cache:
        RefCell<HashMap<(usize, String), [Rc<super::computed::CustomProperties>; 2]>>,
    /// Computed styles shared between elements with identical style inputs,
    /// and with the following layout of the same document.
    pub(super) style_cache: RefCell<HashMap<StyleKey, SharedStyle>>,
    pub(super) style_pass: Cell<u64>,
    /// The style being computed depends on its position among siblings.
    pub(super) unshared: Cell<bool>,
    /// Set once any style used `sibling-index()` or `sibling-count()`.
    pub(crate) positional: Cell<bool>,
    pub(crate) initial: Rc<crate::css::ComputedStyle>,
    dependencies: super::invalidation::Dependencies,
    kept: RefCell<Kept>,
    /// Identifies a shadow tree's sheet in shared host styles.
    pub(super) serial: u64,
    shadow_sheets: RefCell<Vec<(SheetInputs, Rc<Cascade>)>>,
    /// Boxes for the next layout of the same page.
    pub(crate) boxes: RefCell<crate::layout::Boxes>,
    /// Diagnostic switch that disables style sharing for comparisons.
    pub(super) share_styles: bool,
    /// Read once while building the cascade, never in the selector hot path.
    trace: bool,
}

/// The style of one element in the previous layout.
#[derive(Debug)]
pub(crate) struct StyleRecord {
    pub(crate) parent: Rc<crate::css::ComputedStyle>,
    /// Before transitions.
    pub(crate) target: Rc<crate::css::ComputedStyle>,
    /// The style used for layout. Missing while a transition ran.
    pub(crate) settled: Option<Rc<crate::css::ComputedStyle>>,
    pub(crate) pseudos: Option<Box<PseudoStyles>>,
}

#[derive(Debug, Default)]
pub(crate) struct PseudoStyles {
    /// Also the button of a file input, which has no placeholder.
    pub(crate) placeholder: Option<Rc<crate::css::ComputedStyle>>,
    pub(crate) backdrop: Option<Rc<crate::css::ComputedStyle>>,
    pub(crate) marker: Option<Rc<crate::css::ComputedStyle>>,
    pub(crate) before: Option<Rc<crate::css::ComputedStyle>>,
    pub(crate) after: Option<Rc<crate::css::ComputedStyle>>,
}

/// Styles by element, with the document they were computed for.
#[derive(Debug, Default)]
pub(crate) struct Kept {
    snapshot: super::invalidation::Snapshot,
    pub(crate) records: Vec<Option<StyleRecord>>,
    pub(crate) root_size: f64,
    /// Number of nodes that had a style.
    pub(crate) styled: usize,
}

impl Kept {
    pub(crate) fn update<'a>(
        &'a mut self,
        cascade: &Cascade,
        document: &'a Document,
        forms: &FormState,
    ) -> super::invalidation::Changes<'a> {
        self.snapshot.update(&cascade.dependencies, document, forms)
    }
}

pub(crate) struct KeptStyles {
    elements: Kept,
    styles: HashMap<StyleKey, SharedStyle>,
    shadow_sheets: Vec<(SheetInputs, Rc<Cascade>)>,
}

const HOST_RULE: usize = 1 << (usize::BITS - 1);

/// Parent style, root font size, and the matched declarations.
pub(super) type StyleKey = (usize, u64, u64, u64);

#[derive(Debug)]
pub(super) struct SharedStyle {
    pub(super) style: Rc<crate::css::ComputedStyle>,
    /// The key holds this address, so it must not be reused.
    pub(super) _parent: Rc<crate::css::ComputedStyle>,
    pub(super) pass: u64,
    /// Sampled at one animation time.
    pub(super) moving: bool,
}

// These inputs retain the active sheets in cascade order. A freshly
// parsed sheet is always a miss, even if a previous Arc reused its address.
#[derive(Debug)]
enum Source {
    Parsed(std::sync::Arc<Stylesheet>),
    Text(String),
}

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Parsed(a), Self::Parsed(b)) => std::sync::Arc::ptr_eq(a, b),
            (Self::Text(a), Self::Text(b)) => a == b,
            _ => false,
        }
    }
}

#[derive(Debug, PartialEq)]
struct SheetInputs {
    quirks: bool,
    viewport: Viewport,
    font_context: Option<u64>,
    isolated: bool,
    inline_container_units: bool,
    sheets: Vec<Source>,
}

impl SheetInputs {
    fn gather(
        document: &Document,
        viewport: Viewport,
        resources: &crate::resources::Resources,
    ) -> Self {
        Self::in_scope(document, Document::ROOT, viewport, resources)
    }

    fn in_scope(
        document: &Document,
        root: NodeId,
        viewport: Viewport,
        resources: &crate::resources::Resources,
    ) -> Self {
        let mut sheets = Vec::new();
        let mut inline_container_units = false;
        if root == Document::ROOT {
            for sheet in &resources.extension_styles {
                sheets.push(Source::Parsed(sheet.clone()));
            }
        }
        for (id, node) in document.walk(root) {
            if !inline_container_units && let Some(style) = node.attribute("style") {
                let style = style.to_ascii_lowercase();
                inline_container_units = CONTAINER_UNITS.iter().any(|unit| style.contains(unit));
            }
            if !matches!(node.name(), Some("style" | "link"))
                || node.namespace() != Some(Namespace::Html)
                || !node
                    .attribute("type")
                    .is_none_or(|value| value.is_empty() || value.eq_ignore_ascii_case("text/css"))
                || !document.stylesheet_media(id).is_none_or(|value| {
                    value.trim().is_empty() || media_matches(&group(value), viewport)
                })
            {
                continue;
            }
            match node.name() {
                Some("style") if node.attribute("disabled").is_none() => {
                    let text = document.stylesheet_text(id);
                    if let Some(source) = resources.styles.get(&id)
                        && source.inline_source.as_deref() == Some(text.as_str())
                    {
                        sheets.push(Source::Parsed(source.sheet.clone()));
                    } else {
                        sheets.push(Source::Text(text));
                    }
                }
                Some("link")
                    if node.attribute("disabled").is_none()
                        && node.attribute("rel").is_some_and(|rel| {
                            rel.split_ascii_whitespace()
                                .any(|word| word.eq_ignore_ascii_case("stylesheet"))
                        }) =>
                {
                    if let Some(source) = resources.styles.get(&id) {
                        sheets.push(Source::Parsed(source.sheet.clone()));
                    }
                }
                _ => {}
            }
        }
        let adopted = if root == Document::ROOT {
            document.adopted_style_sheets.as_slice()
        } else {
            document
                .node(root)
                .platform
                .as_ref()
                .map_or(&[][..], |s| s.sheets.as_slice())
        };
        for &node in adopted {
            let (media, disabled) = &document.constructed_stylesheets[&node];
            if !disabled
                && media.as_deref().is_none_or(|media| {
                    media.trim().is_empty() || media_matches(&group(media), viewport)
                })
            {
                let text = document.stylesheet_text(node);
                sheets.push(Source::Text(text));
            }
        }
        Self {
            viewport,
            quirks: document.quirks_mode,
            font_context: document
                .script_fonts
                .context()
                .or_else(|| resources.web_fonts.as_ref().map(|fonts| fonts.id)),
            isolated: resources.isolate_stylesheets,
            inline_container_units,
            sheets,
        }
    }

    fn build(&self) -> Cascade {
        let mut cascade = Cascade {
            viewport: Some(self.viewport),
            quirks: self.quirks,
            web_font_context: self.font_context,
            has_container_queries: self.inline_container_units,
            share_styles: std::env::var_os("KAZE_NO_STYLE_CACHE").is_none(),
            trace: std::env::var_os("KAZE_TRACE").is_some()
                || std::env::var_os("KAZE_LAYOUT_PROFILE").is_some(),
            ..Cascade::default()
        };
        for sheet in &self.sheets {
            match sheet {
                Source::Parsed(sheet) => cascade.add_sheet(sheet),
                Source::Text(text) if self.isolated => {
                    if let Ok(sheet) = super::parse_isolated_stylesheet(text) {
                        cascade.add_sheet(&sheet);
                    }
                }
                Source::Text(text) => cascade.add_css(text),
            }
        }
        cascade
    }
}

/// Cascade isolation and slot distribution are shared by rendering and
/// getComputedStyle. Only the shadow tree's own styles apply to its nodes.
/// Selectors continue to match in their original tree, before distribution.
pub(crate) struct ShadowStyles {
    pub document: Document,
    scopes: HashMap<NodeId, NodeId>,
    sheets: HashMap<NodeId, Rc<Cascade>>,
}

impl ShadowStyles {
    pub fn new(
        document: &Document,
        viewport: Viewport,
        resources: &crate::resources::Resources,
        outer: &Cascade,
    ) -> Option<Self> {
        let (flat, scopes) = document.flat_tree()?;
        let mut sheets = HashMap::default();
        let mut compiled = outer.shadow_sheets.borrow_mut();
        let mut used = HashSet::default();
        for (node, _) in flat.walk(Document::ROOT) {
            let Some(root) = document.shadow_root(node) else {
                continue;
            };
            let inputs = SheetInputs::in_scope(document, root, viewport, resources);
            let sheet =
                if let Some((_, sheet)) = compiled.iter().find(|(entry, _)| *entry == inputs) {
                    Rc::clone(sheet)
                } else {
                    let mut sheet = inputs.build();
                    sheet.add_user_agent_css(USER_AGENT_CSS);
                    sheet.serial = NEXT_SHEET.with(|next| next.replace(next.get() + 1));
                    let sheet = Rc::new(sheet);
                    if compiled.len() < 128 {
                        compiled.push((inputs, Rc::clone(&sheet)));
                    }
                    sheet
                };
            if used.insert(Rc::as_ptr(&sheet)) {
                sheet.next_style_pass();
            }
            sheets.insert(root, sheet);
        }
        compiled.retain(|(_, sheet)| used.contains(&Rc::as_ptr(sheet)));
        drop(compiled);
        Some(Self {
            document: flat,
            scopes,
            sheets,
        })
    }

    pub fn scope(&self, node: NodeId) -> Option<&Cascade> {
        self.sheets.get(self.scopes.get(&node)?).map(Rc::as_ref)
    }

    pub fn host<'a>(
        &'a self,
        document: &Document,
        node: NodeId,
        outer: &'a Cascade,
    ) -> Option<&'a Cascade> {
        if let Some(root) = document.shadow_root(node) {
            return self.sheets.get(&root).map(Rc::as_ref);
        }
        if document.node(node).attribute("part").is_some()
            && let Some(host) = document.containing_shadow_host(node)
        {
            return Some(self.scope(host).unwrap_or(outer));
        }
        // A distributed child also receives ::slotted rules from its slot's scope.
        let slot = self.document.node(node).parent?;
        if document.node(node).parent == Some(slot) {
            return None;
        }
        self.scope(slot)
    }
}

/// Reuse compiled rule indices across synchronous layout queries. Styles
/// used by one layout stay available to the next one. Previous container sizes seed the next fixed-point iteration when
/// the viewport and stylesheets match. Layout remeasures every container.
#[derive(Default)]
pub(crate) struct LayoutCascade(Option<(SheetInputs, Cascade)>);

impl LayoutCascade {
    pub(crate) fn current(&self) -> &Cascade {
        &self.0.as_ref().expect("prepared cascade").1
    }

    pub(crate) fn prepare(
        &mut self,
        document: &Document,
        viewport: Viewport,
        resources: &crate::resources::Resources,
    ) -> &mut Cascade {
        let next = SheetInputs::gather(document, viewport, resources);
        if self.0.as_ref().is_none_or(|(old, _)| *old != next) {
            let mut cascade = next.build();
            cascade.add_user_agent_css(USER_AGENT_CSS);
            self.0 = Some((next, cascade));
        }
        let cascade = &mut self.0.as_mut().unwrap().1;
        // Registered properties belong to the document, not to its sheets.
        if !document.registered_properties.is_empty() {
            cascade.style_cache.get_mut().clear();
        }
        cascade.next_style_pass();
        cascade
    }

    /// Forgets the styles kept for the next layout.
    pub(crate) fn release_styles(&mut self) {
        if let Some((_, cascade)) = &mut self.0 {
            cascade.style_cache.get_mut().clear();
            cascade.kept.take();
            cascade.shadow_sheets.get_mut().clear();
            cascade.boxes.take();
        }
    }
}

impl Cascade {
    // Valid only while layout holds the document immutably. A Cascade can
    // also be used outside layout, where we fall back to full matching.
    pub(crate) fn index_ancestors(&mut self, document: &Document) {
        self.ancestor_classes.clear();
        for (id, node) in document.walk(Document::ROOT) {
            if node.children.is_empty() {
                continue;
            }
            let mut bits = node
                .parent
                .and_then(|parent| self.ancestor_classes.get(&parent))
                .copied()
                .unwrap_or(0);
            if let Some(classes) = node.attribute("class") {
                for class in classes.split_ascii_whitespace() {
                    bits |= class_bit(class);
                }
            }
            self.ancestor_classes.insert(id, bits);
        }
    }

    /// Styles by element cannot carry over when they depend on measured
    /// containers or on slot distribution.
    pub(crate) fn keeps_styles(&self, distributed: bool) -> bool {
        self.share_styles
            && !distributed
            && !self.has_container_queries
            && !self.has_container_rules
    }

    pub(crate) fn take_kept(&self) -> Kept {
        self.kept.take()
    }

    pub(crate) fn keep(&self, kept: Kept) {
        self.kept.replace(kept);
    }

    /// Whether a style must be computed again although its inputs match.
    pub(crate) fn volatile(&self, style: &crate::css::ComputedStyle) -> bool {
        style.animated_by(&self.keyframes)
    }

    /// Hides everything earlier layouts left, for `KAZE_LAYOUT_VERIFY`.
    pub(crate) fn set_aside_styles(&self) -> KeptStyles {
        self.custom_cache.borrow_mut().clear();
        KeptStyles {
            elements: self.kept.take(),
            styles: self.style_cache.take(),
            shadow_sheets: self.shadow_sheets.take(),
        }
    }

    pub(crate) fn restore_styles(&self, kept: KeptStyles) {
        self.custom_cache.borrow_mut().clear();
        self.kept.replace(kept.elements);
        self.style_cache.replace(kept.styles);
        self.shadow_sheets.replace(kept.shadow_sheets);
    }

    fn next_style_pass(&self) {
        let pass = self.style_pass.get();
        self.style_cache
            .borrow_mut()
            .retain(|_, entry| entry.pass == pass && !entry.moving);
        self.style_pass.set(pass + 1);
        self.custom_cache.borrow_mut().clear();
        self.query_styles.borrow_mut().clear();
    }

    /// The paint tree owns all values it needs. Retain rule indices, shared
    /// styles and container sizes, but release other per-pass values before
    /// scripts resume.
    pub(crate) fn finish_paint(&mut self) {
        self.custom_cache.get_mut().clear();
        self.query_styles.get_mut().clear();
    }

    pub(crate) fn clear_ancestors(&mut self) {
        self.ancestor_classes.clear();
    }

    /// Drops shared computed styles. Container query units depend on sizes
    /// measured in the previous layout pass, so their styles must be rebuilt.
    pub(crate) fn clear_style_cache(&mut self) {
        self.style_cache.borrow_mut().clear();
        self.query_styles.borrow_mut().clear();
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct QueryContainer {
    pub(crate) size: Viewport,
    pub(crate) kind: super::ContainerType,
    pub(crate) vertical: bool,
}

const CONTAINER_UNITS: &[&str] = &["cqw", "cqh", "cqi", "cqb", "cqmin", "cqmax"];

fn uses_container_units(values: &[Component]) -> bool {
    values.iter().any(|value| match value {
        Component::Token(Token::Dimension(_, unit)) => CONTAINER_UNITS
            .iter()
            .any(|name| unit.eq_ignore_ascii_case(name)),
        Component::Function {
            arguments: values, ..
        }
        | Component::Block { values, .. } => uses_container_units(values),
        _ => false,
    })
}

impl Cascade {
    pub(super) fn container_units(
        &self,
        document: &Document,
        node: NodeId,
        viewport: Viewport,
        pseudo: bool,
        vertical: bool,
    ) -> Option<[f64; 4]> {
        if self.containers.is_empty() {
            return vertical.then_some([
                viewport.width,
                viewport.height,
                viewport.height,
                viewport.width,
            ]);
        }
        let mut physical = [None, None];
        for ancestor in pseudo
            .then_some(node)
            .into_iter()
            .chain(crate::html::forms::ancestors(document, node))
        {
            let Some(container) = self.containers.get(&ancestor) else {
                continue;
            };
            let both = container.kind == super::ContainerType::Size;
            if both || !container.vertical {
                physical[0].get_or_insert(container.size.width);
            }
            if both || container.vertical {
                physical[1].get_or_insert(container.size.height);
            }
            if physical.iter().all(Option::is_some) {
                break;
            }
        }
        let width = physical[0].unwrap_or(viewport.width);
        let height = physical[1].unwrap_or(viewport.height);
        Some(if vertical {
            [width, height, height, width]
        } else {
            [width, height, width, height]
        })
    }
}

/// Index individual selectors, not whole rules: a hit on one selector in a
/// large comma-separated list must not make us test every other selector.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct SelectorIndex {
    rule: usize,
    selector: usize,
    required: u64,
}

#[derive(Default, Debug)]
struct Subjects {
    ids: HashMap<String, Vec<SelectorIndex>>,
    classes: HashMap<String, Vec<SelectorIndex>>,
    tags: HashMap<String, Vec<SelectorIndex>>,
    attributes: HashMap<String, Vec<SelectorIndex>>,
    other: Vec<SelectorIndex>,
}

impl Subjects {
    fn add(&mut self, selector: &Selector, rule: usize, ordinal: usize) {
        let index = SelectorIndex {
            rule,
            selector: ordinal,
            required: selector.required_ancestor_classes(),
        };
        let (keys, key) = match selector.subject() {
            Some(Subject::Id(key)) => (&mut self.ids, key),
            Some(Subject::Class(key)) => (&mut self.classes, key),
            Some(Subject::Tag(key)) => (&mut self.tags, key),
            Some(Subject::Attribute(key)) => (&mut self.attributes, key),
            None => {
                self.other.push(index);
                return;
            }
        };
        // Matching still checks the original casing, including quirks-mode exceptions.
        keys.entry(key.to_ascii_lowercase())
            .or_default()
            .push(index);
    }

    fn for_node(&self, node: &crate::html::Node, ancestors: u64) -> Vec<SelectorIndex> {
        let Some(tag) = node.name() else {
            return Vec::new();
        };
        fn lookup<'a>(
            index: &'a HashMap<String, Vec<SelectorIndex>>,
            key: &str,
        ) -> Option<&'a Vec<SelectorIndex>> {
            if key.bytes().any(|byte| byte.is_ascii_uppercase()) {
                index.get(&key.to_ascii_lowercase())
            } else {
                index.get(key)
            }
        }
        let mut rules = self.other.clone();
        if let Some(matches) = lookup(&self.tags, tag) {
            rules.extend(matches);
        }
        if let Some(matches) = node.attribute("id").and_then(|id| lookup(&self.ids, id)) {
            rules.extend(matches);
        }
        for class in node
            .attribute("class")
            .unwrap_or_default()
            .split_ascii_whitespace()
        {
            if let Some(matches) = lookup(&self.classes, class) {
                rules.extend(matches);
            }
        }
        if !self.attributes.is_empty()
            && let crate::html::NodeKind::Element { attributes, .. } = &node.kind
        {
            for attribute in attributes {
                if let Some(matches) = lookup(&self.attributes, attribute.local_name()) {
                    rules.extend(matches);
                }
            }
        }
        rules.retain(|index| index.required & !ancestors == 0);
        rules.sort_unstable();
        rules.dedup();
        rules
    }
}

#[derive(Clone, Copy, Debug)]
enum Origin {
    UserAgent,
    Author,
}

fn is_group(name: &str) -> bool {
    ["layer", "media", "supports", "container", "scope"]
        .iter()
        .any(|group| name.eq_ignore_ascii_case(group))
}

#[derive(Debug)]
struct StyleRule {
    queries: Vec<super::ContainerQueries>,
    origin: Origin,
    layer: LayerId,
    selectors: Arc<[Selector]>,
    declarations: Vec<Declaration>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Priority<'a> {
    important: bool,
    origin: u8,
    author_rule: bool,
    inline: bool,
    layer: &'a [u32],
    specificity: Specificity,
    /// The closest `@scope` root wins a tie.
    near: std::cmp::Reverse<u32>,
}

impl<'a> Priority<'a> {
    fn new(
        declaration: &Declaration,
        origin: Origin,
        inline: bool,
        layer: &'a [u32],
        specificity: Specificity,
    ) -> Self {
        let important = declaration.important;
        Self {
            important,
            origin: u8::from(matches!(origin, Origin::Author) != important),
            author_rule: true,
            inline,
            layer,
            specificity,
            near: std::cmp::Reverse(u32::MAX),
        }
    }
}

pub(super) struct Entry<'a> {
    /// Rule declarations are borrowed; inline styles and presentational hints
    /// own their declaration.
    pub declaration: std::borrow::Cow<'a, Declaration>,
    origin: Origin,
    normal_layer: &'a [u32],
    pub inline: bool,
    /// Index of the style rule this declaration came from, when it came from
    /// one; used to identify identical style inputs.
    pub rule: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Rollback {
    pub before: usize,
    pub without_inline: bool,
}

impl Entry<'_> {
    fn normal_level(&self) -> (u8, bool, &[u32]) {
        (self.origin as u8, self.inline, self.normal_layer)
    }

    pub fn rollback(&self, entries: &[Entry<'_>], value: &[Component]) -> Option<Rollback> {
        let mut words = value
            .iter()
            .filter(|part| !matches!(part, Component::Token(Token::Whitespace)));
        let (Some(Component::Token(Token::Ident(word))), None) = (words.next(), words.next())
        else {
            return None;
        };
        if word.eq_ignore_ascii_case("revert") {
            let before = entries.partition_point(|entry| {
                !entry.declaration.important && (entry.origin as u8) < self.origin as u8
            });
            return Some(Rollback {
                before,
                without_inline: false,
            });
        }
        if !word.eq_ignore_ascii_case("revert-layer") {
            return None;
        }
        if self.inline && self.declaration.important {
            let before = entries.partition_point(|entry| {
                !entry.declaration.important
                    || (matches!(entry.origin, Origin::Author) && !entry.inline)
            });
            return Some(Rollback {
                before,
                without_inline: true,
            });
        }
        // Important declarations also roll back the intervening levels up to the normal layer.
        let before = entries.partition_point(|entry| {
            !entry.declaration.important && entry.normal_level() < self.normal_level()
        });
        Some(Rollback {
            before,
            without_inline: false,
        })
    }
}

impl Cascade {
    pub fn from_document(document: &Document) -> Self {
        Self::for_viewport(document, Viewport::default())
    }

    pub fn for_viewport(document: &Document, viewport: Viewport) -> Self {
        Self::for_viewport_with_styles(document, viewport, &crate::resources::Resources::default())
    }

    pub(crate) fn for_viewport_with_styles(
        document: &Document,
        viewport: Viewport,
        resources: &crate::resources::Resources,
    ) -> Self {
        SheetInputs::gather(document, viewport, resources).build()
    }

    pub fn add_user_agent_css(&mut self, source: &str) {
        self.collect_sheet(&parse_stylesheet(source), Origin::UserAgent, LayerId::ROOT);
    }

    pub fn add_css(&mut self, source: &str) {
        self.add_sheet(&parse_stylesheet(source));
    }

    pub fn add_sheet(&mut self, sheet: &Stylesheet) {
        self.collect_sheet(sheet, Origin::Author, LayerId::ROOT);
    }

    fn collect_sheet(&mut self, sheet: &Stylesheet, origin: Origin, parent: LayerId) {
        let previous = std::mem::replace(
            &mut self.building_namespaces,
            Namespaces::for_sheet(&sheet.rules),
        );
        self.collect(sheet, origin, parent);
        self.building_namespaces = previous;
    }

    fn collect(&mut self, sheet: &Stylesheet, origin: Origin, parent: LayerId) {
        for rule in &sheet.rules {
            match rule {
                Rule::Imported {
                    layer,
                    media,
                    sheet,
                } if media.is_empty()
                    || self
                        .viewport
                        .is_some_and(|viewport| media_matches(media, viewport)) =>
                {
                    let layer = match layer {
                        Some(name) => self.layers[origin as usize].declare(parent, name),
                        None => Some(parent),
                    };
                    if let Some(layer) = layer {
                        self.collect_sheet(sheet, origin, layer);
                    }
                }
                Rule::Qualified { prelude, block } => {
                    let selectors = match &self.building_scope {
                        Some(scope) => {
                            scope.selectors(prelude, self.building_namespaces.as_deref())
                        }
                        None => stylesheet_selectors(prelude, self.building_namespaces.as_deref()),
                    };
                    if let Some(selectors) = selectors {
                        self.collect_style_block(block, origin, parent, &selectors.into(), 0);
                    }
                }
                Rule::At {
                    name,
                    prelude,
                    block: None,
                } if name.eq_ignore_ascii_case("layer") => {
                    if let Some(names) = layer_statement(prelude) {
                        for name in names {
                            self.layers[origin as usize].named(parent, &name);
                        }
                    }
                }
                Rule::At {
                    name,
                    prelude,
                    block: Some(block),
                } if name.eq_ignore_ascii_case("property") => {
                    if let Some(entry) = super::Registration::from_rule(prelude, block) {
                        self.registrations.insert(entry.name.clone(), entry);
                        self.custom_cache.get_mut().clear();
                        self.style_cache.get_mut().clear();
                    }
                }
                Rule::At {
                    name,
                    prelude,
                    block: Some(block),
                } if name.eq_ignore_ascii_case("keyframes") => {
                    if let Some(Component::Token(Token::Ident(name) | Token::String(name))) =
                        prelude
                            .iter()
                            .find(|token| !matches!(token, Component::Token(Token::Whitespace)))
                    {
                        let mut frames = Vec::new();
                        for rule in rules_from_components(block.clone()).rules {
                            let Rule::Qualified { prelude, block } = rule else {
                                continue;
                            };
                            let declarations = quirks::declarations(
                                &block,
                                self.quirks && matches!(origin, Origin::Author),
                            );
                            for part in
                                prelude.split(|part| matches!(part, Component::Token(Token::Comma)))
                            {
                                let mut selector = part.iter().filter(|part| {
                                    !matches!(part, Component::Token(Token::Whitespace))
                                });
                                let offset = match (selector.next(), selector.next()) {
                                    (Some(Component::Token(Token::Ident(word))), None)
                                        if word.eq_ignore_ascii_case("from") =>
                                    {
                                        0.0
                                    }
                                    (Some(Component::Token(Token::Ident(word))), None)
                                        if word.eq_ignore_ascii_case("to") =>
                                    {
                                        1.0
                                    }
                                    (Some(Component::Token(Token::Percentage(number))), None)
                                        if (0.0..=100.0).contains(&number.value) =>
                                    {
                                        number.value * 0.01
                                    }
                                    _ => continue,
                                };
                                frames.extend(
                                    declarations
                                        .iter()
                                        .filter(|value| !value.important)
                                        .map(|value| (offset, value.clone())),
                                );
                            }
                        }
                        frames.sort_by(|a, b| a.0.total_cmp(&b.0));
                        self.keyframes.insert(name.clone(), frames);
                    }
                }
                Rule::At {
                    name,
                    prelude,
                    block: Some(block),
                } if is_group(name) => {
                    self.collect_group(name, prelude, block, origin, parent, None);
                }
                Rule::At { name, .. }
                    if ![
                        "media",
                        "supports",
                        "container",
                        "scope",
                        "layer",
                        "keyframes",
                        "font-face",
                        "font-palette-values",
                        "import",
                        "charset",
                        "namespace",
                    ]
                    .iter()
                    .any(|known| name.eq_ignore_ascii_case(known)) =>
                {
                    crate::diagnostics::record("css-at-rule", name);
                }
                _ => {}
            }
        }
    }

    fn collect_style_block(
        &mut self,
        block: &[Component],
        origin: Origin,
        parent: LayerId,
        selectors: &Arc<[Selector]>,
        depth: u8,
    ) {
        for item in nesting::Items(block) {
            match item {
                nesting::Item::Declarations(values) => {
                    let declarations = quirks::declarations(
                        values,
                        self.quirks && matches!(origin, Origin::Author),
                    );
                    if declarations.is_empty() {
                        continue;
                    }
                    for (ordinal, selector) in selectors.iter().enumerate() {
                        self.subjects.entry(selector.pseudo).or_default().add(
                            selector,
                            self.rules.len(),
                            ordinal,
                        );
                        selector.dependencies(&mut self.dependencies);
                        match selector.pseudo {
                            Some(super::PseudoElement::Placeholder) => {
                                self.has_placeholder_rules = true
                            }
                            Some(super::PseudoElement::Marker) => self.has_marker_rules = true,
                            Some(super::PseudoElement::Backdrop) => {}
                            Some(super::PseudoElement::FileSelectorButton) => {
                                self.has_file_button_rules |= matches!(origin, Origin::Author);
                            }
                            Some(_) => self.has_generated_rules = true,
                            None => {}
                        }
                    }
                    self.has_container_queries |= declarations
                        .iter()
                        .any(|item| uses_container_units(&item.value));
                    self.rules.push(StyleRule {
                        queries: self.building_queries.clone(),
                        origin,
                        layer: parent,
                        selectors: Arc::clone(selectors),
                        declarations,
                    });
                }
                nesting::Item::Nested {
                    name: None,
                    prelude,
                    block,
                } if depth < 32 => {
                    if let Some(nested) =
                        nested_selectors(prelude, selectors, self.building_namespaces.as_deref())
                    {
                        self.collect_style_block(block, origin, parent, &nested.into(), depth + 1);
                    }
                }
                nesting::Item::Nested {
                    name: Some(name),
                    prelude,
                    block,
                } if depth < 32 && is_group(name) => {
                    self.collect_group(
                        name,
                        prelude,
                        block,
                        origin,
                        parent,
                        Some((selectors, depth + 1)),
                    );
                }
                _ => {}
            }
        }
    }

    fn collect_group(
        &mut self,
        name: &str,
        prelude: &[Component],
        block: &[Component],
        origin: Origin,
        parent: LayerId,
        style: Option<(&Arc<[Selector]>, u8)>,
    ) {
        let collect = |cascade: &mut Self, layer| {
            if let Some((selectors, depth)) = style {
                cascade.collect_style_block(block, origin, layer, selectors, depth);
            } else {
                cascade.collect(&rules_from_components(block.to_vec()), origin, layer);
            }
        };
        if name.eq_ignore_ascii_case("layer") {
            if let Some(name) = layer_block(prelude)
                && let Some(layer) = self.layers[origin as usize].declare(parent, &name)
            {
                collect(self, layer);
            }
        } else if name.eq_ignore_ascii_case("scope") {
            let parent_rule = style.map(|(selectors, _)| selectors);
            if let Some(scope) = super::selectors::Scoping::parse(
                prelude,
                self.building_scope.as_ref(),
                parent_rule,
                self.building_namespaces.as_deref(),
            ) {
                let outer = self.building_scope.replace(scope);
                self.collect(&rules_from_components(block.to_vec()), origin, parent);
                self.building_scope = outer;
            }
        } else if name.eq_ignore_ascii_case("container") {
            if let Some(queries) = super::ContainerQueries::parse(prelude) {
                self.has_container_rules = true;
                self.has_container_queries |= queries.needs_size() || uses_container_units(prelude);
                self.building_queries.push(queries);
                collect(self, parent);
                self.building_queries.pop();
            }
        } else if (name.eq_ignore_ascii_case("media")
            && self
                .viewport
                .is_some_and(|viewport| media_matches(prelude, viewport)))
            || (name.eq_ignore_ascii_case("supports")
                && super::supports::matches(prelude, self.quirks))
        {
            collect(self, parent);
        }
    }

    pub(super) fn ordered(
        &self,
        document: &Document,
        node: NodeId,
        forms: Option<&FormState>,
    ) -> Vec<Entry<'_>> {
        self.ordered_for(document, node, forms, None)
    }

    pub(super) fn ordered_for(
        &self,
        document: &Document,
        node: NodeId,
        forms: Option<&FormState>,
        pseudo: Option<super::PseudoElement>,
    ) -> Vec<Entry<'_>> {
        self.ordered_in_scope(document, node, forms, pseudo, false)
    }

    pub(super) fn with_host_rules<'a>(
        &'a self,
        host: &'a Cascade,
        document: &Document,
        node: NodeId,
        forms: Option<&FormState>,
    ) -> Vec<Entry<'a>> {
        let mut entries = self.ordered(document, node, forms);
        let pseudo = if document.shadow_root(node).is_some() {
            None
        } else if document.node(node).attribute("part").is_some()
            && document.containing_shadow_host(node).is_some()
        {
            Some(super::PseudoElement::Part)
        } else {
            Some(super::PseudoElement::Slotted)
        };
        let mut shadow = host.ordered_in_scope(document, node, forms, pseudo, true);
        // Both sheets number their rules from zero. Shared styles need to
        // tell them apart.
        for entry in &mut shadow {
            entry.rule = entry.rule.map(|rule| rule | HOST_RULE);
        }
        if pseudo == Some(super::PseudoElement::Part) {
            let split = entries.partition_point(|entry| !entry.declaration.important);
            entries.splice(split..split, shadow);
            return entries;
        }
        // Encapsulation order reverses for important declarations.
        let normal = shadow.partition_point(|entry| !entry.declaration.important);
        let after_ua = entries.partition_point(|entry| {
            matches!(entry.origin, Origin::UserAgent) && !entry.declaration.important
        });
        entries.splice(after_ua..after_ua, shadow.drain(..normal));
        let before_ua_important = entries.partition_point(|entry| {
            !matches!(entry.origin, Origin::UserAgent) || !entry.declaration.important
        });
        entries.splice(before_ua_important..before_ua_important, shadow);
        entries
    }

    fn ordered_in_scope(
        &self,
        document: &Document,
        node: NodeId,
        forms: Option<&FormState>,
        pseudo: Option<super::PseudoElement>,
        host: bool,
    ) -> Vec<Entry<'_>> {
        let started = self.trace.then(std::time::Instant::now);
        if self.trace {
            ORDERED_CALLS.with(|calls| calls.set(calls.get() + 1));
        }
        let mut candidates = Vec::new();
        let element = document.node(node);
        let svg_viewport =
            element.namespace() == Some(Namespace::Svg) && element.name() == Some("svg");
        if !host
            && pseudo.is_none()
            && (element.namespace() == Some(Namespace::Html) || svg_viewport)
        {
            let mut hint = |name: &str, value: &str| {
                if let Some(declaration) = super::parse_inline_declaration(name, value.trim()) {
                    let mut priority = Priority::new(
                        &declaration,
                        Origin::Author,
                        false,
                        &[],
                        Specificity::default(),
                    );
                    priority.author_rule = false;
                    candidates.push((
                        priority,
                        Entry {
                            declaration: std::borrow::Cow::Owned(declaration),
                            origin: Origin::Author,
                            normal_layer: &[],
                            inline: false,
                            rule: None,
                        },
                    ));
                }
            };
            if svg_viewport {
                for name in ["width", "height"] {
                    if let Some(value) = element.attribute(name).map(str::trim) {
                        if let Ok(number) = value.parse::<f64>() {
                            if number.is_finite() && number >= 0.0 {
                                hint(name, &format!("{number}px"));
                            }
                        } else {
                            hint(name, value);
                        }
                    }
                }
            }
            if let Some(rtl) = super::selectors::own_direction(document, node, forms) {
                hint("direction", if rtl { "rtl" } else { "ltr" });
            }
            if !svg_viewport {
                super::hints::collect(document, node, self.viewport.unwrap_or_default(), &mut hint);
            }
        }
        let match_started = self.trace.then(std::time::Instant::now);
        let matching_subjects = self
            .subjects
            .get(&pseudo)
            .map_or_else(Vec::new, |subjects| {
                let ancestors = element
                    .parent
                    .and_then(|id| self.ancestor_classes.get(&id))
                    .copied()
                    .unwrap_or(u64::MAX);
                subjects.for_node(element, ancestors)
            });
        // Sorted rule indices preserve stylesheet order. Grouping also makes
        // one rule contribute its declarations only once, with the highest
        // specificity among its matching selectors (Selectors 4, specificity).
        for subjects in matching_subjects.chunk_by(|a, b| a.rule == b.rule) {
            let index = subjects[0].rule;
            let rule = &self.rules[index];
            if self.trace {
                CANDIDATES.with(|value| value.set(value.get() + 1));
            }
            if !rule
                .queries
                .iter()
                .all(|query| query.matches(self, document, node, pseudo.is_some()))
            {
                continue;
            }
            let selectors = subjects
                .iter()
                .map(|subject| &rule.selectors[subject.selector]);
            if let Some((specificity, near)) = selectors
                .filter(|selector| {
                    if self.trace {
                        SELECTORS.with(|value| value.set(value.get() + 1));
                    }
                    if host && pseudo.is_none() {
                        selector.matches_shadow_host(document, node, forms)
                    } else {
                        selector.matches_target(document, node, forms, pseudo)
                    }
                })
                .map(|selector| {
                    let near = selector.scope_distance(document, node, forms);
                    (selector.specificity, std::cmp::Reverse(near))
                })
                .max()
            {
                candidates.extend(rule.declarations.iter().map(|declaration| {
                    (
                        Priority {
                            near,
                            ..Priority::new(
                                declaration,
                                rule.origin,
                                false,
                                self.layers[rule.origin as usize]
                                    .priority(rule.layer, declaration.important),
                                specificity,
                            )
                        },
                        Entry {
                            declaration: std::borrow::Cow::Borrowed(declaration),
                            origin: rule.origin,
                            normal_layer: self.layers[rule.origin as usize]
                                .priority(rule.layer, false),
                            inline: false,
                            rule: Some(index),
                        },
                    )
                }));
            }
        }
        if let Some(match_started) = match_started {
            MATCH_NANOS
                .with(|nanos| nanos.set(nanos.get() + match_started.elapsed().as_secs_f64() * 1e3));
        }
        if !host
            && pseudo.is_none()
            && let Some(inline) = document.node(node).attribute("style")
        {
            let declarations = document
                .inline_styles
                .get(&node)
                .map(|parsed| parsed.to_vec())
                .unwrap_or_else(|| quirks::declarations(&group(inline), document.quirks_mode));
            candidates.extend(declarations.into_iter().map(|declaration| {
                (
                    Priority::new(
                        &declaration,
                        Origin::Author,
                        true,
                        &[],
                        Specificity::default(),
                    ),
                    Entry {
                        declaration: std::borrow::Cow::Owned(declaration),
                        origin: Origin::Author,
                        normal_layer: &[],
                        inline: true,
                        rule: None,
                    },
                )
            }));
        }
        candidates.sort_by_key(|(priority, _)| *priority);
        if let Some(started) = started {
            ORDERED_NANOS
                .with(|nanos| nanos.set(nanos.get() + started.elapsed().as_secs_f64() * 1e3));
        }
        candidates
            .into_iter()
            .map(|(_, declaration)| declaration)
            .collect()
    }

    pub fn declarations(&self, document: &Document, node: NodeId) -> HashMap<String, Declaration> {
        self.ordered(document, node, None)
            .into_iter()
            .map(|entry| {
                let name = entry.declaration.name.clone();
                (name, entry.declaration.into_owned())
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ancestor_filter_preserves_sibling_and_conditional_selectors() {
        for doctype in ["", "<!doctype html>"] {
            let document = crate::html::parse(&format!(
                "{doctype}<style>
                    .outer .container > .row {{ color: red }}
                    .outer > .peer + .container .row {{ width: 10px }}
                    .peer ~ .container > .row {{ height: 11px }}
                    .missing .row, .container .row {{ top: 2px }}
                    :is(.missing, .container) > .row {{ left: 3px }}
                    :not(.missing) > .row {{ right: 4px }}
                    .OUTER .row {{ bottom: 5px }}
                    .missing .row {{ padding: 0 }}
                    .container > .row::before {{ content: 'ok' }}
                 </style><section class='outer'><i class=peer></i>
                 <div class='first\tcontainer\u{000c}last'><p id=target class=row></p></div></section>"
            ));
            let mut cascade = Cascade::from_document(&document);
            let node = document.element_by_id("target").unwrap();
            let expected = cascade.declarations(&document, node);
            cascade.index_ancestors(&document);
            let actual = cascade.declarations(&document, node);
            assert_eq!(actual, expected);
            assert!(actual.contains_key("width") && actual.contains_key("height"));
            assert_eq!(actual.contains_key("bottom"), doctype.is_empty());
            assert!(!actual.contains_key("padding"));
            assert_eq!(
                cascade
                    .ordered_for(
                        &document,
                        node,
                        None,
                        Some(super::super::PseudoElement::Before)
                    )
                    .len(),
                1
            );
        }
    }

    #[test]
    fn grouped_selector_work_scales_with_candidates_not_the_entire_list() {
        let selectors = (0..2048)
            .map(|index| format!(".item{index}"))
            .collect::<Vec<_>>()
            .join(",");
        let document = crate::html::parse(&format!(
            "<!doctype html><style>{selectors} {{ color: green }}</style>\
             <p id=target class='item1000 item1000'></p>"
        ));
        let mut cascade = Cascade::from_document(&document);
        cascade.trace = true;
        let node = document.element_by_id("target").unwrap();
        SELECTORS.with(|value| value.set(0));
        let declarations = cascade.declarations(&document, node);
        assert_eq!(declarations.len(), 1);
        assert_eq!(SELECTORS.with(Cell::get), 1);
    }

    #[test]
    fn grouped_pseudo_selectors_do_not_leak_between_targets() {
        let document = crate::html::parse(
            "<!doctype html><style>\
             #target::before, p { color: green }\
             .row { color: red }\
             #target, p::after { background-color: blue }\
             </style><p id=target class=row></p>",
        );
        let cascade = Cascade::from_document(&document);
        let node = document.element_by_id("target").unwrap();
        let before = cascade.ordered_for(
            &document,
            node,
            None,
            Some(super::super::PseudoElement::Before),
        );
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].declaration.name, "color");
        let after = cascade.ordered_for(
            &document,
            node,
            None,
            Some(super::super::PseudoElement::After),
        );
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].declaration.name, "background-color");
        let normal = cascade.declarations(&document, node);
        assert_eq!(
            normal["color"].value,
            vec![Component::Token(Token::Ident("red".into()))]
        );
        assert_eq!(
            normal["background-color"].value,
            vec![Component::Token(Token::Ident("blue".into()))]
        );
    }
}
