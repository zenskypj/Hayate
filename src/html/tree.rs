mod cursors;
mod custom_elements;
mod doctype;
mod mutations;
mod nodes;
pub(crate) use nodes::Nodes;
mod observers;
mod queries;
pub(crate) use cursors::LiveCursor;
pub(crate) use custom_elements::CustomElementMutation;
pub(crate) use mutations::{InsertPosition, TreeError};
pub(crate) use observers::{Mutation, MutationRecord, ObserverKey, ObserverOptions};

use crate::hash::HashMap;
use std::{
    cell::RefCell,
    num::NonZeroU32,
    sync::{Arc, Mutex, Weak},
};

use super::{Attribute, AttributeNamespace, Tag, TextMode, Token, Tokenizer, forms};

#[derive(
    Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "u32", into = "u32")]
pub struct NodeId(NonZeroU32);

impl NodeId {
    pub(crate) fn from_index(index: usize) -> Self {
        u32::try_from(index)
            .ok()
            .and_then(|index| Self::try_from(index).ok())
            .expect("document node index exceeds the supported range")
    }

    pub(crate) fn index(self) -> usize {
        u32::from(self) as usize
    }
}

impl TryFrom<u32> for NodeId {
    type Error = &'static str;

    fn try_from(index: u32) -> Result<Self, Self::Error> {
        index
            .checked_add(1)
            .and_then(NonZeroU32::new)
            .map(Self)
            .ok_or("document node index exceeds the supported range")
    }
}

impl From<NodeId> for u32 {
    fn from(id: NodeId) -> Self {
        id.0.get() - 1
    }
}

impl std::fmt::Debug for NodeId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("NodeId")
            .field(&self.index())
            .finish()
    }
}

#[test]
fn node_ids_keep_zero_based_serialization() {
    assert_eq!(serde_json::to_string(&Document::ROOT).unwrap(), "0");
    let index = u32::MAX - 1;
    let id = serde_json::from_str::<NodeId>(&index.to_string()).unwrap();
    assert_eq!(id.index(), index as usize);
    assert_eq!(serde_json::to_string(&id).unwrap(), index.to_string());
    assert!(serde_json::from_str::<NodeId>(&u32::MAX.to_string()).is_err());
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Namespace {
    Html,
    Svg,
    MathMl,
    Other,
}

impl Namespace {
    pub(crate) fn from_uri(uri: &str) -> Self {
        match uri {
            "http://www.w3.org/1999/xhtml" => Self::Html,
            "http://www.w3.org/2000/svg" => Self::Svg,
            "http://www.w3.org/1998/Math/MathML" => Self::MathMl,
            _ => Self::Other,
        }
    }

    pub(crate) fn uri(self) -> Option<&'static str> {
        match self {
            Self::Html => Some("http://www.w3.org/1999/xhtml"),
            Self::Svg => Some("http://www.w3.org/2000/svg"),
            Self::MathMl => Some("http://www.w3.org/1998/Math/MathML"),
            Self::Other => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct NamespaceInfo {
    uri: Option<Box<str>>,
    prefix: Option<Box<str>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Document,
    Fragment,
    Doctype {
        name: String,
        public_id: Option<String>,
        system_id: Option<String>,
    },
    Element {
        namespace: Namespace,
        name: String,
        attributes: Vec<Attribute>,
    },
    Text(String),
    Comment(String),
    ProcessingInstruction {
        target: String,
        data: String,
    },
}

#[derive(Clone, Debug)]
pub struct Node {
    pub(crate) platform: Option<Box<ElementState>>,
    pub kind: NodeKind,
    pub parent: Option<NodeId>,
    owner: NodeId,
    pub children: Vec<NodeId>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ElementState {
    pub popover: bool,
    pub fullscreen: bool,
    pub states: Vec<String>,
    pub sheets: Vec<NodeId>,
    pub form_associated: bool,
    pub submitted: bool,
    pub form_value: Option<String>,
    pub validity: Vec<String>,
    pub message: String,
}

impl Document {
    pub(crate) fn update_element_state(
        &mut self,
        node: NodeId,
        edit: impl FnOnce(&mut ElementState),
    ) {
        let mut next = self
            .node(node)
            .platform
            .as_deref()
            .cloned()
            .unwrap_or_default();
        edit(&mut next);
        let next = (next != ElementState::default()).then(|| Box::new(next));
        if self.node(node).platform != next {
            self.nodes[node.index()].platform = next;
            self.revision += 1;
        }
    }
}

impl Node {
    pub fn name(&self) -> Option<&str> {
        match &self.kind {
            NodeKind::Element { name, .. } => Some(name),
            _ => None,
        }
    }

    /// Reflected HTML attributes such as src, open and style are in the
    /// null namespace. Explicitly qualified SVG/XML names remain addressable.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        let NodeKind::Element { attributes, .. } = &self.kind else {
            return None;
        };
        attributes
            .iter()
            .find(|a| a.name == name && (a.namespace.is_none() || name.contains(':')))
            .map(|attr| attr.value.as_str())
    }

    /// The DOM's getAttribute and setAttribute use the first matching
    /// qualified name, even if it has a namespace and no prefix.
    pub(crate) fn qualified_attribute(&self, name: &str) -> Option<&Attribute> {
        let NodeKind::Element { attributes, .. } = &self.kind else {
            return None;
        };
        attributes.iter().find(|attr| attr.name == name)
    }

    pub(crate) fn attribute_ns(
        &self,
        namespace: Option<&AttributeNamespace>,
        local_name: &str,
    ) -> Option<&str> {
        let NodeKind::Element { attributes, .. } = &self.kind else {
            return None;
        };
        attributes
            .iter()
            .find(|attr| attr.namespace.as_ref() == namespace && attr.local_name() == local_name)
            .map(|attr| attr.value.as_str())
    }

    pub fn namespace(&self) -> Option<Namespace> {
        match self.kind {
            NodeKind::Element { namespace, .. } => Some(namespace),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct CssomSheet {
    /// CSSOM edits affect the sheet, leaving its owner's attribute intact.
    pub media: Option<String>,
    pub source: String,
    pub rules: Vec<CssomRule>,
    pub namespaces: Option<Arc<crate::css::cssom::Namespaces>>,
}

#[derive(Clone, Debug)]
pub(crate) struct CssomRule {
    pub text: String,
}

#[derive(Debug, Default)]
struct SiblingPositions {
    revision: u64,
    parents: HashMap<NodeId, HashMap<NodeId, [usize; 4]>>,
    offsets: HashMap<NodeId, HashMap<NodeId, usize>>,
}

type AttributeKey = (NodeId, Option<AttributeNamespace>, String);
#[derive(Debug)]
pub(crate) struct AttributeState {
    pub document: NodeId,
    pub owner: Option<NodeId>,
    pub value: String,
    pub script_wrapper: Option<usize>,
}

pub(crate) type AttributeHandle = Arc<Mutex<AttributeState>>;

fn attribute_key(node: NodeId, attribute: &Attribute) -> AttributeKey {
    (
        node,
        attribute.namespace.clone(),
        attribute.local_name().to_owned(),
    )
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct MediaState {
    pub time: f64,
    pub duration: f64,
    pub volume: f64,
    pub rate: f64,
    pub muted: bool,
    pub playing: bool,
    pub ended: bool,
    pub seeking: bool,
    pub ready: bool,
    pub failed: bool,
    pub captions: bool,
    pub caption_index: usize,
}

impl Document {
    pub(crate) fn media_tracks(
        &self,
        node: NodeId,
    ) -> &[Arc<crate::browser::media_captions::Track>] {
        self.media_track
            .as_ref()
            .filter(|(id, _)| *id == node)
            .map_or(&[], |(_, tracks)| tracks.as_slice())
    }

    pub(crate) fn track_label(&self, node: NodeId) -> Option<Arc<str>> {
        let tracks = self.media_tracks(node);
        let state = self.media_state(node);
        let track = tracks.get(state.caption_index)?;
        Some(if state.captions {
            track.label.clone()
        } else {
            Arc::from("CC · OFF")
        })
    }

    pub(crate) fn media_caption(&self, node: NodeId) -> Option<Arc<str>> {
        let tracks = self.media_tracks(node);
        let state = self.media_state(node);
        if !state.captions {
            return None;
        }
        let cues = &tracks.get(state.caption_index)?.cues;
        let index = cues
            .partition_point(|cue| cue.start <= state.time)
            .checked_sub(1)?;
        (state.time < cues[index].end).then(|| Arc::clone(&cues[index].text))
    }
    pub(crate) fn media_state(&self, node: NodeId) -> MediaState {
        self.media
            .get(&node)
            .copied()
            .unwrap_or_else(|| MediaState {
                time: 0.0,
                duration: f64::NAN,
                volume: 1.0,
                rate: 1.0,
                muted: self.node(node).attribute("muted").is_some(),
                playing: false,
                ended: false,
                seeking: false,
                ready: false,
                failed: false,
                captions: true,
                caption_index: 0,
            })
    }
    pub(crate) fn media_mut(&mut self, node: NodeId) -> &mut MediaState {
        let state = self.media_state(node);
        self.media.entry(node).or_insert(state)
    }
}

#[derive(Debug)]
pub struct Document {
    pub(crate) media_track: Option<(NodeId, Vec<Arc<crate::browser::media_captions::Track>>)>,
    pub(crate) media: HashMap<NodeId, MediaState>,
    // Used only by text layout. DOM APIs and script snapshots keep source text.
    pub(crate) translations: HashMap<NodeId, (String, String)>,
    nodes: nodes::Nodes,
    pub(crate) revision: u64,
    pub quirks_mode: bool,
    pub(crate) limited_quirks_mode: bool,
    pub(crate) design_mode: crate::hash::HashSet<NodeId>,
    pub(crate) target: Option<NodeId>,
    html: bool,
    /// A conservative flag avoids scanning frame-free trees on every refresh.
    pub(crate) may_have_iframes: bool,
    observers: Option<Box<observers::Observers>>,
    cursors: Vec<std::sync::Weak<std::sync::Mutex<LiveCursor>>>,
    custom_elements: Option<Box<custom_elements::CustomElements>>,
    pub(crate) script_images: std::collections::BTreeSet<NodeId>,
    pub(crate) image_epoch: u64,
    image_updates: HashMap<NodeId, u64>,
    pub(crate) constructed_stylesheets: crate::hash::HashMap<NodeId, (Option<String>, bool)>,
    pub(crate) adopted_style_sheets: Vec<NodeId>,
    pub(crate) registered_properties: crate::hash::HashMap<String, crate::css::Registration>,
    /// CSSOM writes reflect canonical attribute text but computed style uses
    /// the original parsed values, including unrounded color coordinates.
    pub(crate) script_fonts: crate::fonts::ScriptFonts,
    pub(crate) inline_styles: HashMap<NodeId, Arc<[crate::css::Declaration]>>,
    pub(crate) cssom_sheets: crate::hash::HashMap<NodeId, CssomSheet>,
    pub(crate) option_selectedness: crate::hash::HashMap<NodeId, (bool, bool)>,
    pub(crate) canvas_styles: crate::hash::HashMap<NodeId, super::canvas::CanvasTextStyle>,
    pub(crate) canvas_images:
        crate::hash::HashMap<NodeId, std::sync::Arc<crate::resources::RasterImage>>,
    /// Bumped whenever an SVG subtree changes, so cached SVG artwork can be
    /// reused across layout passes while still tracking icon updates.
    pub(crate) svg_epoch: u64,
    /// Only prefixed elements and custom namespaces require an entry.
    /// The common unprefixed HTML, SVG and MathML nodes stay compact.
    node_namespaces: crate::hash::HashMap<NodeId, NamespaceInfo>,
    queries: queries::Queries,
    sibling_positions: RefCell<SiblingPositions>,
    tracked_attributes: HashMap<AttributeKey, Weak<Mutex<AttributeState>>>,
}

impl Clone for Document {
    fn clone(&self) -> Self {
        // A tree snapshot has no observers in the owning script realm.
        Self {
            nodes: self.nodes.clone(),
            translations: Default::default(),
            revision: self.revision,
            quirks_mode: self.quirks_mode,
            limited_quirks_mode: self.limited_quirks_mode,
            design_mode: self.design_mode.clone(),
            target: self.target,
            html: self.html,
            may_have_iframes: self.may_have_iframes,
            observers: None,
            cursors: Vec::new(),
            custom_elements: None,
            script_images: self.script_images.clone(),
            image_epoch: self.image_epoch,
            image_updates: self.image_updates.clone(),
            constructed_stylesheets: self.constructed_stylesheets.clone(),
            adopted_style_sheets: self.adopted_style_sheets.clone(),
            registered_properties: self.registered_properties.clone(),
            cssom_sheets: self.cssom_sheets.clone(),
            script_fonts: self.script_fonts.clone(),
            inline_styles: self.inline_styles.clone(),
            option_selectedness: self.option_selectedness.clone(),
            canvas_styles: self.canvas_styles.clone(),
            media_track: self.media_track.clone(),
            media: self.media.clone(),
            canvas_images: self.canvas_images.clone(),
            svg_epoch: self.svg_epoch,
            node_namespaces: self.node_namespaces.clone(),
            queries: Default::default(),
            sibling_positions: RefCell::default(),
            tracked_attributes: HashMap::default(),
        }
    }
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub const ROOT: NodeId = NodeId(NonZeroU32::MIN);

    /// Project one script-owned document into the layout engine's root.
    /// Preserve NodeIds for the geometry, styles and DOM wrappers but avoid
    /// cloning the embedding page's text, attributes and private state.
    pub(crate) fn frame_tree(&self, root: NodeId, mode: (bool, bool)) -> Self {
        debug_assert!(root != Self::ROOT && matches!(self.node(root).kind, NodeKind::Document));
        let mut frame = Self::new();
        frame.quirks_mode = mode.0;
        frame.limited_quirks_mode = mode.1;
        if self.design_mode.contains(&root) {
            frame.design_mode.insert(Self::ROOT);
        }
        frame.revision = self.revision;
        frame.may_have_iframes = self.may_have_iframes;
        frame.svg_epoch = self.svg_epoch;
        frame.nodes[0]
            .children
            .clone_from(&self.node(root).children);
        for (id, node) in self.walk(root).skip(1) {
            frame.nodes.grow(id.index() + 1, || Node {
                platform: None,
                kind: NodeKind::Fragment,
                parent: None,
                owner: Self::ROOT,
                children: Vec::new(),
            });
            let mut entry = node.clone();
            entry.owner = Self::ROOT;
            if entry.parent == Some(root) {
                entry.parent = Some(Self::ROOT);
            }
            frame.nodes.set(id.index(), entry);
            if let Some(style) = self.inline_styles.get(&id) {
                frame.inline_styles.insert(id, Arc::clone(style));
            }
            if let Some(sheet) = self.cssom_sheets.get(&id) {
                frame.cssom_sheets.insert(id, sheet.clone());
            }
            if let Some(image) = self.canvas_images.get(&id) {
                frame.canvas_images.insert(id, Arc::clone(image));
            }
            if let Some(uri) = self.node_namespaces.get(&id) {
                frame.node_namespaces.insert(id, uri.clone());
            }
        }
        frame
    }

    fn new() -> Self {
        let mut nodes = nodes::Nodes::default();
        nodes.push(Node {
            platform: None,
            kind: NodeKind::Document,
            parent: None,
            owner: Self::ROOT,
            children: Vec::new(),
        });
        Self {
            translations: Default::default(),
            nodes,
            quirks_mode: false,
            limited_quirks_mode: false,
            design_mode: Default::default(),
            target: None,
            html: true,
            may_have_iframes: false,
            revision: 0,
            observers: None,
            cursors: Vec::new(),
            custom_elements: None,
            script_images: Default::default(),
            image_epoch: 0,
            image_updates: Default::default(),
            constructed_stylesheets: Default::default(),
            adopted_style_sheets: Vec::new(),
            registered_properties: Default::default(),
            cssom_sheets: Default::default(),
            script_fonts: Default::default(),
            inline_styles: Default::default(),
            option_selectedness: Default::default(),
            canvas_styles: Default::default(),
            media_track: None,
            media: Default::default(),
            canvas_images: Default::default(),
            svg_epoch: 0,
            node_namespaces: Default::default(),
            queries: Default::default(),
            sibling_positions: RefCell::default(),
            tracked_attributes: HashMap::default(),
        }
    }

    pub(crate) fn display_text<'a>(&'a self, id: NodeId, source: &'a str) -> &'a str {
        self.translations
            .get(&id)
            .filter(|(original, _)| original == source)
            .map_or(source, |(_, translated)| translated)
    }

    pub(crate) fn shared_nodes(&self) -> &Nodes {
        &self.nodes
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.index()]
    }

    // Keep IDs only. A failed client-side hydration may empty a server-rendered
    // navigation root before its replacement has been constructed.
    pub(crate) fn server_headers(&self) -> Vec<(NodeId, NodeId)> {
        self.walk(Self::ROOT)
            .filter_map(|(header, node)| {
                if node.name() != Some("header") {
                    return None;
                }
                let mut branch = header;
                let mut root = node.parent?;
                // A theme wrapper may enclose the navigation bar.
                if self.node(root).name() == Some("div")
                    && self.node(root).attribute("data-color-mode").is_some()
                {
                    branch = root;
                    root = self.node(root).parent?;
                }
                let host = self.node(root).parent?;
                (self.node(root).attribute("data-target") == Some("react-partial.reactRoot")
                    && self.node(host).name() == Some("react-partial")
                    && self.node(host).attribute("data-ssr") == Some("true"))
                .then_some((root, branch))
            })
            .collect()
    }

    /// Only the rendering snapshot sees this fallback. The live DOM and its
    /// mutation observers remain untouched, and replacement content always wins.
    pub(crate) fn header_fallback(&self, headers: &[(NodeId, NodeId)]) -> Option<Self> {
        let mut snapshot = None;
        for &(root, header) in headers {
            let parent = self.nodes.get(root.index())?;
            let original = self.nodes.get(header.index())?;
            if original.parent.is_some()
                || !(original.name() == Some("header")
                    || original.name() == Some("div")
                        && original
                            .children
                            .iter()
                            .any(|&id| self.node(id).name() == Some("header")))
                || parent.attribute("data-target") != Some("react-partial.reactRoot")
                || !parent
                    .parent
                    .is_some_and(|host| self.node(host).attribute("data-ssr") == Some("true"))
                || parent.children.iter().any(|&id| match &self.node(id).kind {
                    NodeKind::Text(text) => !text.trim().is_empty(),
                    _ => !matches!(
                        self.node(id).name(),
                        None | Some("link" | "script" | "style" | "meta")
                    ),
                })
            {
                continue;
            }
            let tree = snapshot.get_or_insert_with(|| {
                let mut tree = self.clone();
                tree.translations.clone_from(&self.translations);
                tree
            });
            tree.nodes[root.index()].children.push(header);
            tree.nodes[header.index()].parent = Some(root);
        }
        snapshot
    }

    fn sibling_cache(&self) -> std::cell::RefMut<'_, SiblingPositions> {
        let mut cache = self.sibling_positions.borrow_mut();
        if cache.revision != self.revision {
            cache.revision = self.revision;
            cache.parents.clear();
            cache.offsets.clear();
        }
        cache
    }

    /// Borrow the siblings on each side, in tree order. Index long lists once
    /// per revision. DOM child offsets include comments and text, but exclude
    /// the template's internal fragment.
    pub(crate) fn sibling_slices(&self, id: NodeId) -> (&[NodeId], &[NodeId]) {
        let Some(parent) = self.dom_parent(id) else {
            return (&[], &[]);
        };
        let children = self.dom_children(parent);
        let index = if children.len() < 16 {
            children.iter().position(|&child| child == id)
        } else {
            self.sibling_cache()
                .offsets
                .entry(parent)
                .or_insert_with(|| {
                    children
                        .iter()
                        .enumerate()
                        .map(|(i, &child)| (child, i))
                        .collect()
                })
                .get(&id)
                .copied()
        };
        match index {
            Some(i) => (&children[..i], &children[i + 1..]),
            None => (&[], &[]),
        }
    }

    /// The zero-based positions among elements and among elements of the
    /// same type, in both sibling orders. Small lists are cheaper to scan.
    pub(crate) fn sibling_position(
        &self,
        id: NodeId,
        of_type: bool,
        reverse: bool,
    ) -> Option<usize> {
        let parent = self.node(id).parent?;
        let children = &self.node(parent).children;
        if children.len() < 16 {
            return None;
        }
        let mut cache = self.sibling_cache();
        let positions = cache.parents.entry(parent).or_insert_with(|| {
            let elements = |id| {
                self.node(id)
                    .name()
                    .map(|name| (id, (self.node(id).namespace(), name)))
            };
            let mut positions = HashMap::default();
            let mut types = HashMap::default();
            for (position, (id, name)) in children.iter().copied().filter_map(elements).enumerate()
            {
                let ordinal = types.entry(name).or_insert(0);
                positions.insert(id, [position, 0, *ordinal, 0]);
                *ordinal += 1;
            }
            types.clear();
            for (position, (id, name)) in children
                .iter()
                .rev()
                .copied()
                .filter_map(elements)
                .enumerate()
            {
                let ordinal = types.entry(name).or_insert(0);
                let ordinals = positions.get_mut(&id).unwrap();
                ordinals[1] = position;
                ordinals[3] = *ordinal;
                *ordinal += 1;
            }
            positions
        });
        positions
            .get(&id)
            .map(|positions| positions[usize::from(of_type) * 2 + usize::from(reverse)])
    }

    pub(crate) fn set_xml_mode(&mut self) {
        self.html = false;
        self.quirks_mode = false;
        self.limited_quirks_mode = false;
    }

    pub(super) fn new_xml() -> Self {
        Self {
            html: false,
            ..Self::new()
        }
    }

    pub fn is_html(&self) -> bool {
        self.html
    }

    pub(crate) fn node_namespace(&self, id: NodeId) -> Option<&str> {
        self.node(id)
            .namespace()?
            .uri()
            .or_else(|| self.node_namespaces.get(&id)?.uri.as_deref())
    }

    pub(crate) fn node_prefix(&self, id: NodeId) -> Option<&str> {
        self.node_namespaces.get(&id)?.prefix.as_deref()
    }

    pub(crate) fn set_node_namespace(
        &mut self,
        id: NodeId,
        uri: Option<&str>,
        prefix: Option<&str>,
    ) {
        let uri =
            uri.filter(|s| !s.is_empty() && self.node(id).namespace() == Some(Namespace::Other));
        if uri.is_none() && prefix.is_none() {
            self.node_namespaces.remove(&id);
        } else {
            self.node_namespaces.insert(
                id,
                NamespaceInfo {
                    uri: uri.map(Into::into),
                    prefix: prefix.map(Into::into),
                },
            );
        }
    }

    pub(crate) fn qualified_name<'a>(
        &self,
        id: NodeId,
        local: &'a str,
    ) -> std::borrow::Cow<'a, str> {
        match self.node_prefix(id) {
            Some(prefix) => format!("{prefix}:{local}").into(),
            None => local.into(),
        }
    }

    pub fn walk(&self, root: NodeId) -> impl Iterator<Item = (NodeId, &Node)> {
        let mut pending = vec![root];
        std::iter::from_fn(move || {
            let id = pending.pop()?;
            let node = self.node(id);
            if id == root || !matches!(node.kind, NodeKind::Fragment) {
                pending.extend(node.children.iter().rev().copied());
            }
            Some((id, node))
        })
    }

    fn invalidate_stylesheet_ancestors(&mut self, mut node: NodeId) {
        if self.cssom_sheets.is_empty() {
            return;
        }
        loop {
            self.cssom_sheets.remove(&node);
            let Some(parent) = self.nodes[node.index()].parent else {
                break;
            };
            node = parent;
        }
    }

    pub(crate) fn stylesheet_media(&self, node: NodeId) -> Option<&str> {
        if let Some((media, _)) = self.constructed_stylesheets.get(&node) {
            return media.as_deref();
        }
        self.cssom_sheets
            .get(&node)
            .and_then(|sheet| sheet.media.as_deref())
            .or_else(|| self.node(node).attribute("media"))
    }

    pub(crate) fn stylesheet_text(&self, node: NodeId) -> String {
        let source = self.text_content(node);
        match self.cssom_sheets.get(&node) {
            Some(sheet) if sheet.source == source => sheet
                .rules
                .iter()
                .map(|rule| rule.text.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            _ => source,
        }
    }

    pub(crate) fn child_text_content(&self, node: NodeId) -> String {
        self.dom_children(node)
            .iter()
            .filter_map(|&child| match &self.node(child).kind {
                NodeKind::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    pub fn text_content(&self, root: NodeId) -> String {
        self.walk(root)
            .filter_map(|(_, node)| match &node.kind {
                NodeKind::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn document_element(&self, root: NodeId) -> Option<NodeId> {
        self.dom_children(root)
            .iter()
            .copied()
            .find(|&id| self.node(id).namespace().is_some())
    }

    pub(crate) fn title_element(&self, root: NodeId) -> Option<NodeId> {
        let element = self.document_element(root)?;
        if self.node(element).namespace() == Some(Namespace::Svg)
            && self.node(element).name() == Some("svg")
        {
            return self.dom_children(element).iter().copied().find(|&id| {
                self.node(id).namespace() == Some(Namespace::Svg)
                    && self.node(id).name() == Some("title")
            });
        }
        self.walk(root)
            .find_map(|(id, node)| forms::is_html(node, "title").then_some(id))
    }

    pub(crate) fn title(&self, root: NodeId) -> String {
        let Some(element) = self.title_element(root) else {
            return String::new();
        };
        let text: String = self
            .dom_children(element)
            .iter()
            .filter_map(|&id| match &self.node(id).kind {
                NodeKind::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        text.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Resolve the indicated part on navigation. The target is a node, not
    /// an ID selector that would also match duplicates or detached clones.
    pub(crate) fn set_fragment_target(&mut self, fragment: Option<&str>) {
        let find = |name: &str| {
            self.element_by_id(name).or_else(|| {
                self.walk(Self::ROOT).find_map(|(id, node)| {
                    (node.namespace() == Some(Namespace::Html)
                        && node.name() == Some("a")
                        && node.attribute("name") == Some(name))
                    .then_some(id)
                })
            })
        };
        let target = fragment.filter(|f| !f.is_empty()).and_then(|f| {
            find(f).or_else(|| {
                f.contains('%')
                    .then(|| super::decode_fragment(f))
                    .and_then(|name| find(&name))
            })
        });
        if self.target != target {
            self.target = target;
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub fn element_by_id(&self, value: &str) -> Option<NodeId> {
        self.find_id(Self::ROOT, value, false)
    }

    /// Whether a node lives in (or is) an SVG subtree.
    pub(crate) fn is_svg_subtree(&self, node: NodeId) -> bool {
        let mut current = Some(node);
        while let Some(id) = current {
            match &self.nodes[id.index()].kind {
                NodeKind::Element {
                    namespace: Namespace::Svg,
                    ..
                } => return true,
                _ => {}
            }
            current = self.nodes[id.index()].parent;
        }
        false
    }

    fn note_svg_change(&mut self, node: NodeId) {
        if self.is_svg_subtree(node) {
            self.svg_epoch = self.svg_epoch.wrapping_add(1);
        }
    }

    pub(crate) fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub(crate) fn replace_inner_text(&mut self, node: NodeId, text: String) {
        if !text.contains(['\r', '\n']) {
            self.replace_text(node, text);
            return;
        }
        let fragment = self.create_dom_node(NodeKind::Fragment, self.node(node).owner);
        for (i, line) in text.replace("\r\n", "\n").split(['\r', '\n']).enumerate() {
            if i != 0 {
                self.insert(
                    fragment,
                    None,
                    NodeKind::Element {
                        namespace: Namespace::Html,
                        name: "br".into(),
                        attributes: Vec::new(),
                    },
                );
            }
            if !line.is_empty() {
                self.insert(fragment, None, NodeKind::Text(line.to_owned()));
            }
        }
        let _ = self.insert_dom(node, Some(fragment), InsertPosition::ReplaceAll);
    }

    pub(crate) fn replace_text(&mut self, node: NodeId, value: String) {
        if let NodeKind::Text(text)
        | NodeKind::Comment(text)
        | NodeKind::ProcessingInstruction { data: text, .. } = &self.node(node).kind
        {
            let count = text.encode_utf16().count();
            // Full replacements can move the string directly. Keep the
            // range adjustment, without copying both strings to UTF-16.
            self.cursor_replace_data(node, 0, count, value.encode_utf16().count());
        }
        self.revision += 1;
        self.note_svg_change(node);
        self.invalidate_stylesheet_ancestors(node);
        match &mut self.nodes[node.index()].kind {
            NodeKind::Text(text)
            | NodeKind::Comment(text)
            | NodeKind::ProcessingInstruction { data: text, .. } => {
                let old = std::mem::replace(text, value);
                self.queue_mutation(node, Mutation::CharacterData, Some(old));
            }
            NodeKind::Element { .. } | NodeKind::Fragment => {
                let text = (!value.is_empty()).then(|| self.create_node(NodeKind::Text(value)));
                let _ = self.insert_dom(node, text, InsertPosition::ReplaceAll);
            }
            _ => (),
        }
    }

    fn clear_children(&mut self, node: NodeId) {
        let _ = self.insert_dom(node, None, InsertPosition::ReplaceAll);
    }

    pub(crate) fn track_attribute(
        &mut self,
        node: NodeId,
        attribute: &Attribute,
    ) -> AttributeHandle {
        let entry = self
            .tracked_attributes
            .entry(attribute_key(node, attribute))
            .or_default();
        if let Some(value) = entry.upgrade() {
            return value;
        }
        let value = Arc::new(Mutex::new(AttributeState {
            document: self.nodes[node.index()].owner,
            owner: Some(node),
            value: attribute.value.clone(),
            script_wrapper: None,
        }));
        *entry = Arc::downgrade(&value);
        value
    }

    pub(crate) fn attach_attribute(
        &mut self,
        node: NodeId,
        attribute: Attribute,
        handle: &AttributeHandle,
        set: impl FnOnce(&mut Self, Attribute),
    ) -> Option<(Attribute, AttributeHandle)> {
        if attribute.local_name() == "id" {
            self.queries.clear_ids();
        }
        let key = attribute_key(node, &attribute);
        let document = self.nodes[node.index()].owner;
        let NodeKind::Element { attributes, .. } = &mut self.nodes[node.index()].kind else {
            return None;
        };
        let replaced = attributes
            .iter_mut()
            .find(|existing| {
                existing.namespace == attribute.namespace
                    && existing.local_name() == attribute.local_name()
            })
            .map(|existing| {
                let previous = existing.clone();
                existing.name.clone_from(&attribute.name);
                let old = self
                    .tracked_attributes
                    .remove(&key)
                    .and_then(|state| state.upgrade())
                    .unwrap_or_else(|| {
                        Arc::new(Mutex::new(AttributeState {
                            document,
                            owner: None,
                            value: String::new(),
                            script_wrapper: None,
                        }))
                    });
                {
                    let mut state = old.lock().expect("attribute state lock");
                    state.owner = None;
                    state.document = document;
                    state.value.clone_from(&previous.value);
                }
                (previous, old)
            });
        set(self, attribute);
        handle.lock().expect("attribute state lock").owner = Some(node);
        self.tracked_attributes.insert(key, Arc::downgrade(handle));
        replaced
    }

    pub(crate) fn set_attribute(&mut self, node: NodeId, name: String, value: Option<String>) {
        let NodeKind::Element { attributes, .. } = &self.nodes[node.index()].kind else {
            return;
        };
        let index = attributes
            .iter()
            .position(|attribute| attribute.namespace.is_none() && attribute.name == name);
        self.update_attribute(
            node,
            index,
            Attribute {
                name,
                value: String::new(),
                namespace: None,
            },
            value,
        );
    }

    pub(crate) fn set_attribute_ns(&mut self, node: NodeId, mut attribute: Attribute) {
        let NodeKind::Element { attributes, .. } = &self.nodes[node.index()].kind else {
            return;
        };
        let index = attributes.iter().position(|existing| {
            existing.namespace == attribute.namespace
                && existing.local_name() == attribute.local_name()
        });
        let value = std::mem::take(&mut attribute.value);
        self.update_attribute(node, index, attribute, Some(value));
    }

    pub(crate) fn remove_attribute_ns(
        &mut self,
        node: NodeId,
        namespace: Option<&AttributeNamespace>,
        local_name: &str,
    ) {
        let NodeKind::Element { attributes, .. } = &self.nodes[node.index()].kind else {
            return;
        };
        if let Some(index) = attributes.iter().position(|attribute| {
            attribute.namespace.as_ref() == namespace && attribute.local_name() == local_name
        }) {
            self.update_attribute(
                node,
                Some(index),
                Attribute {
                    name: String::new(),
                    value: String::new(),
                    namespace: None,
                },
                None,
            );
        }
    }

    fn update_attribute(
        &mut self,
        node: NodeId,
        index: Option<usize>,
        mut new_attribute: Attribute,
        value: Option<String>,
    ) {
        let document = self.nodes[node.index()].owner;
        let NodeKind::Element { attributes, .. } = &mut self.nodes[node.index()].kind else {
            return;
        };
        let removed = value.is_none();
        let (changed, old_value) = match (index, value) {
            (Some(index), Some(value)) => {
                let attribute = &mut attributes[index];
                let old_value = std::mem::replace(&mut attribute.value, value);
                (&*attribute, Some(old_value))
            }
            (Some(index), None) => {
                let mut removed = attributes.remove(index);
                if let Some(state) = self
                    .tracked_attributes
                    .remove(&attribute_key(node, &removed))
                    .and_then(|value| value.upgrade())
                {
                    let mut state = state.lock().expect("attribute state lock");
                    state.owner = None;
                    state.document = document;
                    state.value.clone_from(&removed.value);
                }
                let old_value = std::mem::take(&mut removed.value);
                new_attribute = removed;
                (&new_attribute, Some(old_value))
            }
            (None, Some(value)) => {
                new_attribute.value = value;
                attributes.push(new_attribute);
                (attributes.last().unwrap(), None)
            }
            (None, None) => return,
        };
        if changed.local_name() == "id" {
            self.queries.clear_ids();
        }
        // Identical writes still notify observers and custom elements. Avoid
        // invalidating style and geometry unless the attribute has side effects.
        let replaced_style = changed.name == "style"
            && changed.namespace.is_none()
            && self.inline_styles.remove(&node).is_some();
        let replaced_media = changed.name == "media"
            && changed.namespace.is_none()
            && self
                .cssom_sheets
                .get_mut(&node)
                .and_then(|sheet| sheet.media.take())
                .is_some();
        if removed
            || replaced_media
            || replaced_style
            || old_value.as_ref() != Some(&changed.value)
            || matches!(changed.name.as_str(), "width" | "height" | "selected")
        {
            self.revision += 1;
        }
        if changed.namespace.is_none() && matches!(changed.name.as_str(), "width" | "height") {
            if let Some(style) = self.canvas_styles.get_mut(&node) {
                *style = Default::default();
            }
            self.canvas_images.remove(&node);
        }
        if changed.namespace.is_none()
            && changed.name == "selected"
            && self
                .option_selectedness
                .get(&node)
                .is_some_and(|&(_, dirty)| !dirty)
        {
            self.option_selectedness.remove(&node);
        }
        if let Some(custom) = &mut self.custom_elements
            && changed.namespace.is_none()
            && matches!(changed.name.as_str(), "slot" | "name")
        {
            custom.slots_dirty = true;
        }
        if let Some(custom) = &mut self.custom_elements
            && custom.observes_attribute(node, changed.local_name())
        {
            custom.record_attribute(node, changed.clone(), old_value.clone(), removed);
        }
        if self.observers.is_some() {
            let mutation = Mutation::Attributes {
                name: changed.local_name().to_owned(),
                namespace: changed.namespace.clone(),
            };
            self.queue_mutation(node, mutation, old_value);
        }
    }

    pub(crate) fn create_node(&mut self, kind: NodeKind) -> NodeId {
        self.push_node(kind, None, Self::ROOT)
    }

    fn push_node(&mut self, kind: NodeKind, parent: Option<NodeId>, owner: NodeId) -> NodeId {
        self.may_have_iframes |= matches!(&kind, NodeKind::Element { namespace: Namespace::Html, name, .. } if name == "iframe");
        let id = NodeId::from_index(self.nodes.len());
        self.nodes.push(Node {
            platform: None,
            kind,
            parent,
            owner,
            children: Vec::new(),
        });
        id
    }

    /// Reparent boxes in the private layout tree, without changing the
    /// source DOM or queuing any mutation records.
    pub(crate) fn set_layout_children(&mut self, parent: NodeId, children: Vec<NodeId>) {
        self.queries.clear();
        for &child in &children {
            self.nodes[child.index()].parent = Some(parent);
        }
        self.nodes[parent.index()].children = children;
    }

    /// Adds a box to the private layout tree, under an identifier outside
    /// the range of real nodes.
    pub(crate) fn place_generated(&mut self, id: NodeId, parent: Option<NodeId>, kind: NodeKind) {
        self.nodes.place_generated(
            id.index(),
            Node {
                platform: None,
                kind,
                parent,
                owner: Self::ROOT,
                children: Vec::new(),
            },
        );
    }

    pub(crate) fn insert_generated_content(
        &mut self,
        owner: NodeId,
        before: bool,
        text: String,
        [node, text_node]: [NodeId; 2],
    ) -> (NodeId, Option<NodeId>) {
        self.queries.clear();
        self.place_generated(
            node,
            Some(owner),
            NodeKind::Element {
                namespace: Namespace::Html,
                name: "span".to_owned(),
                attributes: Vec::new(),
            },
        );
        let siblings = &mut self.nodes[owner.index()].children;
        siblings.insert(if before { 0 } else { siblings.len() }, node);
        let text = (!text.is_empty()).then(|| {
            self.place_generated(text_node, Some(node), NodeKind::Text(text));
            self.nodes[node.index()].children.push(text_node);
            text_node
        });
        (node, text)
    }

    /// Adds an empty box in front of `owner`, for its `::backdrop`.
    pub(crate) fn insert_generated_sibling(&mut self, owner: NodeId, node: NodeId) {
        let Some(parent) = self.nodes[owner.index()].parent else {
            return;
        };
        self.queries.clear();
        self.place_generated(
            node,
            Some(parent),
            NodeKind::Element {
                namespace: Namespace::Html,
                name: "span".to_owned(),
                attributes: Vec::new(),
            },
        );
        let siblings = &mut self.nodes[parent.index()].children;
        let place = siblings.iter().position(|&id| id == owner).unwrap_or(0);
        siblings.insert(place, node);
    }

    pub(crate) fn remove_child(&mut self, parent: NodeId, node: NodeId) -> bool {
        if self.dom_parent(node) != Some(parent) {
            return false;
        }
        self.note_svg_change(parent);
        self.detach(node);
        self.revision += 1;
        true
    }

    pub(crate) fn detach(&mut self, node: NodeId) {
        self.detach_node(node, false);
    }

    fn detach_for_move(&mut self, node: NodeId) {
        self.detach_node(node, true);
    }

    fn detach_node(&mut self, node: NodeId, preserve_state: bool) {
        if let Some(parent) = self.nodes[node.index()].parent {
            self.queries.clear();
            self.picture_child_changed(parent, node);
            if let Some(index) = self.dom_children(parent).iter().position(|&id| id == node) {
                self.cursor_remove(node, parent, index);
            }
            self.invalidate_stylesheet_ancestors(parent);
            self.preserve_subtree_observers(parent, node);
            self.nodes[node.index()].parent = None;
            let children = &mut self.nodes[parent.index()].children;
            if let Some(index) = children.iter().position(|&id| id == node) {
                let previous = index.checked_sub(1).map(|index| children[index]);
                let next = children.get(index + 1).copied();
                children.remove(index);
                if self.observers.is_some() {
                    self.queue_child_list(parent, Vec::new(), vec![node], previous, next);
                }
                if !preserve_state {
                    self.record_custom_element_tree_change(parent, &[node], false);
                }
            }
        }
    }

    fn move_node(&mut self, node: NodeId, parent: NodeId, before: Option<NodeId>) {
        self.revision += 1;
        self.detach(node);
        self.invalidate_stylesheet_ancestors(parent);
        self.nodes[node.index()].parent = Some(parent);
        let children = &mut self.nodes[parent.index()].children;
        let index = before
            .and_then(|before| children.iter().position(|&id| id == before))
            .unwrap_or(children.len());
        children.insert(index, node);
        if self.observers.is_some() {
            let previous = index.checked_sub(1).map(|index| children[index]);
            let next = children.get(index + 1).copied();
            self.queue_child_list(parent, vec![node], Vec::new(), previous, next);
        }
        self.record_custom_element_tree_change(parent, &[node], true);
    }

    pub(super) fn insert(
        &mut self,
        parent: NodeId,
        before: Option<NodeId>,
        kind: NodeKind,
    ) -> NodeId {
        self.queries.clear();
        self.revision += 1;
        self.invalidate_stylesheet_ancestors(parent);
        let id = self.push_node(
            kind,
            Some(parent),
            self.owner_document(parent).unwrap_or(parent),
        );
        let notify =
            self.observers.is_some() && !matches!(self.nodes[id.index()].kind, NodeKind::Fragment);
        let children = &mut self.nodes[parent.index()].children;
        let index = before
            .and_then(|before| children.iter().position(|&id| id == before))
            .unwrap_or(children.len());
        children.insert(index, id);
        if notify {
            let previous = index.checked_sub(1).map(|index| children[index]);
            let next = children.get(index + 1).copied();
            self.queue_child_list(parent, vec![id], Vec::new(), previous, next);
        }
        self.record_custom_element_tree_change(parent, &[id], true);
        id
    }

    fn insert_text(&mut self, parent: NodeId, before: Option<NodeId>, value: &str) {
        if value.is_empty() {
            return;
        }
        self.invalidate_stylesheet_ancestors(parent);
        let children = &self.node(parent).children;
        let previous = match before {
            Some(before) => children
                .iter()
                .position(|&id| id == before)
                .and_then(|index| index.checked_sub(1))
                .map(|index| children[index]),
            None => children.last().copied(),
        };
        if let Some(id) = previous
            && let NodeKind::Text(text) = &mut self.nodes[id.index()].kind
        {
            let old = self.observers.is_some().then(|| text.clone());
            text.push_str(value);
            if old.is_some() {
                self.queue_mutation(id, Mutation::CharacterData, old);
            }
            return;
        }
        self.insert(parent, before, NodeKind::Text(value.to_string()));
    }

    pub(super) fn initialize_selected_contents(&mut self) {
        let mut selects = crate::hash::HashMap::<NodeId, Vec<NodeId>>::default();
        let mut select_order = Vec::new();
        for (select, content) in self.selection_targets(Self::ROOT, None) {
            let contents = selects.entry(select).or_default();
            if contents.is_empty() {
                select_order.push(select);
            }
            contents.push(content);
        }

        // A document can have arbitrarily many reflection targets for one large option.
        let mut budget = (self.nodes.len(), 8 * 1024 * 1024);
        for select in select_order {
            let options = forms::select_options(self, select);
            let source = if self.node(select).attribute("multiple").is_some() {
                options
            } else {
                forms::initially_selected(self, select, &options)
                    .into_iter()
                    .flat_map(|id| self.node(id).children.iter().copied())
                    .collect()
            };
            if self
                .reflect_selection(&selects[&select], &source, &mut budget)
                .is_none()
            {
                return;
            }
        }
    }

    fn selection_targets(&self, root: NodeId, initial: Option<NodeId>) -> Vec<(NodeId, NodeId)> {
        let mut targets = Vec::new();
        let mut pending = Vec::new();
        pending.extend(
            self.node(root)
                .children
                .iter()
                .rev()
                .map(|&child| (child, initial)),
        );
        while let Some((id, mut select)) = pending.pop() {
            let node = self.node(id);
            if forms::is_html(node, "selectedcontent") {
                if let Some(select) = select {
                    targets.push((select, id));
                }
                continue;
            }
            if forms::is_html(node, "option") || matches!(node.kind, NodeKind::Fragment) {
                continue;
            }
            if forms::is_html(node, "select") {
                if select.is_some() {
                    continue;
                }
                select = Some(id);
            }
            pending.extend(node.children.iter().rev().map(|&child| (child, select)));
        }
        targets
    }

    pub(crate) fn reflect_single_selection(
        &mut self,
        select: NodeId,
        option: Option<NodeId>,
        limit: usize,
    ) {
        if self.node(select).attribute("multiple").is_some() {
            return;
        }
        if forms::ancestors(self, select).any(|ancestor| {
            let node = self.node(ancestor);
            forms::is_html(node, "select")
                || forms::is_html(node, "option")
                || forms::is_html(node, "selectedcontent")
                || matches!(node.kind, NodeKind::Fragment)
        }) {
            return;
        }
        let targets = self
            .selection_targets(select, Some(select))
            .into_iter()
            .map(|(_, id)| id)
            .collect::<Vec<_>>();
        let source = option.map_or_else(Vec::new, |id| self.node(id).children.clone());
        self.reflect_selection(&targets, &source, &mut (limit, 2 * 1024 * 1024));
    }

    fn reflect_selection(
        &mut self,
        contents: &[NodeId],
        source: &[NodeId],
        budget: &mut (usize, usize),
    ) -> Option<()> {
        for &content in contents {
            let cloned = self.clone_selection(source, budget)?;
            self.clear_children(content);
            for child in cloned {
                self.move_node(child, content, None);
            }
        }
        Some(())
    }

    fn clone_selection(
        &mut self,
        source: &[NodeId],
        budget: &mut (usize, usize),
    ) -> Option<Vec<NodeId>> {
        let mut pending = source
            .iter()
            .rev()
            .map(|&id| (id, None))
            .collect::<Vec<_>>();
        let mut translated_roots = Vec::new();
        while let Some((id, parent)) = pending.pop() {
            let original = self.node(id);
            let cost = match &original.kind {
                NodeKind::Element {
                    namespace,
                    name,
                    attributes,
                } => {
                    if (*namespace == Namespace::Html
                        && matches!(
                            name.as_str(),
                            "script" | "frame" | "iframe" | "embed" | "object"
                        ))
                        || (*namespace == Namespace::Svg && name == "script")
                    {
                        continue;
                    }
                    name.len()
                        + attributes
                            .iter()
                            .map(|attr| attr.name.len() + attr.value.len())
                            .sum::<usize>()
                }
                NodeKind::Text(value) | NodeKind::Comment(value) => value.len(),
                NodeKind::ProcessingInstruction { target, data } => target.len() + data.len(),
                _ => 0,
            };
            budget.0 = budget.0.checked_sub(1)?;
            budget.1 = budget.1.checked_sub(cost)?;
            let kind = original.kind.clone();
            let copy = if let Some(parent) = parent {
                self.insert(parent, None, kind)
            } else {
                let copy = self.create_node(kind);
                translated_roots.push(copy);
                copy
            };
            pending.extend(
                self.node(id)
                    .children
                    .iter()
                    .rev()
                    .map(|&child| (child, Some(copy))),
            );
        }
        Some(translated_roots)
    }
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum Mode {
    Initial,
    BeforeHtml,
    BeforeHead,
    Head,
    HeadNoscript,
    AfterHead,
    Body,
    Text,
    Table,
    TableBody,
    Row,
    Cell,
    Caption,
    ColumnGroup,
    Template,
    AfterBody,
    AfterAfterBody,
    Frameset,
    AfterFrameset,
    AfterAfterFrameset,
}

#[derive(Clone)]
struct FormattingEntry {
    node: NodeId,
    token: Tag,
}

impl FormattingEntry {
    fn element(&self) -> NodeKind {
        NodeKind::Element {
            namespace: Namespace::Html,
            name: self.token.name.clone(),
            attributes: self.token.attributes.clone(),
        }
    }
}

struct Parser<'a> {
    srcdoc: bool,
    tokenizer: Tokenizer<'a>,
    document: Document,
    mode: Mode,
    text_return: Mode,
    open: Vec<NodeId>,
    formatting: Vec<Option<FormattingEntry>>,
    head: Option<NodeId>,
    form: Option<NodeId>,
    foster: bool,
    skip_newline: bool,
    templates: Vec<Mode>,
    fragment: Option<FragmentContext<'a>>,
    scripting: bool,
    frameset_ok: bool,
    table_text: String,
}

pub fn parse(source: &str) -> Document {
    parse_input(source, None, true)
}

#[derive(Clone, Copy)]
pub struct FragmentContext<'a> {
    pub namespace: Namespace,
    pub name: &'a str,
}

pub fn parse_fragment<'a>(source: &'a str, context: FragmentContext<'a>) -> Document {
    parse_input(source, Some(context), true)
}

pub fn parse_input<'a>(
    source: &'a str,
    fragment: Option<FragmentContext<'a>>,
    scripting: bool,
) -> Document {
    parse_with_scripts(source, fragment, scripting, |_, _| None)
}

pub(crate) fn parse_with_scripts<'a>(
    source: &'a str,
    fragment: Option<FragmentContext<'a>>,
    scripting: bool,
    script: impl FnMut(&mut Document, NodeId) -> Option<String>,
) -> Document {
    parse_with_initial_document(source, fragment, scripting, Document::new(), script)
}

pub(crate) fn parse_with_initial_document<'a>(
    source: &'a str,
    fragment: Option<FragmentContext<'a>>,
    scripting: bool,
    document: Document,
    script: impl FnMut(&mut Document, NodeId) -> Option<String>,
) -> Document {
    parse_document(source, fragment, scripting, document, false, script)
}

pub(crate) fn parse_srcdoc(source: &str) -> Document {
    parse_document(source, None, true, Document::new(), true, |_, _| None)
}

fn parse_document<'a>(
    source: &'a str,
    fragment: Option<FragmentContext<'a>>,
    scripting: bool,
    document: Document,
    srcdoc: bool,
    mut script: impl FnMut(&mut Document, NodeId) -> Option<String>,
) -> Document {
    let mut parser = Parser {
        srcdoc,
        tokenizer: Tokenizer::new(source),
        document,
        mode: Mode::Initial,
        text_return: Mode::Body,
        open: Vec::new(),
        formatting: Vec::new(),
        head: None,
        form: None,
        foster: false,
        skip_newline: false,
        templates: Vec::new(),
        fragment,
        scripting,
        frameset_ok: true,
        table_text: String::new(),
    };
    if let Some(context) = fragment {
        if context.namespace == Namespace::Html {
            let text_mode = match context.name {
                "title" | "textarea" => Some(TextMode::Rcdata),
                "style" | "xmp" | "iframe" | "noembed" | "noframes" => Some(TextMode::Raw),
                "noscript" if scripting => Some(TextMode::Raw),
                "script" => Some(TextMode::Script),
                "plaintext" => Some(TextMode::Plaintext),
                _ => None,
            };
            if let Some(mode) = text_mode {
                parser.tokenizer.set_text_mode(mode, "");
            }
        }
        parser.open.push(Document::ROOT);
        if context.namespace == Namespace::Html && context.name == "template" {
            parser.templates.push(Mode::Template);
        }
        parser.reset_mode();
    }
    loop {
        parser.tokenizer.allow_cdata(parser.foreign());
        let Some(token) = parser.tokenizer.next() else {
            break;
        };
        let current = parser.current();
        let completed_script = scripting
            && fragment.is_none()
            && parser.templates.is_empty()
            && parser.mode == Mode::Text
            && parser.name(current) == "script"
            && matches!(&token, Token::End(name) if name == "script");
        parser.process(token);
        if completed_script && let Some(input) = script(&mut parser.document, current) {
            parser.tokenizer.insert_input(&input);
        }
    }
    parser.finish()
}

const BLOCK: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "header",
    "hgroup",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "search",
    "section",
    "summary",
    "ul",
];
const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];
const FORMATTING: &[&str] = &[
    "a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt", "u",
];
const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "keygen", "link", "meta", "param",
    "source", "track", "wbr",
];
const HEAD_TAGS: &[&str] = &[
    "base", "basefont", "bgsound", "link", "meta", "title", "style", "script", "noframes",
    "template",
];

fn html_space(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

fn table_element(name: &str) -> bool {
    matches!(name, "table" | "tbody" | "tfoot" | "thead" | "tr")
}

fn separate_in_cell(name: &str) -> bool {
    matches!(
        name,
        "caption" | "col" | "colgroup" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr"
    )
}

fn tag(name: &str) -> Tag {
    Tag {
        name: name.to_string(),
        attributes: Vec::new(),
        self_closing: false,
    }
}

impl Parser<'_> {
    fn name(&self, id: NodeId) -> &str {
        self.document.node(id).name().unwrap_or("")
    }

    fn current(&self) -> NodeId {
        self.open.last().copied().unwrap_or(Document::ROOT)
    }

    fn current_name(&self) -> &str {
        self.name(self.current())
    }

    fn adjusted(&self) -> (Namespace, &str) {
        let current = self.current();
        if current == Document::ROOT
            && let Some(context) = self.fragment
        {
            return (context.namespace, context.name);
        }
        let node = self.document.node(current);
        (
            node.namespace().unwrap_or(Namespace::Html),
            node.name().unwrap_or(""),
        )
    }

    fn foreign(&self) -> bool {
        self.adjusted().0 != Namespace::Html
    }

    fn integration_point(&self) -> bool {
        let (namespace, name) = self.adjusted();
        match namespace {
            Namespace::Svg => matches!(name, "foreignObject" | "desc" | "title"),
            Namespace::MathMl => {
                matches!(name, "mi" | "mo" | "mn" | "ms" | "mtext")
                    || (name == "annotation-xml"
                        && self
                            .document
                            .node(self.current())
                            .attribute("encoding")
                            .is_some_and(|value| {
                                value.eq_ignore_ascii_case("text/html")
                                    || value.eq_ignore_ascii_case("application/xhtml+xml")
                            }))
            }
            Namespace::Html | Namespace::Other => false,
        }
    }

    fn use_foreign(&self, token: &Token) -> bool {
        let (namespace, name) = self.adjusted();
        if namespace == Namespace::Html {
            return false;
        }
        if let Token::Start(tag) = token
            && namespace == Namespace::MathMl
        {
            if name == "annotation-xml" && tag.name == "svg" {
                return false;
            }
            if matches!(name, "mi" | "mo" | "mn" | "ms" | "mtext")
                && matches!(tag.name.as_str(), "mglyph" | "malignmark")
            {
                return true;
            }
        }
        !(self.integration_point() && matches!(token, Token::Start(_) | Token::Text(_)))
    }

    fn insertion_target(&self, id: NodeId) -> NodeId {
        if self.html_template(id)
            && let Some(&contents) = self.document.node(id).children.first()
            && matches!(self.document.node(contents).kind, NodeKind::Fragment)
        {
            return contents;
        }
        id
    }

    fn position(&self) -> (NodeId, Option<NodeId>) {
        self.position_at(self.current())
    }

    fn position_at(&self, current: NodeId) -> (NodeId, Option<NodeId>) {
        if self.foster
            && self.document.node(current).namespace() == Some(Namespace::Html)
            && table_element(self.name(current))
        {
            let table = self
                .open
                .iter()
                .rposition(|&id| self.html_element(id, "table"));
            let template = self.open.iter().rposition(|&id| self.html_template(id));
            if let Some(index) = template
                && table.is_none_or(|table| table < index)
            {
                return (self.insertion_target(self.open[index]), None);
            }
            if let Some(index) = table {
                let table = self.open[index];
                if let Some(parent) = self.document.node(table).parent {
                    return (parent, Some(table));
                }
                if let Some(index) = index.checked_sub(1) {
                    return (self.insertion_target(self.open[index]), None);
                }
            }
        }
        (self.insertion_target(current), None)
    }

    fn insert(&mut self, mut tag: Tag, namespace: Namespace, push: bool) -> NodeId {
        if namespace == Namespace::Svg {
            tag.name = svg_name(&tag.name).to_string();
            for attribute in &mut tag.attributes {
                attribute.name = svg_attribute(&attribute.name).to_string();
            }
        }
        if namespace == Namespace::MathMl {
            for attribute in &mut tag.attributes {
                if attribute.name == "definitionurl" {
                    attribute.name = "definitionURL".to_string();
                }
            }
        }
        if namespace != Namespace::Html {
            for attribute in &mut tag.attributes {
                attribute.namespace = match attribute.name.as_str() {
                    "xlink:actuate" | "xlink:arcrole" | "xlink:href" | "xlink:role"
                    | "xlink:show" | "xlink:title" | "xlink:type" => {
                        Some(AttributeNamespace::XLink)
                    }
                    "xml:lang" | "xml:space" => Some(AttributeNamespace::Xml),
                    "xmlns" | "xmlns:xlink" => Some(AttributeNamespace::Xmlns),
                    _ => None,
                };
            }
        }
        let (parent, before) = self.position();
        let kind = NodeKind::Element {
            namespace,
            name: tag.name,
            attributes: tag.attributes,
        };
        let node = if self.fragment.is_none() && self.foster && parent == Document::ROOT {
            self.document.create_node(kind)
        } else {
            self.document.insert(parent, before, kind)
        };
        if self.name(node) == "template" && namespace == Namespace::Html {
            self.document.insert(node, None, NodeKind::Fragment);
        }
        if push {
            self.open.push(node);
        }
        node
    }

    fn implicit(&mut self, name: &str) -> NodeId {
        self.insert(tag(name), Namespace::Html, true)
    }

    fn text(&mut self, value: &str) {
        let (parent, before) = self.position();
        if self.fragment.is_some() || parent != Document::ROOT {
            self.document.insert_text(parent, before, value);
        }
    }

    fn comment(&mut self, value: String, parent: NodeId) {
        self.document.insert(
            self.insertion_target(parent),
            None,
            NodeKind::Comment(value),
        );
    }

    fn merge_attributes(&mut self, node: NodeId, attributes: Vec<Attribute>) {
        if let NodeKind::Element {
            attributes: current,
            ..
        } = &mut self.document.nodes[node.index()].kind
        {
            for attribute in attributes {
                if !current
                    .iter()
                    .any(|previous| previous.name == attribute.name)
                {
                    self.document.queries.clear_ids();
                    current.push(attribute);
                    self.document.revision += 1;
                }
            }
        }
    }

    fn open_text(&mut self, tag: Tag, mode: TextMode) {
        self.tokenizer.set_text_mode(mode, &tag.name);
        self.insert(tag, Namespace::Html, true);
        self.text_return = self.mode;
        self.mode = Mode::Text;
    }

    fn scope_boundary(&self, id: NodeId, scope: Scope) -> bool {
        let name = self.name(id);
        let namespace = self.document.node(id).namespace();
        if matches!(scope, Scope::Table) {
            return namespace == Some(Namespace::Html)
                && matches!(name, "html" | "table" | "template");
        }
        match namespace {
            Some(Namespace::Html) => {
                matches!(
                    name,
                    "applet"
                        | "caption"
                        | "html"
                        | "table"
                        | "td"
                        | "th"
                        | "marquee"
                        | "object"
                        | "select"
                        | "template"
                ) || matches!(scope, Scope::Button) && name == "button"
                    || matches!(scope, Scope::ListItem) && matches!(name, "ol" | "ul")
            }
            Some(Namespace::MathMl) => {
                matches!(name, "mi" | "mo" | "mn" | "ms" | "mtext" | "annotation-xml")
            }
            Some(Namespace::Svg) => matches!(name, "foreignObject" | "desc" | "title"),
            Some(Namespace::Other) | None => false,
        }
    }

    fn in_scope(&self, scope: Scope, matches: impl Fn(NodeId) -> bool) -> Option<usize> {
        for (index, &id) in self.open.iter().enumerate().rev() {
            if matches(id) {
                return Some(index);
            }
            if self.scope_boundary(id, scope) {
                return None;
            }
        }
        None
    }

    fn find_open(&self, names: &[&str], scope: Scope) -> Option<usize> {
        self.in_scope(scope, |id| {
            self.document.node(id).namespace() == Some(Namespace::Html)
                && names.contains(&self.name(id))
        })
    }

    fn close(&mut self, names: &[&str], scope: Scope) -> bool {
        if let Some(index) = self.find_open(names, scope) {
            self.open.truncate(index);
            true
        } else {
            false
        }
    }

    fn close_with_implied(&mut self, names: &[&str], scope: Scope, except: &str) -> bool {
        let Some(index) = self.find_open(names, scope) else {
            return false;
        };
        self.implied(except);
        // Implied end tags may already have closed the matched node.
        self.open.truncate(index);
        true
    }

    fn implied(&mut self, except: &str) {
        while self.document.node(self.current()).namespace() == Some(Namespace::Html)
            && self.current_name() != except
            && matches!(
                self.current_name(),
                "dd" | "dt" | "li" | "optgroup" | "option" | "p" | "rb" | "rp" | "rt" | "rtc"
            )
        {
            self.open.pop();
        }
    }

    fn close_p(&mut self) {
        self.close_with_implied(&["p"], Scope::Button, "p");
    }

    fn reconstruct_formatting(&mut self) {
        let first = self
            .formatting
            .iter()
            .rposition(|entry| {
                entry
                    .as_ref()
                    .is_none_or(|entry| self.open.contains(&entry.node))
            })
            .map_or(0, |index| index + 1);
        for index in first..self.formatting.len() {
            let token = self.formatting[index].as_ref().unwrap().token.clone();
            let fresh = self.insert(token, Namespace::Html, true);
            self.formatting[index].as_mut().unwrap().node = fresh;
        }
    }

    fn clear_formatting(&mut self) {
        while let Some(Some(_)) = self.formatting.pop() {}
    }

    fn add_formatting(&mut self, token: Tag) {
        let matches = self
            .formatting
            .iter()
            .enumerate()
            .rev()
            .take_while(|(_, item)| item.is_some())
            .filter_map(|(index, previous)| {
                let previous = &previous.as_ref().unwrap().token;
                (previous.name == token.name
                    && previous.attributes.len() == token.attributes.len()
                    && previous
                        .attributes
                        .iter()
                        .all(|attribute| token.attributes.contains(attribute)))
                .then_some(index)
            })
            .nth(2);
        if let Some(index) = matches {
            self.formatting.remove(index);
        }
        let node = self.insert(token.clone(), Namespace::Html, true);
        self.formatting.push(Some(FormattingEntry { node, token }));
    }

    fn close_any(&mut self, name: &str) {
        for index in (0..self.open.len()).rev() {
            let node = self.open[index];
            if self.html_element(node, name) {
                self.implied(name);
                self.open.truncate(index);
                break;
            }
            if self.is_special(node) {
                break;
            }
        }
    }

    fn is_special(&self, node: NodeId) -> bool {
        match self.document.node(node).namespace() {
            Some(Namespace::Html) => special(self.name(node)),
            Some(Namespace::MathMl) => matches!(
                self.name(node),
                "mi" | "mo" | "mn" | "ms" | "mtext" | "annotation-xml"
            ),
            Some(Namespace::Svg) => matches!(self.name(node), "foreignObject" | "desc" | "title"),
            Some(Namespace::Other) | None => false,
        }
    }

    fn last_formatting(&self, name: &str) -> Option<usize> {
        self.formatting
            .iter()
            .rposition(|entry| entry.as_ref().is_none_or(|entry| entry.token.name == name))
            .filter(|&index| self.formatting[index].is_some())
    }

    fn close_formatting(&mut self, name: &str) {
        let current = self.current();
        if self.html_element(current, name)
            && !self
                .formatting
                .iter()
                .flatten()
                .any(|entry| entry.node == current)
        {
            self.open.pop();
            return;
        }
        for _ in 0..8 {
            let Some(entry) = self.last_formatting(name) else {
                self.close_any(name);
                return;
            };
            let element = self.formatting[entry].as_ref().unwrap().node;
            let Some(element_index) = self.open.iter().position(|&id| id == element) else {
                self.formatting.remove(entry);
                return;
            };
            if self.in_scope(Scope::Normal, |id| id == element).is_none() {
                return;
            }
            let Some((block_index, &block)) = self
                .open
                .iter()
                .enumerate()
                .skip(element_index + 1)
                .find(|&(_, &id)| self.is_special(id))
            else {
                self.open.truncate(element_index);
                self.formatting.remove(entry);
                return;
            };
            let ancestor = self.open[element_index - 1];
            let mut bookmark = entry;
            let mut last = block;
            for (step, index) in (element_index + 1..block_index).rev().enumerate() {
                let current = self.open[index];
                let mut active = self
                    .formatting
                    .iter()
                    .position(|entry| entry.as_ref().is_some_and(|entry| entry.node == current));
                if step >= 3
                    && let Some(position) = active.take()
                {
                    self.formatting.remove(position);
                    bookmark -= usize::from(position < bookmark);
                }
                let Some(active) = active else {
                    self.open.remove(index);
                    continue;
                };
                let cloned_entry = self.formatting[active].as_mut().unwrap();
                let clone = self.document.create_node(cloned_entry.element());
                self.open[index] = clone;
                cloned_entry.node = clone;
                if last == block {
                    bookmark = active + 1;
                }
                self.document.move_node(last, clone, None);
                last = clone;
            }
            let (parent, before) = self.position_at(ancestor);
            self.document.move_node(last, parent, before);

            let obsolete = self
                .formatting
                .iter()
                .position(|entry| entry.as_ref().is_some_and(|entry| entry.node == element))
                .unwrap();
            let mut entry = self.formatting.remove(obsolete).unwrap();
            let clone = self.document.create_node(entry.element());
            let children = std::mem::take(&mut self.document.nodes[block.index()].children);
            for &child in &children {
                self.document.nodes[child.index()].parent = Some(clone);
            }
            self.document.nodes[clone.index()].children = children;
            self.document.move_node(clone, block, None);

            bookmark -= usize::from(obsolete < bookmark);
            entry.node = clone;
            self.formatting.insert(bookmark, Some(entry));
            self.open.remove(element_index);
            let block = self.open.iter().position(|&id| id == block).unwrap();
            self.open.insert(block + 1, clone);
        }
    }

    fn reset_mode(&mut self) {
        self.mode = self
            .open
            .iter()
            .rev()
            .find_map(|&node| {
                let name = if node == Document::ROOT {
                    self.fragment
                        .filter(|context| context.namespace == Namespace::Html)?
                        .name
                } else {
                    if self.document.node(node).namespace() != Some(Namespace::Html) {
                        return None;
                    }
                    self.name(node)
                };
                Some(match name {
                    "td" | "th" if node != Document::ROOT => Mode::Cell,
                    "tr" => Mode::Row,
                    "tbody" | "thead" | "tfoot" => Mode::TableBody,
                    "caption" => Mode::Caption,
                    "colgroup" => Mode::ColumnGroup,
                    "table" => Mode::Table,
                    "head" if node != Document::ROOT => Mode::Head,
                    "body" => Mode::Body,
                    "frameset" => Mode::Frameset,
                    "template" => *self.templates.last().unwrap_or(&Mode::Template),
                    "html" if self.head.is_none() => Mode::BeforeHead,
                    "html" => Mode::AfterHead,
                    _ => return None,
                })
            })
            .unwrap_or(Mode::Body);
    }

    fn process(&mut self, mut token: Token) {
        if std::mem::take(&mut self.skip_newline)
            && let Token::Text(text) = &mut token
            && text.starts_with('\n')
        {
            text.remove(0);
        }
        if let Token::Text(value) = &token
            && matches!(self.mode, Mode::Table | Mode::TableBody | Mode::Row)
            && !self.foreign()
            && table_element(self.current_name())
        {
            self.table_text
                .extend(value.chars().filter(|&ch| ch != '\0'));
            return;
        }
        self.flush_table_text();
        loop {
            if let Token::ProcessingInstruction { target, data } = token {
                let parent = match self.mode {
                    Mode::Initial
                    | Mode::BeforeHtml
                    | Mode::AfterAfterBody
                    | Mode::AfterAfterFrameset => Document::ROOT,
                    Mode::AfterBody => self.open[0],
                    _ => self.current(),
                };
                self.document.insert(
                    self.insertion_target(parent),
                    None,
                    NodeKind::ProcessingInstruction { target, data },
                );
                return;
            }
            if self.mode != Mode::Text && self.use_foreign(&token) && self.process_foreign(&token) {
                return;
            }
            if self.mode != Mode::Text && matches!(&token, Token::End(name) if name == "template") {
                self.close_template();
                return;
            }
            match self.mode {
                Mode::Initial => match token {
                    Token::Comment(value) => return self.comment(value, Document::ROOT),
                    Token::Text(ref value) if value.chars().all(html_space) => return,
                    Token::Doctype {
                        name,
                        public_id,
                        system_id,
                        force_quirks,
                    } => {
                        if !self.srcdoc {
                            let mode = doctype::mode(
                                &name,
                                public_id.as_deref(),
                                system_id.as_deref(),
                                force_quirks,
                            );
                            self.document.quirks_mode = mode == doctype::Mode::Quirks;
                            self.document.limited_quirks_mode =
                                mode == doctype::Mode::LimitedQuirks;
                        }
                        self.document.insert(
                            Document::ROOT,
                            None,
                            NodeKind::Doctype {
                                name,
                                public_id,
                                system_id,
                            },
                        );
                        self.mode = Mode::BeforeHtml;
                        return;
                    }
                    _ => {
                        self.document.quirks_mode = !self.srcdoc;
                        self.mode = Mode::BeforeHtml;
                    }
                },
                Mode::BeforeHtml => match token {
                    Token::Comment(value) => return self.comment(value, Document::ROOT),
                    Token::Text(ref value) if value.chars().all(html_space) => return,
                    Token::Start(tag) if tag.name == "html" => {
                        self.insert(tag, Namespace::Html, true);
                        self.mode = Mode::BeforeHead;
                        return;
                    }
                    Token::Doctype { .. } => return,
                    Token::End(ref name)
                        if !matches!(name.as_str(), "head" | "body" | "html" | "br") =>
                    {
                        return;
                    }
                    _ => {
                        if let Token::Text(ref mut value) = token {
                            trim_leading(value);
                        }
                        self.implicit("html");
                        self.mode = Mode::BeforeHead;
                    }
                },
                Mode::BeforeHead => match token {
                    Token::Text(ref value) if value.chars().all(html_space) => return,
                    Token::Comment(value) => return self.comment(value, self.current()),
                    Token::Doctype { .. } => return,
                    Token::Start(tag) if tag.name == "head" => {
                        self.head = Some(self.insert(tag, Namespace::Html, true));
                        self.mode = Mode::Head;
                        return;
                    }
                    Token::Start(tag) if tag.name == "html" => return self.body(Token::Start(tag)),
                    Token::End(ref name)
                        if !matches!(name.as_str(), "head" | "body" | "html" | "br") =>
                    {
                        return;
                    }
                    _ => {
                        if let Token::Text(ref mut value) = token {
                            trim_leading(value);
                        }
                        self.head = Some(self.implicit("head"));
                        self.mode = Mode::Head;
                    }
                },
                Mode::Head => match token {
                    Token::Text(ref mut value) => {
                        let start = value.len() - value.trim_start_matches(html_space).len();
                        self.text(&value[..start]);
                        value.drain(..start);
                        if value.is_empty() {
                            return;
                        }
                        self.open.pop();
                        self.mode = Mode::AfterHead;
                    }
                    Token::Comment(value) => return self.comment(value, self.current()),
                    Token::Doctype { .. } => return,
                    Token::Start(tag) if HEAD_TAGS.contains(&tag.name.as_str()) => {
                        return self.head_tag(tag);
                    }
                    Token::Start(tag) if tag.name == "noscript" => {
                        if self.scripting {
                            self.open_text(tag, TextMode::Raw);
                        } else {
                            self.insert(tag, Namespace::Html, true);
                            self.mode = Mode::HeadNoscript;
                        }
                        return;
                    }
                    Token::Start(tag) if tag.name == "html" => return self.body(Token::Start(tag)),
                    Token::Start(ref tag) if tag.name == "head" => return,
                    Token::End(ref name)
                        if !matches!(name.as_str(), "head" | "body" | "html" | "br") =>
                    {
                        return;
                    }
                    Token::End(ref name) if name == "head" => {
                        self.open.pop();
                        self.mode = Mode::AfterHead;
                        return;
                    }
                    _ => {
                        self.open.pop();
                        self.mode = Mode::AfterHead;
                    }
                },
                Mode::HeadNoscript => match token {
                    Token::Text(ref value) if value.chars().all(html_space) => {
                        return self.text(value);
                    }
                    Token::Comment(value) => return self.comment(value, self.current()),
                    Token::Doctype { .. } => return,
                    Token::Start(tag) if tag.name == "html" => return self.body(Token::Start(tag)),
                    Token::Start(tag)
                        if matches!(
                            tag.name.as_str(),
                            "basefont" | "bgsound" | "link" | "meta" | "noframes" | "style"
                        ) =>
                    {
                        return self.head_tag(tag);
                    }
                    Token::Start(ref tag) if matches!(tag.name.as_str(), "head" | "noscript") => {
                        return;
                    }
                    Token::End(ref name) if name == "noscript" => {
                        self.open.pop();
                        self.mode = Mode::Head;
                        return;
                    }
                    Token::End(ref name) if name != "br" => return,
                    _ => {
                        self.open.pop();
                        self.mode = Mode::Head;
                    }
                },
                Mode::AfterHead => match token {
                    Token::Text(ref mut value) => {
                        let start = value.len() - value.trim_start_matches(html_space).len();
                        self.text(&value[..start]);
                        value.drain(..start);
                        if value.is_empty() {
                            return;
                        }
                        self.implicit("body");
                        self.frameset_ok = true;
                        self.mode = Mode::Body;
                    }
                    Token::Comment(value) => return self.comment(value, self.current()),
                    Token::Doctype { .. } => return,
                    Token::Start(tag) if tag.name == "body" => {
                        self.insert(tag, Namespace::Html, true);
                        self.mode = Mode::Body;
                        self.frameset_ok = false;
                        return;
                    }
                    Token::Start(tag) if tag.name == "frameset" => {
                        self.insert(tag, Namespace::Html, true);
                        self.mode = Mode::Frameset;
                        return;
                    }
                    Token::Start(tag) if tag.name == "html" => return self.body(Token::Start(tag)),
                    Token::Start(ref tag) if tag.name == "head" => return,
                    Token::Start(tag) if HEAD_TAGS.contains(&tag.name.as_str()) => {
                        self.open.push(self.head.unwrap());
                        self.head_tag(tag);
                        let head_index = self
                            .open
                            .iter()
                            .rposition(|&id| Some(id) == self.head)
                            .unwrap();
                        self.open.remove(head_index);
                        return;
                    }
                    Token::End(ref name) if !matches!(name.as_str(), "body" | "html" | "br") => {
                        return;
                    }
                    _ => {
                        self.implicit("body");
                        self.frameset_ok = true;
                        self.mode = Mode::Body;
                    }
                },
                Mode::Body => return self.body(token),
                Mode::Text => match token {
                    Token::Text(value) => return self.text(&value),
                    Token::End(_) => {
                        self.open.pop();
                        self.mode = self.text_return;
                        return;
                    }
                    _ => return,
                },
                Mode::Table
                | Mode::TableBody
                | Mode::Row
                | Mode::Cell
                | Mode::Caption
                | Mode::ColumnGroup => match self.table(token) {
                    None => return,
                    Some(reprocess) => token = reprocess,
                },
                Mode::Template => match token {
                    Token::Start(tag) if HEAD_TAGS.contains(&tag.name.as_str()) => {
                        return self.head_tag(tag);
                    }
                    Token::Start(ref tag) => {
                        self.mode = match tag.name.as_str() {
                            "caption" | "colgroup" | "tbody" | "tfoot" | "thead" => Mode::Table,
                            "col" => Mode::ColumnGroup,
                            "tr" => Mode::TableBody,
                            "td" | "th" => Mode::Row,
                            _ => Mode::Body,
                        };
                        *self.templates.last_mut().unwrap() = self.mode;
                    }
                    Token::End(_) => return,
                    token => return self.body(token),
                },
                Mode::Frameset | Mode::AfterFrameset | Mode::AfterAfterFrameset => {
                    return self.frameset(token);
                }
                Mode::AfterBody | Mode::AfterAfterBody => match token {
                    Token::Text(ref value) if value.chars().all(html_space) => {
                        return self.body(token);
                    }
                    Token::Comment(value) => {
                        let parent = if self.mode == Mode::AfterBody {
                            self.open[0]
                        } else {
                            Document::ROOT
                        };
                        return self.comment(value, parent);
                    }
                    Token::Doctype { .. } => return,
                    Token::End(ref name) if name == "html" && self.mode == Mode::AfterBody => {
                        self.mode = Mode::AfterAfterBody;
                        return;
                    }
                    Token::Start(ref tag) if tag.name == "html" => return self.body(token),
                    _ => self.mode = Mode::Body,
                },
            }
        }
    }

    fn flush_table_text(&mut self) {
        if self.table_text.is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.table_text);
        if text.chars().all(html_space) {
            self.text(&text);
        } else {
            let previous = std::mem::replace(&mut self.foster, true);
            self.body(Token::Text(text));
            self.foster = previous;
        }
    }

    fn frameset(&mut self, token: Token) {
        match token {
            Token::Comment(text) => {
                let parent = if self.mode == Mode::AfterAfterFrameset {
                    Document::ROOT
                } else {
                    self.current()
                };
                self.comment(text, parent);
            }
            Token::Text(text) => {
                let whitespace = text
                    .chars()
                    .filter(|&ch| html_space(ch))
                    .collect::<String>();
                self.text(&whitespace);
            }
            Token::Start(tag) if tag.name == "html" => self.body(Token::Start(tag)),
            Token::Start(tag) if tag.name == "noframes" => self.head_tag(tag),
            Token::Start(tag)
                if self.mode == Mode::Frameset
                    && matches!(tag.name.as_str(), "frameset" | "frame") =>
            {
                let push = tag.name == "frameset";
                self.insert(tag, Namespace::Html, push);
            }
            Token::End(name)
                if self.mode == Mode::Frameset
                    && name == "frameset"
                    && self.current_name() == "frameset" =>
            {
                self.open.pop();
                if self.fragment.is_none() && self.current_name() != "frameset" {
                    self.mode = Mode::AfterFrameset;
                }
            }
            Token::End(name) if self.mode == Mode::AfterFrameset && name == "html" => {
                self.mode = Mode::AfterAfterFrameset;
            }
            _ => {}
        }
    }

    fn head_tag(&mut self, tag: Tag) {
        match tag.name.as_str() {
            "title" => self.open_text(tag, TextMode::Rcdata),
            "script" => self.open_text(tag, TextMode::Script),
            "style" | "noframes" => self.open_text(tag, TextMode::Raw),
            "noscript" if self.scripting => self.open_text(tag, TextMode::Raw),
            "template" => {
                self.insert(tag, Namespace::Html, true);
                self.formatting.push(None);
                self.templates.push(Mode::Template);
                self.frameset_ok = false;
                self.mode = Mode::Template;
            }
            _ => {
                self.insert(tag, Namespace::Html, false);
            }
        }
    }

    fn close_template(&mut self) {
        if let Some(index) = self.open.iter().rposition(|&id| self.html_template(id)) {
            self.open.truncate(index);
            self.clear_formatting();
            self.templates.pop();
            self.reset_mode();
        }
    }

    fn html_element(&self, id: NodeId, name: &str) -> bool {
        self.name(id) == name && self.document.node(id).namespace() == Some(Namespace::Html)
    }

    fn html_template(&self, id: NodeId) -> bool {
        self.html_element(id, "template")
    }

    fn select_fragment(&self) -> bool {
        self.fragment
            .is_some_and(|context| context.namespace == Namespace::Html && context.name == "select")
    }

    fn parsing_template_contents(&self) -> bool {
        !self.templates.is_empty()
    }

    fn body(&mut self, token: Token) {
        match token {
            Token::Text(mut value) => {
                value.retain(|ch| ch != '\0');
                if !value.is_empty() {
                    self.frameset_ok &= value.chars().all(html_space);
                    self.reconstruct_formatting();
                    self.text(&value);
                }
            }
            Token::Comment(value) => self.comment(value, self.current()),
            Token::Start(tag) => self.body_start(tag),
            Token::End(name) => self.body_end(&name),
            Token::Doctype { .. } | Token::ProcessingInstruction { .. } => {}
        }
    }

    fn body_start(&mut self, mut tag: Tag) {
        let name = tag.name.as_str();
        if self.select_fragment() && matches!(name, "input" | "select") {
            return;
        }
        if matches!(
            name,
            "applet"
                | "area"
                | "br"
                | "button"
                | "dd"
                | "dt"
                | "embed"
                | "hr"
                | "iframe"
                | "image"
                | "img"
                | "keygen"
                | "li"
                | "listing"
                | "marquee"
                | "object"
                | "plaintext"
                | "pre"
                | "select"
                | "table"
                | "textarea"
                | "wbr"
                | "xmp"
        ) || (name == "input"
            && !tag
                .attributes
                .iter()
                .any(|attr| attr.name == "type" && attr.value.eq_ignore_ascii_case("hidden")))
        {
            self.frameset_ok = false;
        }
        if name == "html" {
            if !self.parsing_template_contents() {
                self.merge_attributes(self.open[0], tag.attributes);
            }
        } else if name == "body" {
            if !self.templates.is_empty() {
                return;
            }
            if let Some(&body) = self.open.get(1).filter(|&&node| self.name(node) == "body") {
                self.frameset_ok = false;
                self.merge_attributes(body, tag.attributes);
            }
        } else if HEAD_TAGS.contains(&name) {
            self.head_tag(tag);
        } else if name == "frameset" {
            if self.frameset_ok
                && self.templates.is_empty()
                && self.fragment.is_none()
                && let Some(&body) = self.open.get(1).filter(|&&node| self.name(node) == "body")
            {
                self.document.detach(body);
                self.open.truncate(1);
                self.insert(tag, Namespace::Html, true);
                self.mode = Mode::Frameset;
            }
        } else if name == "head" || separate_in_cell(name) || name == "frame" {
        } else if matches!(name, "rb" | "rtc" | "rp" | "rt") {
            if self.find_open(&["ruby"], Scope::Normal).is_some() {
                self.implied(if matches!(name, "rp" | "rt") {
                    "rtc"
                } else {
                    ""
                });
            }
            self.insert(tag, Namespace::Html, true);
        } else if BLOCK.contains(&name) || HEADINGS.contains(&name) {
            self.close_p();
            if HEADINGS.contains(&name) && HEADINGS.contains(&self.current_name()) {
                self.open.pop();
            }
            self.insert(tag, Namespace::Html, true);
        } else if matches!(name, "li" | "dd" | "dt") {
            self.close_previous_list_entry(name);
            self.close_p();
            self.insert(tag, Namespace::Html, true);
        } else if name == "form" {
            if self.form.is_none() || self.parsing_template_contents() {
                self.close_p();
                let form = self.insert(tag, Namespace::Html, true);
                if !self.parsing_template_contents() {
                    self.form = Some(form);
                }
            }
        } else if matches!(name, "pre" | "listing") {
            self.close_p();
            self.insert(tag, Namespace::Html, true);
            self.skip_newline = true;
        } else if name == "plaintext" {
            self.close_p();
            self.insert(tag, Namespace::Html, true);
            self.tokenizer.set_text_mode(TextMode::Plaintext, "");
        } else if name == "textarea" {
            self.open_text(tag, TextMode::Rcdata);
            self.skip_newline = true;
        } else if matches!(name, "iframe" | "xmp" | "noembed")
            || (name == "noscript" && self.scripting)
        {
            if name == "xmp" {
                self.close_p();
                self.reconstruct_formatting();
            }
            self.open_text(tag, TextMode::Raw);
        } else if name == "table" {
            if !self.document.quirks_mode {
                self.close_p();
            }
            self.insert(tag, Namespace::Html, true);
            self.mode = Mode::Table;
        } else if name == "select" {
            if !self.close(&["select"], Scope::Normal) {
                self.reconstruct_formatting();
                self.insert(tag, Namespace::Html, true);
            }
        } else if name == "input" {
            self.close(&["select"], Scope::Normal);
            self.reconstruct_formatting();
            self.insert(tag, Namespace::Html, false);
        } else if matches!(name, "option" | "optgroup") {
            if self.find_open(&["select"], Scope::Normal).is_some() {
                self.implied(if name == "option" { "optgroup" } else { "" });
            } else if self.html_element(self.current(), "option") {
                self.open.pop();
            }
            self.reconstruct_formatting();
            self.insert(tag, Namespace::Html, true);
        } else if name == "button" {
            self.close_with_implied(&["button"], Scope::Normal, "");
            self.reconstruct_formatting();
            self.insert(tag, Namespace::Html, true);
        } else if FORMATTING.contains(&name) {
            if name == "a"
                && let Some(entry) = self.last_formatting("a")
            {
                let original = self.formatting[entry].as_ref().unwrap().node;
                self.close_formatting(name);
                self.open.retain(|&id| id != original);
                self.formatting
                    .retain(|entry| entry.as_ref().is_none_or(|entry| entry.node != original));
            }
            self.reconstruct_formatting();
            if name == "nobr" && self.find_open(&["nobr"], Scope::Normal).is_some() {
                self.close_formatting(name);
                self.reconstruct_formatting();
            }
            self.add_formatting(tag);
        } else if matches!(name, "applet" | "marquee" | "object") {
            self.reconstruct_formatting();
            self.insert(tag, Namespace::Html, true);
            self.formatting.push(None);
        } else if matches!(name, "svg" | "math") {
            let namespace = if name == "svg" {
                Namespace::Svg
            } else {
                Namespace::MathMl
            };
            self.reconstruct_formatting();
            let push = !tag.self_closing;
            self.insert(tag, namespace, push);
        } else if name == "hr" {
            self.close_p();
            if self.find_open(&["select"], Scope::Normal).is_some() {
                self.implied("");
            }
            self.insert(tag, Namespace::Html, false);
        } else if matches!(name, "param" | "source" | "track") {
            self.insert(tag, Namespace::Html, false);
        } else {
            if name == "image" {
                tag.name = "img".to_string();
            }
            self.reconstruct_formatting();
            let push = !VOID.contains(&tag.name.as_str());
            self.insert(tag, Namespace::Html, push);
        }
    }

    fn close_previous_list_entry(&mut self, name: &str) {
        let entries = if name == "li" {
            &["li"][..]
        } else {
            &["dd", "dt"]
        };
        for index in (0..self.open.len()).rev() {
            let node = self.open[index];
            if entries.iter().any(|entry| self.html_element(node, entry)) {
                self.implied(self.name(node).to_owned().as_str());
                self.open.truncate(index);
                return;
            }
            if self.is_special(node)
                && !["address", "div", "p"]
                    .iter()
                    .any(|entry| self.html_element(node, entry))
            {
                return;
            }
        }
    }

    fn body_end(&mut self, name: &str) {
        if matches!(name, "body" | "html") {
            if !self.templates.is_empty() {
                return;
            }
            if self.find_open(&["body"], Scope::Normal).is_some() {
                self.mode = if name == "body" {
                    Mode::AfterBody
                } else {
                    Mode::AfterAfterBody
                };
            }
        } else if name == "form" {
            if self.parsing_template_contents() {
                self.close_with_implied(&["form"], Scope::Normal, "");
            } else if let Some(node) = self.form.take()
                && let Some(index) = self.in_scope(Scope::Normal, |id| id == node)
            {
                self.implied("");
                self.open.remove(index);
            }
        } else if name == "p" {
            if self.find_open(&["p"], Scope::Button).is_none() {
                self.implicit("p");
            }
            self.close_p();
        } else if FORMATTING.contains(&name) {
            self.close_formatting(name);
        } else if matches!(name, "applet" | "marquee" | "object") {
            if self.close_with_implied(&[name], Scope::Normal, "") {
                self.clear_formatting();
            }
        } else if name == "br" {
            self.body_start(tag("br"));
        } else if HEADINGS.contains(&name) {
            self.close_with_implied(HEADINGS, Scope::Normal, "");
        } else if name == "li" {
            self.close_with_implied(&[name], Scope::ListItem, name);
        } else if matches!(name, "dd" | "dt") {
            self.close_with_implied(&[name], Scope::Normal, name);
        } else if BLOCK.contains(&name) || matches!(name, "select" | "pre" | "listing" | "button") {
            self.close_with_implied(&[name], Scope::Normal, "");
        } else {
            self.close_any(name);
        }
    }

    fn table(&mut self, token: Token) -> Option<Token> {
        let start = match &token {
            Token::Start(tag) => tag.name.as_str(),
            _ => "",
        };
        let end = match &token {
            Token::End(name) => name.as_str(),
            _ => "",
        };
        match self.mode {
            Mode::Table => match token {
                Token::Text(ref value)
                    if !self.foreign()
                        && table_element(self.current_name())
                        && value.chars().all(html_space) =>
                {
                    self.text(value);
                }
                Token::Start(tag)
                    if start == "caption"
                        || start == "colgroup"
                        || matches!(start, "tbody" | "tfoot" | "thead") =>
                {
                    self.clear_to(&["table", "template", "html"]);
                    self.mode = match tag.name.as_str() {
                        "caption" => {
                            self.formatting.push(None);
                            Mode::Caption
                        }
                        "colgroup" => Mode::ColumnGroup,
                        _ => Mode::TableBody,
                    };
                    self.insert(tag, Namespace::Html, true);
                }
                Token::Start(_) if start == "col" => {
                    self.clear_to(&["table", "template", "html"]);
                    self.implicit("colgroup");
                    self.mode = Mode::ColumnGroup;
                    return Some(token);
                }
                Token::Start(_) if matches!(start, "td" | "th" | "tr") => {
                    self.clear_to(&["table", "template", "html"]);
                    self.implicit("tbody");
                    self.mode = Mode::TableBody;
                    return Some(token);
                }
                Token::Start(_) if start == "table" => {
                    if self.close(&["table"], Scope::Table) {
                        self.reset_mode();
                        return Some(token);
                    }
                }
                Token::End(_) if end == "table" => {
                    if self.close(&["table"], Scope::Table) {
                        self.reset_mode();
                    }
                }
                Token::End(_)
                    if matches!(
                        end,
                        "body"
                            | "caption"
                            | "col"
                            | "colgroup"
                            | "html"
                            | "tbody"
                            | "td"
                            | "tfoot"
                            | "th"
                            | "thead"
                            | "tr"
                    ) => {}
                Token::Start(tag)
                    if start == "input"
                        && tag.attributes.iter().any(|attr| {
                            attr.name == "type" && attr.value.eq_ignore_ascii_case("hidden")
                        }) =>
                {
                    self.insert(tag, Namespace::Html, false);
                }
                Token::Start(tag) if start == "form" => {
                    if self.form.is_none() || self.parsing_template_contents() {
                        let form = self.insert(tag, Namespace::Html, false);
                        if !self.parsing_template_contents() {
                            self.form = Some(form);
                        }
                    }
                }
                Token::Start(tag) if matches!(start, "style" | "script" | "template") => {
                    self.head_tag(tag)
                }
                Token::Comment(value) => self.comment(value, self.current()),
                Token::Doctype { .. } => {}
                token => {
                    self.foster = true;
                    self.body(token);
                    self.foster = false;
                }
            },
            Mode::TableBody => {
                if start == "tr" {
                    self.clear_to(&["tbody", "thead", "tfoot", "template", "html"]);
                    let Token::Start(tag) = token else {
                        unreachable!()
                    };
                    self.insert(tag, Namespace::Html, true);
                    self.mode = Mode::Row;
                } else if matches!(start, "td" | "th") {
                    self.clear_to(&["tbody", "thead", "tfoot", "template", "html"]);
                    self.implicit("tr");
                    self.mode = Mode::Row;
                    return Some(token);
                } else if matches!(end, "tbody" | "thead" | "tfoot") {
                    if self.close(&[end], Scope::Table) {
                        self.mode = Mode::Table;
                    }
                } else if matches!(
                    start,
                    "caption" | "col" | "colgroup" | "tbody" | "tfoot" | "thead"
                ) || end == "table"
                {
                    if self.close(&["tbody", "thead", "tfoot"], Scope::Table) {
                        self.mode = Mode::Table;
                        return Some(token);
                    }
                } else if !matches!(
                    end,
                    "body" | "caption" | "col" | "colgroup" | "html" | "td" | "th" | "tr"
                ) {
                    return self.delegate_table(Mode::Table, token);
                }
            }
            Mode::Row => {
                if matches!(start, "td" | "th") {
                    self.clear_to(&["tr", "template", "html"]);
                    let Token::Start(tag) = token else {
                        unreachable!()
                    };
                    self.insert(tag, Namespace::Html, true);
                    self.formatting.push(None);
                    self.mode = Mode::Cell;
                } else if end == "tr" {
                    if self.close(&["tr"], Scope::Table) {
                        self.mode = Mode::TableBody;
                    }
                } else if matches!(
                    start,
                    "caption" | "col" | "colgroup" | "tbody" | "tfoot" | "thead" | "tr"
                ) || end == "table"
                    || (matches!(end, "tbody" | "tfoot" | "thead")
                        && self.find_open(&[end], Scope::Table).is_some())
                {
                    if self.close(&["tr"], Scope::Table) {
                        self.mode = Mode::TableBody;
                        return Some(token);
                    }
                } else if !matches!(
                    end,
                    "body" | "caption" | "col" | "colgroup" | "html" | "td" | "th"
                ) {
                    return self.delegate_table(Mode::Table, token);
                }
            }
            Mode::Cell => {
                if matches!(end, "td" | "th") {
                    self.close_cell(&[end]);
                } else if separate_in_cell(start)
                    || (matches!(end, "table" | "tbody" | "tfoot" | "thead" | "tr")
                        && self.find_open(&[end], Scope::Table).is_some())
                {
                    if self.close_cell(&["td", "th"]) {
                        return Some(token);
                    }
                } else if !matches!(end, "body" | "caption" | "col" | "colgroup" | "html") {
                    self.body(token);
                }
            }
            Mode::Caption => {
                if end == "caption" || separate_in_cell(start) || end == "table" {
                    if self.close(&["caption"], Scope::Table) {
                        self.clear_formatting();
                        self.mode = Mode::Table;
                        if end != "caption" {
                            return Some(token);
                        }
                    }
                } else if !matches!(
                    end,
                    "body"
                        | "col"
                        | "colgroup"
                        | "html"
                        | "tbody"
                        | "td"
                        | "tfoot"
                        | "th"
                        | "thead"
                        | "tr"
                ) {
                    self.body(token);
                }
            }
            Mode::ColumnGroup => match token {
                Token::Comment(value) => self.comment(value, self.current()),
                Token::Text(mut value) => {
                    let whitespace = value.len() - value.trim_start_matches(html_space).len();
                    self.text(&value[..whitespace]);
                    if whitespace != value.len() && self.html_element(self.current(), "colgroup") {
                        value.drain(..whitespace);
                        self.open.pop();
                        self.mode = Mode::Table;
                        return Some(Token::Text(value));
                    }
                }
                Token::Start(tag) if start == "col" => {
                    self.insert(tag, Namespace::Html, false);
                }
                Token::Start(tag) if start == "template" => self.head_tag(tag),
                Token::Start(tag) if start == "html" => self.body_start(tag),
                Token::Doctype { .. } => {}
                Token::End(_) if end == "col" => {}
                Token::End(_) if end == "colgroup" && self.current_name() == "colgroup" => {
                    self.open.pop();
                    self.mode = Mode::Table;
                }
                token if self.current_name() == "colgroup" => {
                    self.open.pop();
                    self.mode = Mode::Table;
                    return Some(token);
                }
                _ => {}
            },
            _ => unreachable!(),
        }
        None
    }

    fn delegate_table(&mut self, mode: Mode, token: Token) -> Option<Token> {
        let previous = self.mode;
        self.mode = mode;
        let result = self.table(token);
        if result.is_none() {
            if self.mode == mode {
                self.mode = previous;
            } else if self.mode == Mode::Text && self.text_return == mode {
                self.text_return = previous;
            }
        }
        result
    }

    fn clear_to(&mut self, names: &[&str]) {
        while self.current() != Document::ROOT
            && !names
                .iter()
                .any(|name| self.html_element(self.current(), name))
        {
            self.open.pop();
        }
    }

    fn close_cell(&mut self, names: &[&str]) -> bool {
        if self.close_with_implied(names, Scope::Table, "") {
            self.clear_formatting();
            self.mode = Mode::Row;
            true
        } else {
            false
        }
    }

    fn process_foreign(&mut self, token: &Token) -> bool {
        match token {
            Token::Text(value) => {
                self.frameset_ok &= value.chars().all(|ch| ch == '\0' || html_space(ch));
                self.text(&value.replace('\0', "\u{fffd}"));
            }
            Token::Comment(value) => self.comment(value.clone(), self.current()),
            Token::Doctype { .. } | Token::ProcessingInstruction { .. } => {}
            Token::Start(tag) => {
                const BREAKOUT: &[&str] = &[
                    "b",
                    "big",
                    "blockquote",
                    "body",
                    "br",
                    "center",
                    "code",
                    "dd",
                    "div",
                    "dl",
                    "dt",
                    "em",
                    "embed",
                    "h1",
                    "h2",
                    "h3",
                    "h4",
                    "h5",
                    "h6",
                    "head",
                    "hr",
                    "i",
                    "img",
                    "li",
                    "listing",
                    "menu",
                    "meta",
                    "nobr",
                    "ol",
                    "p",
                    "pre",
                    "ruby",
                    "s",
                    "small",
                    "span",
                    "strong",
                    "strike",
                    "sub",
                    "sup",
                    "table",
                    "tt",
                    "u",
                    "ul",
                    "var",
                ];
                if BREAKOUT.contains(&tag.name.as_str())
                    || (tag.name == "font"
                        && tag
                            .attributes
                            .iter()
                            .any(|attr| matches!(attr.name.as_str(), "color" | "face" | "size")))
                {
                    while self.current() != Document::ROOT
                        && self.foreign()
                        && !self.integration_point()
                    {
                        self.open.pop();
                    }
                    return false;
                }
                let namespace = self.adjusted().0;
                self.insert(tag.clone(), namespace, !tag.self_closing);
            }
            Token::End(name) => {
                if matches!(name.as_str(), "br" | "p") {
                    while self.current() != Document::ROOT
                        && self.foreign()
                        && !self.integration_point()
                    {
                        self.open.pop();
                    }
                    return false;
                }
                for (index, &id) in self.open.iter().enumerate().rev() {
                    let node = self.document.node(id);
                    if node.namespace() == Some(Namespace::Html) {
                        return false;
                    }
                    if self.name(id).eq_ignore_ascii_case(name) {
                        self.open.truncate(index);
                        return true;
                    }
                }
            }
        }
        true
    }

    fn finish(mut self) -> Document {
        self.flush_table_text();
        if self.mode == Mode::Text {
            self.open.pop();
            self.mode = self.text_return;
        }
        if self.mode == Mode::HeadNoscript {
            self.open.pop();
            self.mode = Mode::Head;
        }
        while self.open.iter().any(|&id| self.html_template(id)) {
            self.close_template();
        }
        if self.mode == Mode::Initial {
            self.document.quirks_mode = !self.srcdoc;
            self.mode = Mode::BeforeHtml;
        }
        if self.mode == Mode::BeforeHtml {
            self.implicit("html");
            self.mode = Mode::BeforeHead;
        }
        if self.mode == Mode::BeforeHead {
            self.implicit("head");
            self.mode = Mode::Head;
        }
        if self.mode == Mode::Head {
            self.open.pop();
            self.mode = Mode::AfterHead;
        }
        if self.mode == Mode::AfterHead {
            self.implicit("body");
        }
        self.document.initialize_selected_contents();
        self.document
    }
}

#[derive(Clone, Copy)]
enum Scope {
    Normal,
    Button,
    ListItem,
    Table,
}

fn trim_leading(value: &mut String) {
    let start = value.len() - value.trim_start_matches(html_space).len();
    value.drain(..start);
}

fn special(name: &str) -> bool {
    BLOCK.contains(&name)
        || HEADINGS.contains(&name)
        || matches!(
            name,
            "applet"
                | "area"
                | "base"
                | "basefont"
                | "bgsound"
                | "body"
                | "br"
                | "button"
                | "caption"
                | "col"
                | "colgroup"
                | "dd"
                | "dt"
                | "embed"
                | "form"
                | "frame"
                | "frameset"
                | "head"
                | "hr"
                | "html"
                | "iframe"
                | "img"
                | "input"
                | "li"
                | "link"
                | "listing"
                | "marquee"
                | "meta"
                | "noembed"
                | "noframes"
                | "noscript"
                | "object"
                | "param"
                | "plaintext"
                | "pre"
                | "script"
                | "select"
                | "source"
                | "style"
                | "table"
                | "tbody"
                | "td"
                | "template"
                | "textarea"
                | "tfoot"
                | "th"
                | "thead"
                | "title"
                | "tr"
                | "track"
                | "wbr"
                | "xmp"
        )
}

fn svg_name(name: &str) -> &str {
    match name {
        "altglyph" => "altGlyph",
        "altglyphdef" => "altGlyphDef",
        "altglyphitem" => "altGlyphItem",
        "animatecolor" => "animateColor",
        "animatemotion" => "animateMotion",
        "animatetransform" => "animateTransform",
        "clippath" => "clipPath",
        "feblend" => "feBlend",
        "fecolormatrix" => "feColorMatrix",
        "fecomponenttransfer" => "feComponentTransfer",
        "fecomposite" => "feComposite",
        "feconvolvematrix" => "feConvolveMatrix",
        "fediffuselighting" => "feDiffuseLighting",
        "fedisplacementmap" => "feDisplacementMap",
        "fedistantlight" => "feDistantLight",
        "fedropshadow" => "feDropShadow",
        "feflood" => "feFlood",
        "fefunca" => "feFuncA",
        "fefuncb" => "feFuncB",
        "fefuncg" => "feFuncG",
        "fefuncr" => "feFuncR",
        "fegaussianblur" => "feGaussianBlur",
        "feimage" => "feImage",
        "femerge" => "feMerge",
        "femergenode" => "feMergeNode",
        "femorphology" => "feMorphology",
        "feoffset" => "feOffset",
        "fepointlight" => "fePointLight",
        "fespecularlighting" => "feSpecularLighting",
        "fespotlight" => "feSpotLight",
        "fetile" => "feTile",
        "feturbulence" => "feTurbulence",
        "foreignobject" => "foreignObject",
        "glyphref" => "glyphRef",
        "lineargradient" => "linearGradient",
        "radialgradient" => "radialGradient",
        "textpath" => "textPath",
        _ => name,
    }
}

fn svg_attribute(name: &str) -> &str {
    match name {
        "attributename" => "attributeName",
        "attributetype" => "attributeType",
        "basefrequency" => "baseFrequency",
        "baseprofile" => "baseProfile",
        "calcmode" => "calcMode",
        "clippathunits" => "clipPathUnits",
        "diffuseconstant" => "diffuseConstant",
        "edgemode" => "edgeMode",
        "filterunits" => "filterUnits",
        "glyphref" => "glyphRef",
        "gradienttransform" => "gradientTransform",
        "gradientunits" => "gradientUnits",
        "kernelmatrix" => "kernelMatrix",
        "kernelunitlength" => "kernelUnitLength",
        "keypoints" => "keyPoints",
        "keysplines" => "keySplines",
        "keytimes" => "keyTimes",
        "lengthadjust" => "lengthAdjust",
        "limitingconeangle" => "limitingConeAngle",
        "markerheight" => "markerHeight",
        "markerunits" => "markerUnits",
        "markerwidth" => "markerWidth",
        "maskcontentunits" => "maskContentUnits",
        "maskunits" => "maskUnits",
        "numoctaves" => "numOctaves",
        "pathlength" => "pathLength",
        "patterncontentunits" => "patternContentUnits",
        "patterntransform" => "patternTransform",
        "patternunits" => "patternUnits",
        "pointsatx" => "pointsAtX",
        "pointsaty" => "pointsAtY",
        "pointsatz" => "pointsAtZ",
        "preservealpha" => "preserveAlpha",
        "preserveaspectratio" => "preserveAspectRatio",
        "primitiveunits" => "primitiveUnits",
        "refx" => "refX",
        "refy" => "refY",
        "repeatcount" => "repeatCount",
        "repeatdur" => "repeatDur",
        "requiredextensions" => "requiredExtensions",
        "requiredfeatures" => "requiredFeatures",
        "specularconstant" => "specularConstant",
        "specularexponent" => "specularExponent",
        "spreadmethod" => "spreadMethod",
        "startoffset" => "startOffset",
        "stddeviation" => "stdDeviation",
        "stitchtiles" => "stitchTiles",
        "surfacescale" => "surfaceScale",
        "systemlanguage" => "systemLanguage",
        "tablevalues" => "tableValues",
        "targetx" => "targetX",
        "targety" => "targetY",
        "textlength" => "textLength",
        "viewbox" => "viewBox",
        "viewtarget" => "viewTarget",
        "xchannelselector" => "xChannelSelector",
        "ychannelselector" => "yChannelSelector",
        "zoomandpan" => "zoomAndPan",
        _ => name,
    }
}

#[cfg(test)]
#[test]
fn server_header_fallback_does_not_change_dom_or_cover_a_replacement() {
    let mut doc = parse(
        r#"<react-partial data-ssr="true"><div data-target="react-partial.reactRoot"><div data-color-mode="dark"><header>Links</header></div></div></react-partial>"#,
    );
    let headers = doc.server_headers();
    let (root, header) = headers[0];
    assert!(doc.header_fallback(&headers).is_none());
    doc.detach(header);
    let snapshot = doc.header_fallback(&headers).unwrap();
    assert_eq!(snapshot.text_content(root), "Links");
    assert!(doc.node(root).children.is_empty());
    doc.replace_text(root, "New links".into());
    assert!(doc.header_fallback(&headers).is_none());
}
