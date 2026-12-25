use super::scripts::ParseTask;
use crate::browser::script_policy::{ScriptAttributes, ScriptDigests, ScriptPolicy};

use super::{
    Error, ErrorKind, Fault, JsString, Limits, Native, ObjectId, ObjectKind, Realm, RuntimeResult,
    Value,
};
use crate::resources::Resources;
use crate::{
    browser::{
        LoadError,
        cookies::DocumentCookies,
        fetch::FetchContext,
        storage::Area,
        submission::{self, PreparedSubmission},
    },
    css::{Viewport, compile_selectors, supports_property, supports_text},
    html::{
        Attribute, AttributeNamespace, Document, FragmentContext, InsertPosition, Namespace,
        NodeId, NodeKind, TreeError,
        forms::{self, FormState, Input},
        parse_fragment, parse_with_initial_document,
    },
};

pub(super) mod animation;
pub(super) mod canvas;
pub(super) mod custom_elements;
mod document_all;
mod extension_worlds;
mod geometry;
mod handlers;
pub(super) mod image;
mod instruction;
mod interactions;
pub(super) mod intersection_observer;
mod motion_events;
pub(super) mod mutation_observer;
mod names;
pub(super) use names::valid_attribute_name;
use names::{valid_doctype_name, validate_attribute_namespace};
pub(super) mod parser;
pub(super) mod path2d;
mod platform;
mod position;
mod ranges;
pub(super) mod reflection;
mod rendered_text;
pub(super) mod resize_observer;
mod scroll;
mod svg;
pub(super) mod table;
mod text_geometry;
use crate::extensions::content_scripts::{ContentScripts, RunAt};
use crate::hash::{HashMap, HashSet};
use extension_worlds::Worlds;
pub(crate) use extension_worlds::{ExtensionRequestFilter, RequestDecision};
use position::POSITION_FLAGS;
use std::{cell::RefCell, rc::Rc, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DomMethod {
    LiveCursor,
    SplitText,
    Element,
    HtmlElement,
    Text,
    Comment,
    Node,
    Document,
    DocumentFragment,
    CreateDocumentFragment,
    CreateHtmlDocument,
    GetTitle,
    SetTitle,
    CreateComment,
    CloneNode,
    InsertBefore,
    MoveBefore,
    OptionConstructor,
    ReplaceChild,
    Append,
    Prepend,
    ReplaceChildren,
    Before,
    After,
    ReplaceWith,
    QuerySelectorAll,
    Matches,
    Closest,
    CollectionItem,
    CollectionNamedItem,
    Contains,
    LookupPrefix,
    LookupNamespaceUri,
    IsDefaultNamespace,
    IsEqualNode,
    CompareDocumentPosition,
    AttachShadow,
    GetRootNode,
    ShowDialog,
    ShowDialogModal,
    CloseDialog,

    GetElementById,
    GetElementsByName,
    GetElementsByTagName,
    GetElementsByClassName,
    GetElementsByTagNameNs,
    HasChildNodes,
    IsSameNode,
    Normalize,
    CreateProcessingInstruction,
    HasFeature,
    CreateDocumentType,
    CreateDocument,
    AdoptNode,
    SubstringData,
    AppendData,
    InsertData,
    DeleteData,
    ReplaceData,
    QuerySelector,
    OpenDocument,
    CloseDocument,
    Write,
    Writeln,
    CreateElement,
    CreateElementNs,
    CreateAttribute,
    CreateAttributeNs,
    CreateEvent,
    CreateTextNode,
    CreateCdataSection,
    GetAttribute,
    HasAttribute,
    SetAttribute,
    RemoveAttribute,
    GetAttributeNode,
    GetAttributeNodeNs,
    SetAttributeNode,
    GetAttributeNs,
    HasAttributeNs,
    SetAttributeNs,
    RemoveAttributeNs,
    RemoveAttributeNode,
    SetAttributeNodeNs,
    GetAttributeNames,
    HasAttributes,
    GetClientRects,
    ScrollIntoViewIfNeeded,
    CheckVisibility,
    ToggleAttribute,
    InsertAdjacentHtml,
    InsertAdjacentText,
    InsertAdjacentElement,
    AppendChild,
    RemoveChild,
    Remove,
    Click,
    Focus,
    Blur,
    CheckValidity,
    ReportValidity,
    SelectText,
    SetSelectionRange,
    SetCustomValidity,
    Submit,
    RequestSubmit,
    ResetForm,
    StepUp,
    StepDown,
    GetBoundingClientRect,
    ScrollIntoView,
    Scroll,
    ScrollTo,
    ScrollBy,
    ElementFromPoint,
    ElementsFromPoint,
    Animate,
    GetAnimations,
    XmlSerializer,
    SerializeHtml,
}

/// SVG interfaces with their parents and the elements that use them.
const SVG_INTERFACES: &[(&str, &str, &[&str])] = &[
    ("SVGGraphicsElement", "SVGElement", &[]),
    ("SVGGeometryElement", "SVGGraphicsElement", &[]),
    ("SVGPathElement", "SVGGeometryElement", &["path"]),
    ("SVGRectElement", "SVGGeometryElement", &["rect"]),
    ("SVGCircleElement", "SVGGeometryElement", &["circle"]),
    ("SVGEllipseElement", "SVGGeometryElement", &["ellipse"]),
    ("SVGLineElement", "SVGGeometryElement", &["line"]),
    ("SVGPolylineElement", "SVGGeometryElement", &["polyline"]),
    ("SVGPolygonElement", "SVGGeometryElement", &["polygon"]),
    ("SVGSVGElement", "SVGGraphicsElement", &["svg"]),
    ("SVGGElement", "SVGGraphicsElement", &["g"]),
    ("SVGDefsElement", "SVGGraphicsElement", &["defs"]),
    ("SVGSymbolElement", "SVGGraphicsElement", &["symbol"]),
    ("SVGUseElement", "SVGGraphicsElement", &["use"]),
    ("SVGImageElement", "SVGGraphicsElement", &["image"]),
    ("SVGSwitchElement", "SVGGraphicsElement", &["switch"]),
    ("SVGAElement", "SVGGraphicsElement", &["a"]),
    (
        "SVGForeignObjectElement",
        "SVGGraphicsElement",
        &["foreignObject"],
    ),
    ("SVGTextContentElement", "SVGGraphicsElement", &[]),
    ("SVGTextPositioningElement", "SVGTextContentElement", &[]),
    ("SVGTextElement", "SVGTextPositioningElement", &["text"]),
    ("SVGTSpanElement", "SVGTextPositioningElement", &["tspan"]),
    ("SVGTextPathElement", "SVGTextContentElement", &["textPath"]),
    ("SVGGradientElement", "SVGElement", &[]),
    (
        "SVGLinearGradientElement",
        "SVGGradientElement",
        &["linearGradient"],
    ),
    (
        "SVGRadialGradientElement",
        "SVGGradientElement",
        &["radialGradient"],
    ),
    ("SVGStopElement", "SVGElement", &["stop"]),
    ("SVGClipPathElement", "SVGElement", &["clipPath"]),
    ("SVGMaskElement", "SVGElement", &["mask"]),
    ("SVGPatternElement", "SVGElement", &["pattern"]),
    ("SVGMarkerElement", "SVGElement", &["marker"]),
    ("SVGFilterElement", "SVGElement", &["filter"]),
    ("SVGStyleElement", "SVGElement", &["style"]),
    ("SVGScriptElement", "SVGElement", &["script"]),
    ("SVGTitleElement", "SVGElement", &["title"]),
    ("SVGDescElement", "SVGElement", &["desc"]),
    ("SVGMetadataElement", "SVGElement", &["metadata"]),
];

impl DomMethod {
    fn name(self) -> &'static str {
        match self {
            Self::LiveCursor => "DOM cursor",
            Self::SplitText => "splitText",
            Self::Node => "Node",
            Self::Document => "Document",
            Self::Element => "Element",
            Self::HtmlElement => "HTMLElement",
            Self::Text => "Text",
            Self::Comment => "Comment",
            Self::DocumentFragment => "DocumentFragment",
            Self::CreateDocumentFragment => "createDocumentFragment",
            Self::CreateHtmlDocument => "createHTMLDocument",
            Self::GetTitle => "get title",
            Self::SetTitle => "set title",
            Self::CreateComment => "createComment",
            Self::CloneNode => "cloneNode",
            Self::InsertBefore => "insertBefore",
            Self::MoveBefore => "moveBefore",
            Self::OptionConstructor => "Option",
            Self::ReplaceChild => "replaceChild",
            Self::Append => "append",
            Self::Prepend => "prepend",
            Self::ReplaceChildren => "replaceChildren",
            Self::Before => "before",
            Self::After => "after",
            Self::ReplaceWith => "replaceWith",
            Self::QuerySelectorAll => "querySelectorAll",
            Self::Matches => "matches",
            Self::Closest => "closest",
            Self::CollectionItem => "item",
            Self::CollectionNamedItem => "namedItem",
            Self::Contains => "contains",
            Self::CompareDocumentPosition => "compareDocumentPosition",
            Self::LookupPrefix => "lookupPrefix",
            Self::LookupNamespaceUri => "lookupNamespaceURI",
            Self::IsDefaultNamespace => "isDefaultNamespace",
            Self::IsEqualNode => "isEqualNode",
            Self::AttachShadow => "attachShadow",
            Self::GetRootNode => "getRootNode",
            Self::ShowDialog => "show",
            Self::ShowDialogModal => "showModal",
            Self::CloseDialog => "close",
            Self::GetElementById => "getElementById",
            Self::GetElementsByName => "getElementsByName",
            Self::GetElementsByTagName => "getElementsByTagName",
            Self::GetElementsByTagNameNs => "getElementsByTagNameNS",
            Self::GetElementsByClassName => "getElementsByClassName",
            Self::HasChildNodes => "hasChildNodes",
            Self::IsSameNode => "isSameNode",
            Self::Normalize => "normalize",
            Self::CreateProcessingInstruction => "createProcessingInstruction",
            Self::HasFeature => "hasFeature",
            Self::CreateDocumentType => "createDocumentType",
            Self::CreateDocument => "createDocument",
            Self::AdoptNode => "adoptNode",
            Self::SubstringData => "substringData",
            Self::AppendData => "appendData",
            Self::InsertData => "insertData",
            Self::DeleteData => "deleteData",
            Self::ReplaceData => "replaceData",
            Self::OpenDocument => "open",
            Self::CloseDocument => "close",
            Self::Write => "write",
            Self::Writeln => "writeln",
            Self::QuerySelector => "querySelector",
            Self::CreateElement => "createElement",
            Self::CreateElementNs => "createElementNS",
            Self::CreateAttribute => "createAttribute",
            Self::CreateAttributeNs => "createAttributeNS",
            Self::CreateEvent => "createEvent",
            Self::CreateCdataSection => "createCDATASection",
            Self::CreateTextNode => "createTextNode",
            Self::GetAttribute => "getAttribute",
            Self::HasAttribute => "hasAttribute",
            Self::SetAttribute => "setAttribute",
            Self::RemoveAttribute => "removeAttribute",
            Self::GetAttributeNode => "getAttributeNode",
            Self::GetAttributeNodeNs => "getAttributeNodeNS",
            Self::SetAttributeNode => "setAttributeNode",
            Self::GetAttributeNs => "getAttributeNS",
            Self::HasAttributeNs => "hasAttributeNS",
            Self::SetAttributeNs => "setAttributeNS",
            Self::RemoveAttributeNs => "removeAttributeNS",
            Self::RemoveAttributeNode => "removeAttributeNode",
            Self::SetAttributeNodeNs => "setAttributeNodeNS",
            Self::GetAttributeNames => "getAttributeNames",
            Self::HasAttributes => "hasAttributes",
            Self::GetClientRects => "getClientRects",
            Self::ScrollIntoViewIfNeeded => "scrollIntoViewIfNeeded",
            Self::CheckVisibility => "checkVisibility",
            Self::ToggleAttribute => "toggleAttribute",
            Self::InsertAdjacentHtml => "insertAdjacentHTML",
            Self::InsertAdjacentText => "insertAdjacentText",
            Self::InsertAdjacentElement => "insertAdjacentElement",
            Self::AppendChild => "appendChild",
            Self::RemoveChild => "removeChild",
            Self::Remove => "remove",
            Self::Click => "click",
            Self::Focus => "focus",
            Self::Blur => "blur",
            Self::CheckValidity => "checkValidity",
            Self::ReportValidity => "reportValidity",
            Self::SelectText => "select",
            Self::SetSelectionRange => "setSelectionRange",
            Self::SetCustomValidity => "setCustomValidity",
            Self::Submit => "submit",
            Self::ResetForm => "reset",
            Self::StepUp => "stepUp",
            Self::StepDown => "stepDown",
            Self::RequestSubmit => "requestSubmit",
            Self::GetBoundingClientRect => "getBoundingClientRect",
            Self::ScrollIntoView => "scrollIntoView",
            Self::Scroll => "scroll",
            Self::ScrollTo => "scrollTo",
            Self::ScrollBy => "scrollBy",
            Self::ElementFromPoint => "elementFromPoint",
            Self::ElementsFromPoint => "elementsFromPoint",
            Self::XmlSerializer => "XMLSerializer",
            Self::SerializeHtml => "serializeToString",
            Self::Animate => "animate",
            Self::GetAnimations => "getAnimations",
        }
    }
    const ELEMENT_METHODS: &'static [Self] = &[
        DomMethod::GetClientRects,
        DomMethod::GetBoundingClientRect,
        DomMethod::ScrollIntoView,
        DomMethod::ScrollIntoViewIfNeeded,
        DomMethod::CheckVisibility,
        DomMethod::GetAttribute,
        DomMethod::HasAttribute,
        DomMethod::SetAttribute,
        DomMethod::RemoveAttribute,
        DomMethod::GetAttributeNode,
        DomMethod::GetAttributeNodeNs,
        DomMethod::SetAttributeNode,
        DomMethod::GetAttributeNs,
        DomMethod::HasAttributeNs,
        DomMethod::SetAttributeNs,
        DomMethod::RemoveAttributeNs,
        DomMethod::RemoveAttributeNode,
        DomMethod::SetAttributeNodeNs,
        DomMethod::GetAttributeNames,
        DomMethod::HasAttributes,
        DomMethod::ToggleAttribute,
        DomMethod::InsertAdjacentHtml,
        DomMethod::InsertAdjacentText,
        DomMethod::InsertAdjacentElement,
        DomMethod::AttachShadow,
        DomMethod::Append,
        DomMethod::Prepend,
        DomMethod::ReplaceChildren,
        DomMethod::MoveBefore,
        DomMethod::Before,
        DomMethod::After,
        DomMethod::ReplaceWith,
        DomMethod::Remove,
        DomMethod::QuerySelector,
        DomMethod::QuerySelectorAll,
        DomMethod::Matches,
        DomMethod::Closest,
        DomMethod::GetElementsByTagName,
        DomMethod::GetElementsByClassName,
    ];

    fn on_node_prototype(self) -> bool {
        matches!(
            self,
            Self::InsertBefore
                | Self::AppendChild
                | Self::ReplaceChild
                | Self::RemoveChild
                | Self::CloneNode
                | Self::Contains
                | Self::LookupPrefix
                | Self::LookupNamespaceUri
                | Self::IsDefaultNamespace
                | Self::IsEqualNode
                | Self::CompareDocumentPosition
                | Self::GetRootNode
                | Self::HasChildNodes
                | Self::IsSameNode
                | Self::Normalize
                | Self::SubstringData
                | Self::AppendData
                | Self::InsertData
                | Self::DeleteData
                | Self::ReplaceData
        )
    }

    fn on_prototype(self, kind: &NodeKind, active: bool) -> bool {
        let common = self.on_node_prototype();
        match kind {
            NodeKind::Document => {
                !common
                    && (matches!(
                        self,
                        Self::CreateElement
                            | Self::CreateElementNs
                            | Self::CreateAttribute
                            | Self::CreateAttributeNs
                            | Self::CreateTextNode
                            | Self::CreateCdataSection
                            | Self::CreateComment
                            | Self::CreateDocumentFragment
                            | Self::CreateEvent
                            | Self::GetElementById
                            | Self::GetElementsByName
                            | Self::GetElementsByTagName
                            | Self::GetElementsByTagNameNs
                            | Self::GetElementsByClassName
                            | Self::CreateProcessingInstruction
                            | Self::AdoptNode
                            | Self::Append
                            | Self::Prepend
                            | Self::ReplaceChildren
                            | Self::MoveBefore
                            | Self::QuerySelector
                            | Self::QuerySelectorAll
                            | Self::ElementFromPoint
                            | Self::ElementsFromPoint
                            | Self::GetAnimations
                    ) || (active
                        && matches!(
                            self,
                            Self::OpenDocument | Self::CloseDocument | Self::Write | Self::Writeln
                        )))
            }
            NodeKind::Fragment => matches!(
                self,
                Self::GetElementById
                    | Self::Append
                    | Self::Prepend
                    | Self::ReplaceChildren
                    | Self::MoveBefore
                    | Self::QuerySelector
                    | Self::QuerySelectorAll
                    | Self::GetElementsByTagNameNs
            ),
            _ => {
                common
                    || matches!(self, Self::Animate)
                    || matches!(self, Self::GetAnimations | Self::GetElementsByTagNameNs)
            }
        }
    }

    fn applies_to(self, node: &crate::html::Node) -> bool {
        match self {
            Self::Node
            | Self::LiveCursor
            | Self::OptionConstructor
            | Self::Document
            | Self::DocumentFragment
            | Self::CreateHtmlDocument
            | Self::GetTitle
            | Self::SetTitle
            | Self::Element
            | Self::HtmlElement
            | Self::Text
            | Self::Comment
            | Self::CollectionItem
            | Self::CollectionNamedItem => false,
            Self::OpenDocument | Self::CloseDocument | Self::Write | Self::Writeln => {
                matches!(node.kind, NodeKind::Document)
            }
            Self::CreateElement
            | Self::CreateElementNs
            | Self::CreateAttribute
            | Self::CreateAttributeNs
            | Self::CreateTextNode
            | Self::CreateCdataSection
            | Self::CreateComment
            | Self::CreateDocumentFragment
            | Self::GetElementsByName
            | Self::CreateEvent
            | Self::CreateProcessingInstruction
            | Self::AdoptNode => matches!(node.kind, NodeKind::Document),
            Self::ElementFromPoint | Self::ElementsFromPoint => {
                matches!(node.kind, NodeKind::Document | NodeKind::Fragment)
            }
            Self::GetElementById => matches!(node.kind, NodeKind::Document | NodeKind::Fragment),
            Self::StepUp | Self::StepDown => forms::is_html(node, "input"),
            Self::Submit | Self::RequestSubmit | Self::ResetForm => forms::is_html(node, "form"),
            Self::CheckValidity | Self::ReportValidity => {
                ["form", "input", "select", "textarea", "button"]
                    .iter()
                    .any(|name| forms::is_html(node, name))
            }
            Self::SelectText | Self::SetSelectionRange => forms::input(node).is_some(),
            Self::SetCustomValidity => ["input", "select", "textarea", "button"]
                .iter()
                .any(|name| forms::is_html(node, name)),
            Self::ShowDialog | Self::ShowDialogModal | Self::CloseDialog => {
                forms::is_html(node, "dialog")
            }
            Self::GetElementsByTagName | Self::GetElementsByClassName => {
                matches!(node.kind, NodeKind::Document | NodeKind::Element { .. })
            }
            Self::GetElementsByTagNameNs => matches!(
                node.kind,
                NodeKind::Document | NodeKind::Element { .. } | NodeKind::Fragment
            ),
            Self::Append
            | Self::Prepend
            | Self::ReplaceChildren
            | Self::MoveBefore
            | Self::QuerySelector
            | Self::QuerySelectorAll => matches!(
                node.kind,
                NodeKind::Document | NodeKind::Element { .. } | NodeKind::Fragment
            ),
            Self::GetAttribute
            | Self::HasAttribute
            | Self::SetAttribute
            | Self::RemoveAttribute
            | Self::GetAttributeNode
            | Self::GetAttributeNodeNs
            | Self::SetAttributeNode
            | Self::GetAttributeNs
            | Self::HasAttributeNs
            | Self::SetAttributeNs
            | Self::RemoveAttributeNs
            | Self::RemoveAttributeNode
            | Self::SetAttributeNodeNs
            | Self::GetAttributeNames
            | Self::HasAttributes
            | Self::GetClientRects
            | Self::ScrollIntoViewIfNeeded
            | Self::CheckVisibility
            | Self::ToggleAttribute
            | Self::InsertAdjacentHtml
            | Self::InsertAdjacentText
            | Self::InsertAdjacentElement
            | Self::Matches
            | Self::Closest
            | Self::AttachShadow
            | Self::Click
            | Self::Focus
            | Self::Blur
            | Self::GetBoundingClientRect
            | Self::ScrollIntoView
            | Self::Scroll
            | Self::ScrollTo
            | Self::ScrollBy
            | Self::Animate => matches!(node.kind, NodeKind::Element { .. }),
            Self::GetAnimations => {
                matches!(node.kind, NodeKind::Element { .. } | NodeKind::Document)
            }
            Self::Before | Self::After | Self::ReplaceWith | Self::Remove => {
                !matches!(node.kind, NodeKind::Document | NodeKind::Fragment)
            }
            Self::InsertBefore
            | Self::AppendChild
            | Self::ReplaceChild
            | Self::RemoveChild
            | Self::CloneNode
            | Self::Contains
            | Self::LookupPrefix
            | Self::LookupNamespaceUri
            | Self::IsDefaultNamespace
            | Self::IsEqualNode
            | Self::CompareDocumentPosition
            | Self::GetRootNode
            | Self::HasChildNodes
            | Self::IsSameNode
            | Self::Normalize => true,
            Self::SubstringData
            | Self::AppendData
            | Self::InsertData
            | Self::DeleteData
            | Self::ReplaceData => matches!(
                node.kind,
                NodeKind::Text(_) | NodeKind::Comment(_) | NodeKind::ProcessingInstruction { .. }
            ),
            Self::SplitText => matches!(node.kind, NodeKind::Text(_)),
            Self::CreateDocument | Self::CreateDocumentType | Self::HasFeature => false,
            Self::XmlSerializer | Self::SerializeHtml => true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReadyState {
    Loading,
    Interactive,
    Complete,
}

#[derive(Debug)]
pub(super) enum Collection {
    Tag(NodeId, String),
    TagNs {
        root: NodeId,
        namespace: Option<String>,
        local: String,
    },
    Images(NodeId),
    All(NodeId),
    AllNamed(NodeId, String),
    Class {
        root: NodeId,
        names: Vec<String>,
        cache: Option<(u64, Vec<NodeId>)>,
    },
    Name(NodeId, String),
    Children(NodeId, bool),
    Static(Vec<NodeId>),
    Options(NodeId, bool),
    Table(NodeId, table::List, Option<(u64, Vec<NodeId>)>),
    Labels(NodeId),
    Radio(NodeId, String),
    FormControls(NodeId),
    Named(Vec<NodeId>),
}

pub(super) type ContainerGeometry = (
    (u64, u64, Viewport),
    HashMap<NodeId, crate::css::QueryContainer>,
);

#[derive(Debug)]
pub(super) struct AttributeNode {
    attribute: Attribute,
    state: crate::html::AttributeHandle,
}

impl AttributeNode {
    fn owner(&self) -> Option<NodeId> {
        self.state.lock().expect("attribute state lock").owner
    }

    fn value(&self, document: &Document) -> String {
        let state = self.state.lock().expect("attribute state lock");
        state
            .owner
            .and_then(|owner| {
                document.node(owner).attribute_ns(
                    self.attribute.namespace.as_ref(),
                    self.attribute.local_name(),
                )
            })
            .unwrap_or(&state.value)
            .to_owned()
    }
}

#[derive(Default)]
pub(super) struct ConsoleErrors(Vec<Error>);
impl ConsoleErrors {
    pub(super) fn push(&mut self, error: Error) {
        crate::console_log::event("exception", &error);
        self.0.push(error);
    }
}
impl Extend<Error> for ConsoleErrors {
    fn extend<T: IntoIterator<Item = Error>>(&mut self, errors: T) {
        for error in errors {
            self.push(error);
        }
    }
}
impl std::ops::Deref for ConsoleErrors {
    type Target = Vec<Error>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl std::ops::DerefMut for ConsoleErrors {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

pub(super) struct DomState {
    pub(super) document: Document,
    custom_elements: custom_elements::Registry,
    mutation_observers: mutation_observer::Interfaces,
    canvas: canvas::Interfaces,
    canvas_contexts: HashMap<NodeId, ObjectId>,
    webgl_contexts: HashMap<NodeId, ObjectId>,
    geometry: Option<geometry::Geometry>,
    pub(super) frame_layout: Option<Box<geometry::FrameLayout>>,
    pub(super) document_modes: HashMap<NodeId, (bool, bool)>,
    document_writes: HashMap<NodeId, String>,
    measurement: Option<Box<geometry::Measurement>>,
    /// When a layout was measured during an animation.
    pub(super) geometry_moving: Option<std::time::Instant>,
    // Keep rule indices across paints. LayoutCascade rechecks sheet inputs
    // and drops node-specific caches before each layout.
    paint_sheets: std::cell::RefCell<Box<crate::css::LayoutCascade>>,
    scroll: scroll::ScrollState,
    pub(super) computed_cascade: Box<crate::css::LayoutCascade>,
    pub(super) style_text: Option<Box<crate::raster::RasterMeasurer>>,
    pub(super) style_snapshot: std::cell::RefCell<Option<super::styles::Snapshot>>,
    resize_interfaces: resize_observer::Interfaces,
    resize_observers: crate::hash::IndexSet<ObjectId>,
    intersection_observers: intersection_observer::Interfaces,
    pub(super) forms: FormState,
    pub(super) css_resources: Resources,
    pub(super) query_containers: std::cell::RefCell<Option<ContainerGeometry>>,
    pub(super) viewport: Viewport,
    pub(super) computed_style_prototype: ObjectId,
    pub(super) visual_target: ObjectId,
    pub(super) visual_viewport: super::media::VisualViewport,
    pub(super) media_prototype: ObjectId,
    pub(super) media_lists: Vec<ObjectId>,
    cookies: Option<DocumentCookies>,
    pub(super) wrappers: HashMap<NodeId, ObjectId>,
    methods: HashMap<&'static str, (DomMethod, ObjectId)>,
    node_prototype: ObjectId,
    attr_prototype: ObjectId,
    document_prototype: ObjectId,
    implementation: ObjectId,
    other_implementations: HashMap<NodeId, ObjectId>,
    fragment_prototype: ObjectId,
    shadow_prototype: ObjectId,
    shadows: HashMap<NodeId, ShadowRoot>,
    shadow_hosts: HashMap<NodeId, NodeId>,
    slot_snapshot: HashMap<NodeId, Vec<NodeId>>,
    pending_toggles: HashMap<NodeId, (bool, bool)>,
    pointer_capture: HashMap<i32, NodeId>,
    element_prototype: ObjectId,
    html_element_prototype: ObjectId,
    unknown_prototype: ObjectId,
    text_prototype: ObjectId,
    cdata_prototype: ObjectId,
    cdata_sections: HashSet<NodeId>,
    xml_documents: HashSet<NodeId>,
    document_mimes: HashMap<NodeId, String>,
    comment_prototype: ObjectId,
    doctype_prototype: ObjectId,
    instruction_prototype: ObjectId,
    element_prototypes: HashMap<&'static str, ObjectId>,
    svg_element_prototype: ObjectId,
    svg_prototypes: HashMap<&'static str, ObjectId>,
    node_list_prototype: ObjectId,
    html_collection_prototype: ObjectId,
    radio_list: ObjectId,
    option_list: ObjectId,
    control_list: ObjectId,
    dataset_prototype: ObjectId,
    pub(super) validity_prototype: ObjectId,
    all_prototype: ObjectId,
    named_node_map_prototype: ObjectId,
    input_prototype: ObjectId,
    iframe_prototype: ObjectId,
    script_prototype: ObjectId,
    dialog_prototype: ObjectId,
    image_prototype: ObjectId,
    pub(super) token_prototype: ObjectId,
    pub(super) token_lists: HashMap<super::tokens::TokenSource, ObjectId>,
    pub(super) stylesheet_prototype: ObjectId,
    pub(super) rule_prototypes: HashMap<&'static str, ObjectId>,
    pub(super) style_rules: HashMap<(NodeId, usize), ObjectId>,
    pub(super) style_sheets: HashMap<NodeId, ObjectId>,
    pub(super) adopted_styles_arrays: HashMap<NodeId, ObjectId>,
    font_set: Option<ObjectId>,
    pub(super) animation_start: Option<std::time::Instant>,
    pub(super) css_transitions: std::rc::Rc<std::cell::RefCell<crate::css::TransitionState>>,
    animation_frame: std::cell::Cell<Option<std::time::Instant>>,
    pub(super) style_declarations: HashMap<NodeId, ObjectId>,
    pub(super) datasets: HashMap<NodeId, ObjectId>,
    pub(super) location: url::Url,
    character_set: &'static str,
    document_domain: Option<String>,
    pub(super) history: super::history::History,
    location_object: ObjectId,
    navigation: Option<String>,
    print_requested: bool,
    allow_popup: bool,
    popup: Option<url::Url>,
    pending_form_submission: Option<Result<PreparedSubmission, LoadError>>,
    firing_form_submission_events: HashSet<NodeId>,
    /// `chrome.webstore.install()` request raised by a store page.
    pub(super) extension_install: Option<String>,
    pub(super) extension_install_callbacks: Option<[Value; 2]>,
    collections: HashMap<(NodeId, bool), ObjectId>,
    image_collections: HashMap<NodeId, ObjectId>,
    all_collections: HashMap<NodeId, ObjectId>,
    option_collections: HashMap<(NodeId, bool), ObjectId>,
    table_collections: HashMap<(NodeId, table::List), ObjectId>,
    form_collections: HashMap<NodeId, ObjectId>,
    pub(super) file_lists: HashMap<NodeId, ObjectId>,
    pub(super) validity_states: HashMap<NodeId, ObjectId>,
    pub(super) validation_message: Option<(NodeId, String)>,
    attribute_maps: HashMap<NodeId, ObjectId>,
    pub(super) events: super::events::Events,
    activating: HashSet<NodeId>,
    resetting: HashSet<NodeId>,
    pub(super) abort: super::abort::Interfaces,
    ready: ReadyState,
    waiting_for_frames: bool,
    pub(super) errors: ConsoleErrors,
    script_steps: usize,
    write_buffer: Option<String>,
    body_error_checked: bool,
    inline_handlers_enabled: bool,
    written_bytes: usize,
    inserted_scripts: HashSet<NodeId>,
    deferred_external_scripts: bool,
    async_scripts: Vec<(NodeId, String, super::ScriptDownload)>,
    server_headers: Vec<(NodeId, NodeId)>,
    prepared_dynamic: Option<(NodeId, String, super::ScriptDownload)>,
    image_sources_changed: bool,
    image_epoch: u64,
    pending_image_events: std::collections::BTreeSet<NodeId>,
    image_decodes: HashMap<NodeId, Vec<ObjectId>>,
    pub(super) resource_events: std::collections::VecDeque<(NodeId, &'static str)>,
    inserted_stylesheets: HashMap<NodeId, Option<String>>,
    pub(super) current_script: Option<NodeId>,
    pub(super) animations: Vec<ObjectId>,
    /// Named access on the Window object: id and name attribute lookups,
    /// rebuilt lazily once per document revision.
    named_elements: std::cell::RefCell<Option<(u64, HashMap<String, Vec<NodeId>>)>>,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum ScriptField {
    Source,
    Type,
    Text,
    Defer,
    Async,
    NoModule,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum InputField {
    ValueAsNumber,
    ValueAsDate,
    Type,
    Name,
}

impl ScriptField {
    fn attribute(self) -> &'static str {
        match self {
            Self::Source => "src",
            Self::Type => "type",
            Self::Text => "text",
            Self::Defer => "defer",
            Self::Async => "async",
            Self::NoModule => "nomodule",
        }
    }
}

#[derive(Clone, Copy)]
struct ShadowRoot {
    root: NodeId,
    open: bool,
    serializable: bool,
    declarative: bool,
}

impl DomState {
    fn output_encoding(&self) -> &'static encoding_rs::Encoding {
        encoding_rs::Encoding::for_label(self.character_set.as_bytes())
            .unwrap_or(encoding_rs::UTF_8)
            .output_encoding()
    }

    pub(super) fn resolve_document_url(&self, text: &str) -> Result<url::Url, url::ParseError> {
        let base = crate::browser::document_base(&self.document, &self.location);
        crate::browser::document_url(&base, text, self.output_encoding())
    }

    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        if let Some(callbacks) = &self.extension_install_callbacks {
            for callback in callbacks {
                mark.value(callback);
            }
        }
        self.custom_elements.trace(mark);
        for promises in self.image_decodes.values() {
            for &promise in promises {
                mark.object(promise);
            }
        }
        for object in self.document.observer_objects() {
            mark.object(ObjectId::new(object));
        }
        mark.object(self.mutation_observers.record_prototype);
        self.canvas.trace(mark);
        for &id in self.canvas_contexts.values() {
            mark.object(id);
        }
        for &id in self.webgl_contexts.values() {
            mark.object(id);
        }
        self.resize_interfaces.trace(mark);
        for &id in &self.resize_observers {
            mark.object(id);
        }
        self.intersection_observers.trace(mark);
        mark.object(self.computed_style_prototype);
        mark.object(self.visual_target);
        mark.object(self.media_prototype);
        for &id in &self.media_lists {
            mark.object(id);
        }
        for &id in self
            .wrappers
            .values()
            .chain(self.other_implementations.values())
        {
            mark.object(id);
        }
        for (_, id) in self.methods.values() {
            mark.object(*id);
        }
        for id in [
            self.node_prototype,
            self.attr_prototype,
            self.document_prototype,
            self.implementation,
            self.dataset_prototype,
            self.validity_prototype,
            self.fragment_prototype,
            self.shadow_prototype,
            self.element_prototype,
            self.html_element_prototype,
            self.unknown_prototype,
            self.text_prototype,
            self.cdata_prototype,
            self.comment_prototype,
            self.doctype_prototype,
            self.instruction_prototype,
            self.svg_element_prototype,
            self.node_list_prototype,
            self.html_collection_prototype,
            self.radio_list,
            self.option_list,
            self.control_list,
            self.all_prototype,
            self.named_node_map_prototype,
            self.input_prototype,
            self.iframe_prototype,
            self.script_prototype,
            self.dialog_prototype,
            self.image_prototype,
            self.stylesheet_prototype,
        ] {
            mark.object(id);
        }
        mark.object(self.token_prototype);
        for &id in self
            .element_prototypes
            .values()
            .chain(self.svg_prototypes.values())
        {
            mark.object(id);
        }
        for &id in self.token_lists.values() {
            mark.object(id);
        }
        for &id in self
            .style_rules
            .values()
            .chain(self.rule_prototypes.values())
        {
            mark.object(id);
        }
        for &id in self.style_sheets.values() {
            mark.object(id);
        }
        for id in self
            .adopted_styles_arrays
            .values()
            .copied()
            .chain(self.font_set)
        {
            mark.object(id);
        }
        for &id in self.style_declarations.values() {
            mark.object(id);
        }
        for &id in self.datasets.values() {
            mark.object(id);
        }
        mark.object(self.location_object);
        for &id in self.collections.values() {
            mark.object(id);
        }
        for &id in self
            .image_collections
            .values()
            .chain(self.all_collections.values())
            .chain(self.option_collections.values())
            .chain(self.table_collections.values())
            .chain(self.form_collections.values())
            .chain(self.file_lists.values())
            .chain(self.validity_states.values())
        {
            mark.object(id);
        }
        for &id in self.attribute_maps.values() {
            mark.object(id);
        }
        self.events.trace_roots(mark);
        self.abort.trace(mark);
        for &id in &self.animations {
            mark.object(id);
        }
        self.history.trace(mark);
    }

    // A stream can depend on a script inserted by its progress handler.
    // Wake the resource loader now, even if the HTTP body is still open.
    fn schedule_external_script(&mut self, id: NodeId) {
        if !self.inserted_scripts.contains(&id) {
            return;
        }
        let node = self.document.node(id);
        if node.attribute("src").is_some()
            && node.attribute("nomodule").is_none()
            && (classic_javascript(node.attribute("type"))
                || is_module_script(node.attribute("type")))
            && self.tree_root(id, false) == Document::ROOT
        {
            self.deferred_external_scripts = true;
        }
    }

    fn tree_parent(&self, node: NodeId, composed: bool) -> Option<NodeId> {
        self.document.dom_parent(node).or_else(|| {
            composed
                .then(|| self.shadow_hosts.get(&node).copied())
                .flatten()
        })
    }

    pub(super) fn tree_root(&self, node: NodeId, composed: bool) -> NodeId {
        let mut root = node;
        while let Some(parent) = self.tree_parent(root, composed) {
            root = parent;
        }
        root
    }
}

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct PointerClick {
    pub middle: bool,
    pub control: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
    #[serde(skip)]
    pub viewport_point: Option<[f64; 2]>,
}

#[derive(Clone, Copy, Debug, Default, serde::Deserialize, serde::Serialize)]
pub(crate) struct EnterKey {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
    pub meta: bool,
    pub keypad: bool,
}

#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
pub(crate) struct KeyboardInput {
    pub key: String,
    pub code: String,
    pub legacy: u32,
    pub modifiers: EnterKey,
    pub release: bool,
    pub repeat: bool,
    pub text: Option<String>,
}

pub(crate) trait ParserResources {
    /// The browser installs child pages after the parser has returned.
    fn manages_frames(&self) -> bool {
        false
    }

    fn blocked_site_permissions(&self) -> Vec<crate::browser::permissions::Kind> {
        Vec::new()
    }
    fn site_permissions(&self) -> bool {
        false
    }
    fn script(
        &mut self,
        _: &Document,
        _: &str,
        _: &ScriptPolicy,
        _: &ScriptAttributes,
    ) -> Option<(String, url::Url)> {
        None
    }
    fn download_classic(
        &self,
        _: &Document,
        _: &str,
        _: &ScriptPolicy,
        _: &ScriptAttributes,
        _: usize,
    ) -> Option<super::ScriptDownload> {
        None
    }
    fn load_cancelled(&self) -> bool {
        false
    }
    fn script_policy(&self) -> ScriptPolicy {
        ScriptPolicy::default()
    }
    fn navigation_timing(&self) -> Option<super::NavigationTiming> {
        None
    }
    fn character_set(&self) -> &'static str {
        "UTF-8"
    }
    fn can_load_external_scripts(&self) -> bool {
        true
    }
    fn styles(&mut self, document: &Document) -> Resources;
    fn document_styles(&mut self, document: &Document) -> Resources {
        self.styles(document)
    }
    fn blocking_images(&mut self, _: &Document) -> Option<Resources> {
        None
    }
    fn module_base(&self, _: &Document) -> url::Url {
        url::Url::parse("about:blank").unwrap()
    }
    fn can_prefetch_modules(&self) -> bool {
        false
    }
    fn module_allowed(&self, _: &url::Url, _: &ScriptPolicy, _: &ScriptAttributes) -> bool {
        true
    }
    fn module_data(
        &mut self,
        _: &url::Url,
        _: &ScriptPolicy,
        _: &ScriptAttributes,
        _: &str,
    ) -> Result<(url::Url, Vec<u8>, ScriptDigests), String> {
        Err("data modules require a document loader".into())
    }
    /// A JavaScript source-text module has no source-phase representation.
    fn module_source(
        &mut self,
        url: &url::Url,
        policy: &ScriptPolicy,
        attributes: &ScriptAttributes,
    ) -> Result<Option<Vec<u8>>, String> {
        self.module(url, policy, attributes).map(|_| None)
    }
    fn module(
        &mut self,
        _: &url::Url,
        _: &ScriptPolicy,
        _: &ScriptAttributes,
    ) -> Result<(url::Url, String, ScriptDigests), String> {
        Err("external modules require a document loader".into())
    }
    fn content_scripts(&self) -> Vec<ContentScripts> {
        Vec::new()
    }
    fn attach_request_filter(&mut self, _filter: ExtensionRequestFilter) {}
    fn frame_window(&self) -> Option<(super::windows::FrameWindow, &url::Url)> {
        None
    }
    fn history_seed(&self) -> Option<&super::history::Seed> {
        None
    }
}

impl ParserResources for () {
    fn styles(&mut self, _: &Document) -> Resources {
        Resources::default()
    }
}

enum DeferredPageScript {
    Download {
        label: String,
        download: super::ScriptDownload,
    },
    Classic {
        source: Arc<String>,
        url: url::Url,
        label: String,
        task: Option<ParseTask>,
    },
    Module {
        base: url::Url,
        input: ModuleInput,
    },
}

enum ModuleInput {
    External(String, ScriptAttributes),
    Inline(String, ScriptAttributes),
}

fn apply_meta_script_policies(
    document: &Document,
    applied: &mut crate::hash::HashSet<NodeId>,
    policy: &mut ScriptPolicy,
) {
    let Some((head, _)) = document
        .walk(Document::ROOT)
        .find(|(_, node)| forms::is_html(node, "head"))
    else {
        return;
    };
    for (id, node) in document.walk(head) {
        if forms::is_html(node, "meta")
            && node
                .attribute("http-equiv")
                .is_some_and(|value| value.eq_ignore_ascii_case("content-security-policy"))
            && let Some(content) = node.attribute("content")
            && applied.insert(id)
        {
            policy.add(content, false);
        }
    }
}

pub struct ScriptPage {
    pub(super) realm: Realm,
    extensions: Rc<RefCell<Worlds>>,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum LocationMethod {
    Assign,
    Replace,
    Reload,
    ToString,
}

fn selection_direction(value: &str) -> &'static str {
    match value {
        "forward" => "forward",
        "backward" => "backward",
        _ => "none",
    }
}

impl DomState {
    fn text_range(&self, node: NodeId) -> (usize, usize, &'static str) {
        if let Some(range) = self.forms.text_ranges.get(&node) {
            return *range;
        }
        let len = self
            .forms
            .value(&self.document, node)
            .encode_utf16()
            .count();
        (len, len, "none")
    }

    fn set_text_range(&mut self, node: NodeId, start: usize, end: usize, direction: &'static str) {
        let value = self.forms.value(&self.document, node);
        let end = end.min(value.encode_utf16().count());
        let start = start.min(end);
        let offset = |units| {
            let mut n = 0;
            value
                .chars()
                .take_while(|c| {
                    n += c.len_utf16();
                    n <= units
                })
                .count()
        };
        let (a, b) = (offset(start), offset(end));
        self.forms.caret = Some(if direction == "backward" {
            (node, b, a)
        } else {
            (node, a, b)
        });
        self.forms.text_ranges.insert(node, (start, end, direction));
        self.forms.revision = self.forms.revision.wrapping_add(1);
    }
}

struct CheckChange {
    indeterminate: bool,
    kind: Input,
    checked: bool,
    previous: Option<NodeId>,
}

impl ScriptPage {
    pub(crate) fn set_location(&mut self, url: &url::Url) {
        self.realm.set_document_location(url);
        self.realm
            .dom
            .as_mut()
            .unwrap()
            .document
            .set_fragment_target(url.fragment());
        self.realm.set_window_origin(url);
    }

    pub(crate) fn location(&self) -> &url::Url {
        &self.realm.dom.as_ref().unwrap().location
    }

    pub(crate) fn has_navigation(&self) -> bool {
        self.realm
            .dom
            .as_ref()
            .is_some_and(|dom| dom.navigation.is_some() || dom.pending_form_submission.is_some())
    }

    pub(crate) fn replace_extensions(
        &mut self,
        scripts: Vec<ContentScripts>,
        settings: Arc<crate::browser::settings::Settings>,
    ) {
        let mut worlds = self.extensions.borrow_mut();
        *worlds = Worlds::default();
        if scripts.is_empty() {
            return;
        }
        let url = self.location().clone();
        let Some(web) = self.realm.worker_context(&url) else {
            return;
        };
        *worlds = Worlds::new(
            scripts,
            self.realm.limits,
            crate::browser::USER_AGENT,
            settings,
            &url,
            Some(web),
        );
        let dom = self.realm.dom.as_mut().unwrap();
        worlds.settle(dom, std::time::Duration::from_secs(3));
        for phase in [
            RunAt::DocumentStart,
            RunAt::DocumentEnd,
            RunAt::DocumentIdle,
        ] {
            worlds.run_at(dom, phase);
        }
        if matches!(dom.ready, ReadyState::Complete) {
            worlds.load(dom);
        }
    }

    pub(crate) fn extension_filter(&self) -> ExtensionRequestFilter {
        ExtensionRequestFilter(self.extensions.clone())
    }

    pub fn take_extension_install(&mut self) -> Option<String> {
        self.realm
            .dom
            .as_mut()
            .and_then(|dom| dom.extension_install.take())
    }

    pub fn take_window_open(&mut self) -> Option<url::Url> {
        self.realm.dom.as_mut()?.popup.take()
    }

    pub fn take_print_request(&mut self) -> bool {
        std::mem::take(&mut self.realm.dom.as_mut().unwrap().print_requested)
    }

    pub fn take_navigation(&mut self) -> Option<String> {
        self.realm
            .dom
            .as_mut()
            .and_then(|dom| dom.navigation.take())
    }

    pub fn complete_extension_install(&mut self, result: Result<(), &str>) -> Result<(), Error> {
        let Some([success, failure]) = self.realm.dom.as_mut().and_then(|dom| {
            dom.extension_install = None;
            dom.extension_install_callbacks.take()
        }) else {
            return Ok(());
        };
        let (callback, arguments) = match result {
            Ok(()) => (success, Vec::new()),
            Err(message) => (failure, vec![Value::String(message.into())]),
        };
        if self.realm.callable(&callback) {
            self.realm.reset_budget();
            let result = self.realm.call(callback, Value::Undefined, arguments);
            let errors = self.realm.microtask_checkpoint();
            self.realm.dom.as_mut().unwrap().errors.extend(errors);
            result.map_err(|fault| self.realm.public_error(fault))?;
        }
        Ok(())
    }

    pub(crate) fn take_form_submission(&mut self) -> Option<Result<PreparedSubmission, LoadError>> {
        self.realm.dom.as_mut()?.pending_form_submission.take()
    }

    pub fn parse(source: &str, limits: Limits) -> Self {
        Self::parse_at_viewport(source, limits, Viewport::default())
    }

    pub fn parse_at_viewport(source: &str, limits: Limits, viewport: Viewport) -> Self {
        Self::parse_with_loader(source, limits, None, None, viewport, ())
    }

    /// Expose bundled bytes to an internal document without HTML/base64 round trips.
    pub(crate) fn install_buffers(&mut self, name: &str, files: &[(&str, &[u8])]) {
        let Ok(table) = self.realm.object(ObjectKind::Ordinary) else {
            return;
        };
        for &(key, bytes) in files {
            if let Ok(buffer) = self.realm.array_buffer(bytes.to_vec()) {
                self.realm.objects[table.0]
                    .properties
                    .insert(key.into(), Value::Object(buffer));
            }
        }
        self.realm.define_global(name, table);
    }

    pub(crate) fn invalidate_color_scheme(&mut self) {
        // Media rules are resolved when compiling a cascade. The stylesheet
        // text, viewport and DOM revision can all stay identical on a switch.
        let dom = self.realm.dom.as_mut().unwrap();
        **dom.paint_sheets.get_mut() = Default::default();
        dom.style_snapshot.get_mut().take();
        dom.query_containers.get_mut().take();
        dom.geometry = None;
        dom.frame_layout = None;
    }

    pub(crate) fn set_resources(&mut self, resources: &Resources) {
        let dom = self.realm.dom.as_mut().unwrap();
        dom.document.script_fonts.sync(resources);
        for (&id, request) in &resources.image_requests {
            if (dom.css_resources.image_url(id) != request.urls.get(request.selected)
                || dom
                    .css_resources
                    .image_requests
                    .get(&id)
                    .is_some_and(|old| old.generation != request.generation))
                && forms::is_html(dom.document.node(id), "img")
            {
                dom.pending_image_events.insert(id);
            }
        }
        for &id in resources.failed_images.keys() {
            if !dom.css_resources.failed_images.contains_key(&id)
                && forms::is_html(dom.document.node(id), "img")
            {
                dom.pending_image_events.insert(id);
            }
        }
        dom.css_resources = resources.clone();
        dom.style_snapshot.get_mut().take();
        dom.query_containers.get_mut().take();
        dom.image_sources_changed = false;
        dom.image_epoch = dom.document.image_epoch;
        dom.pending_image_events.retain(|&node| {
            let loaded = resources.images.contains_key(&node);
            if loaded || resources.failed_images.contains_key(&node) {
                dom.resource_events
                    .push_back((node, if loaded { "load" } else { "error" }));
                return false;
            }
            // A stylesheet-only refresh can occur between changing src
            // and the next image scan. Keep script promises through it.
            resources.image_requests.contains_key(&node) || dom.image_decodes.contains_key(&node)
        });
        dom.geometry = None;
        dom.frame_layout = None;
    }

    pub fn set_viewport(&mut self, viewport: Viewport) {
        self.set_viewports(viewport, Default::default());
    }

    pub(crate) fn set_viewports(
        &mut self,
        viewport: Viewport,
        visual: super::media::VisualViewport,
    ) {
        self.extensions.borrow_mut().resize_viewport(
            self.realm.dom.as_mut().unwrap(),
            viewport,
            visual,
        );
        self.realm.resize_viewport(viewport, visual);
    }

    pub(crate) fn set_character_set(&mut self, name: &'static str) {
        self.realm.dom.as_mut().unwrap().character_set = name;
    }

    pub(crate) fn from_document(
        document: Document,
        limits: Limits,
        cookies: Option<DocumentCookies>,
        storage: (Area, Area),
    ) -> Self {
        let mut realm = Realm::new_web(limits);
        realm.install_dom(crate::browser::USER_AGENT, Default::default());
        realm.install_timers();
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        realm.install_mse();
        realm.install_storage(Some(storage));
        let state = realm.dom.as_mut().unwrap();
        state.document = document;
        state.cookies = cookies;
        state.ready = ReadyState::Complete;
        Self {
            realm,
            extensions: Rc::new(RefCell::new(Worlds::default())),
        }
    }

    pub(crate) fn set_document_mime(&mut self, mime: &str) {
        self.realm
            .dom
            .as_mut()
            .unwrap()
            .document_mimes
            .insert(Document::ROOT, mime.to_owned());
    }

    pub(crate) fn parse_with_loader(
        source: &str,
        limits: Limits,
        cookies: Option<DocumentCookies>,
        web: Option<(FetchContext, (Area, Area))>,
        viewport: Viewport,
        loader: impl ParserResources,
    ) -> Self {
        Self::parse_markup_with_loader(source, None, limits, cookies, web, viewport, loader)
            .expect("HTML parser recovers input errors")
    }

    pub(crate) fn parse_markup_with_loader(
        source: &str,
        xml: Option<&str>,
        limits: Limits,
        cookies: Option<DocumentCookies>,
        web: Option<(FetchContext, (Area, Area))>,
        viewport: Viewport,
        mut loader: impl ParserResources,
    ) -> Result<Self, crate::html::XhtmlError> {
        let mut realm = Realm::new_web(limits);
        let user_agent = web
            .as_ref()
            .map_or(crate::browser::USER_AGENT, |(fetch, _)| fetch.user_agent);
        let preferences = web
            .as_ref()
            .map_or_else(Default::default, |(fetch, _)| fetch.preferences());
        realm.install_dom(user_agent, preferences.clone());
        if let Some(mime) = xml {
            let dom = realm.dom.as_mut().unwrap();
            dom.document.set_xml_mode();
            dom.document_mimes.insert(Document::ROOT, mime.to_owned());
            dom.xml_documents.insert(Document::ROOT);
        }
        realm
            .evaluate_builtin(&crate::js::runtime::scripts::SIGNALING)
            .expect("built-in WebRTC signaling types");
        realm.dom.as_mut().unwrap().character_set = loader.character_set();
        realm.site_permissions.enabled = loader.site_permissions();
        realm.site_permissions.blocked = loader.blocked_site_permissions();
        realm.install_timers();
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        realm.install_mse();
        if let Some((fetch, _)) = &web {
            if let Some(timing) = loader.navigation_timing() {
                realm.start_navigation_timing(fetch.document_url(), timing);
            }
            realm
                .dom
                .as_mut()
                .unwrap()
                .location
                .clone_from(fetch.document_url());
        }
        #[cfg(any(target_os = "linux", windows))]
        if loader.frame_window().is_none()
            && let Some((fetch, _)) = &web
            && crate::browser::rtc_document::worker_origin_allows(fetch.document_url())
        {
            realm
                .install_rtc_data_bridge()
                .expect("built-in RTC data bridge");
        }
        if let Some((frame, url)) = loader.frame_window() {
            realm.attach_frame_window(frame, url, false);
        } else if let Some((fetch, _)) = &web {
            realm.set_window_origin(fetch.document_url());
        }
        if let Some(seed) = loader.history_seed() {
            realm.seed_history(seed);
        }
        realm.dom.as_mut().unwrap().cookies = cookies;
        realm.dom.as_mut().unwrap().viewport = viewport;
        let scripts = loader.content_scripts();
        let extension_web = web
            .as_ref()
            .filter(|_| !scripts.is_empty())
            .map(|(fetch, _)| fetch.fork());
        if let Some((fetch, storage)) = web {
            realm.install_fetch(fetch);
            realm
                .evaluate_builtin(&crate::js::runtime::scripts::XHR)
                .expect("built-in XMLHttpRequest definition");
            realm.install_storage(Some(storage));
        } else {
            realm.install_storage(None);
        }
        realm.script_policy = loader.script_policy();
        realm.dom.as_mut().unwrap().inline_handlers_enabled = true;
        let page_url = realm.dom.as_ref().unwrap().location.clone();
        let extensions = Rc::new(RefCell::new(Worlds::new(
            scripts,
            limits,
            user_agent,
            preferences,
            &page_url,
            extension_web,
        )));
        loader.attach_request_filter(ExtensionRequestFilter(extensions.clone()));
        extensions.borrow_mut().settle(
            realm.dom.as_mut().unwrap(),
            std::time::Duration::from_secs(3),
        );
        extensions
            .borrow_mut()
            .run_at(realm.dom.as_mut().unwrap(), RunAt::DocumentStart);
        let initial = std::mem::take(&mut realm.dom.as_mut().unwrap().document);
        let mut deferred = Vec::new();
        let mut script_number = 0;
        let mut applied_meta = crate::hash::HashSet::default();
        let declarative = xml.is_none()
            && source
                .as_bytes()
                .windows(14)
                .any(|w| w.eq_ignore_ascii_case(b"shadowrootmode"));
        let on_script = |document: &mut Document, script: NodeId| {
            apply_meta_script_policies(document, &mut applied_meta, &mut realm.script_policy);
            let node = document.node(script);
            let script_type = node.attribute("type").unwrap_or_default().trim();
            let src = if node.namespace() == Some(Namespace::Svg) {
                node.attribute("href")
                    .or_else(|| node.attribute("xlink:href"))
            } else {
                node.attribute("src")
            };
            let import_map = script_type.eq_ignore_ascii_case("importmap") && src.is_none();
            let module = script_type.eq_ignore_ascii_case("module");
            // Ignore data blocks and legacy fallbacks without copying their contents.
            if !import_map
                && (node.attribute("nomodule").is_some()
                    || (!module && !classic_javascript(node.attribute("type"))))
            {
                return None;
            }
            // Check and parse the exact same source, including large inline bundles.
            let inline = src.is_none().then(|| document.text_content(script));
            if let Some(source) = inline.as_deref() {
                if !realm
                    .script_policy
                    .allows_inline(source, node.attribute("nonce"), false)
                {
                    return None;
                }
                if import_map {
                    let base = loader.module_base(document);
                    if let Err(fault) = realm.register_import_map(&base, source) {
                        let error = realm.public_error(fault);
                        realm.dom.as_mut().unwrap().errors.push(error);
                    }
                    return None;
                }
            }
            let attributes = ScriptAttributes::from_node(node, false);
            if module {
                let base = loader.module_base(document);
                let input = match src {
                    Some(url) => ModuleInput::External(url.to_owned(), attributes),
                    None => ModuleInput::Inline(inline?, attributes),
                };
                deferred.push((script, DeferredPageScript::Module { base, input }));
                return None;
            }
            script_number += 1;
            let (source, label, script_url) = if let Some(url) = src {
                let basename = url
                    .split(['?', '#'])
                    .next()
                    .unwrap_or_default()
                    .rsplit('/')
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(120)
                    .collect::<String>();
                let label = format!("script #{script_number}, {basename:?}");
                let defer = node.attribute("defer").is_some() && node.attribute("async").is_none();
                let asynchronous = node.attribute("async").is_some();
                if (defer || asynchronous)
                    && let Some(download) = loader.download_classic(
                        document,
                        url,
                        &realm.script_policy,
                        &attributes,
                        limits.source_bytes,
                    )
                {
                    if asynchronous {
                        realm
                            .dom
                            .as_mut()
                            .unwrap()
                            .async_scripts
                            .push((script, label, download));
                    } else {
                        deferred.push((script, DeferredPageScript::Download { label, download }));
                    }
                    return None;
                }
                let (source, script_url) =
                    loader.script(document, url, &realm.script_policy, &attributes)?;
                let source = Arc::new(source);
                if defer {
                    let task = ParseTask::start(&source, limits.source_bytes);
                    deferred.push((
                        script,
                        DeferredPageScript::Classic {
                            url: script_url,
                            source,
                            label,
                            task,
                        },
                    ));
                    return None;
                }
                (source, label, Some(script_url))
            } else {
                (
                    Arc::new(inline?),
                    format!("inline script #{script_number}"),
                    None,
                )
            };
            std::mem::swap(document, &mut realm.dom.as_mut().unwrap().document);
            if declarative {
                realm.consume_shadow_templates(Document::ROOT);
            }
            let remaining = realm.dom.as_ref().unwrap().script_steps;
            if remaining > 0 {
                let task = ParseTask::start(&source, limits.source_bytes);
                let styles = loader.styles(&realm.dom.as_ref().unwrap().document);
                let state = realm.dom.as_mut().unwrap();
                state.css_resources = styles;
                state.query_containers.get_mut().take();
                state.geometry = None;
                state.write_buffer = xml.is_none().then(String::new);
                realm.steps = remaining;
                let errors = realm.microtask_checkpoint();
                realm.dom.as_mut().unwrap().errors.extend(errors);
                realm.evaluate_page_script(script, &source, &label, task, script_url);
                realm.dom.as_mut().unwrap().script_steps = realm.steps;
            }
            std::mem::swap(document, &mut realm.dom.as_mut().unwrap().document);
            realm
                .dom
                .as_mut()
                .unwrap()
                .write_buffer
                .take()
                .filter(|source| !source.is_empty())
        };
        let document = if xml.is_some() {
            crate::html::parse_xml_with_scripts(source, initial, on_script)?
        } else {
            parse_with_initial_document(source, None, true, initial, on_script)
        };
        let state = realm.dom.as_mut().unwrap();
        state.document = document;
        state
            .document
            .set_fragment_target(state.location.fragment());
        state.css_resources = loader.document_styles(&state.document);
        state.query_containers.get_mut().take();
        state.geometry = None;
        state.ready = ReadyState::Interactive;
        let root = state.wrappers[&Document::ROOT];
        realm.steps = state.script_steps;
        if declarative {
            realm.consume_shadow_templates(Document::ROOT);
        }
        realm.navigation_milestone("domInteractive", std::time::Instant::now());
        if let Err(fault) = realm.run_custom_element_reactions() {
            let error = realm.public_error(fault);
            realm.dom.as_mut().unwrap().errors.push(error);
        }
        let state = realm.dom.as_mut().unwrap();
        let changed = state.forms.changed_selections().collect::<Vec<_>>();
        for (select, option) in changed {
            realm.reflect_single_selection(select, option);
        }
        apply_meta_script_policies(
            &realm.dom.as_ref().unwrap().document,
            &mut applied_meta,
            &mut realm.script_policy,
        );
        let state = realm.dom.as_mut().unwrap();
        state.server_headers = state.document.server_headers();
        let mut deferred = deferred.into_iter().peekable();
        while let Some((script, pending)) = deferred.next() {
            if realm.steps == 0 {
                break;
            }
            // Refill a slot when a long list of deferred scripts exceeded the
            // initial parse window. Only the current script can execute.
            if let Some((_, DeferredPageScript::Classic { source, task, .. })) = deferred.peek_mut()
                && task.is_none()
            {
                *task = ParseTask::start(source, limits.source_bytes);
            }
            match pending {
                DeferredPageScript::Download { label, download } => {
                    if let Some((source, url, task)) = download.finish(|| loader.load_cancelled()) {
                        realm.evaluate_page_script(script, &source, &label, task, Some(url));
                    }
                }
                DeferredPageScript::Classic {
                    url,
                    source,
                    label,
                    task,
                } => {
                    realm.evaluate_page_script(script, &source, &label, task, Some(url));
                }
                DeferredPageScript::Module { base, input } => {
                    realm.evaluate_module_element(script, base, input, &mut loader);
                }
            }
        }
        realm.run_inserted_scripts(&mut loader);
        extensions
            .borrow_mut()
            .run_at(realm.dom.as_mut().unwrap(), RunAt::DocumentEnd);
        realm.navigation_milestone("domContentLoadedEventStart", std::time::Instant::now());
        realm.dispatch_listeners(root, "DOMContentLoaded", true);
        extensions.borrow_mut().event(
            realm.dom.as_mut().unwrap(),
            Document::ROOT,
            "DOMContentLoaded",
            None,
            &[],
        );
        realm.navigation_milestone("domContentLoadedEventEnd", std::time::Instant::now());
        let mut page = Self { realm, extensions };
        // An eager iframe delays the parent's load event. Standalone script
        // pages have no frame loader and must still finish synchronously.
        if loader.manages_frames()
            && page.document().may_have_iframes
            && page.document().walk(Document::ROOT).any(|(_, entry)| {
                forms::is_html(entry, "iframe")
                    && !entry
                        .attribute("loading")
                        .is_some_and(|s| s.eq_ignore_ascii_case("lazy"))
            })
        {
            page.realm.dom.as_mut().unwrap().waiting_for_frames = true;
        }
        if page.ready_for_load() {
            page.complete_document_load(&mut loader);
        }
        Ok(page)
    }

    fn complete_document_load(&mut self, loader: &mut impl ParserResources) {
        // In synchronous loads, eager image requests and their events precede
        // window.load. A handler can change src; snapshot the queue length so
        // that new tasks are left for the next resource pass.
        if let Some(resources) = loader.blocking_images(self.document()) {
            self.set_resources(&resources);
            let count = self.realm.dom.as_ref().unwrap().resource_events.len();
            for _ in 0..count {
                if !self.poll_resource_event() {
                    break;
                }
            }
        }
        self.realm.dom.as_mut().unwrap().ready = ReadyState::Complete;
        self.realm
            .navigation_milestone("domComplete", std::time::Instant::now());
        self.extensions
            .borrow_mut()
            .run_at(self.realm.dom.as_mut().unwrap(), RunAt::DocumentIdle);
        let body_handler = self
            .realm
            .dom
            .as_ref()
            .unwrap()
            .document
            .walk(Document::ROOT)
            .find_map(|(id, node)| {
                forms::is_html(node, "body")
                    .then(|| {
                        node.attribute("onload")
                            .map(|source| (id, source.to_owned()))
                    })
                    .flatten()
            });
        if let Some((body, source)) = body_handler
            && self
                .realm
                .global_binding(ObjectId::GLOBAL, &"onload".into())
                .is_none()
            && self.realm.script_policy.allows_inline(&source, None, true)
        {
            let handler = format!("window.onload = function(event) {{\n{source}\n}};");
            self.realm
                .evaluate_page_script(body, &handler, "body onload", None, None);
        }
        self.realm
            .navigation_milestone("loadEventStart", std::time::Instant::now());
        self.realm
            .dispatch_listeners(ObjectId::GLOBAL, "load", false);
        self.realm
            .navigation_milestone("loadEventEnd", std::time::Instant::now());
        self.realm.run_inserted_scripts(loader);
        self.extensions
            .borrow_mut()
            .load(self.realm.dom.as_mut().unwrap());
    }

    pub(crate) fn safe_to_discard(&self) -> bool {
        !self.has_pending_fetch()
            && self.realm.worker_delay().is_none()
            && !self
                .realm
                .has_event_subscription(ObjectId::GLOBAL, "beforeunload")
            && !self
                .realm
                .has_event_subscription(ObjectId::GLOBAL, "unload")
            && !self.has_pending_window_tasks()
    }

    pub(crate) fn waiting_for_frames(&self) -> bool {
        self.realm.dom.as_ref().unwrap().waiting_for_frames
    }

    pub(crate) fn frames_ready(&mut self) {
        self.realm.dom.as_mut().unwrap().waiting_for_frames = false;
    }

    fn ready_for_load(&self) -> bool {
        let dom = self.realm.dom.as_ref().unwrap();
        dom.ready == ReadyState::Interactive
            && !dom.waiting_for_frames
            && !self.realm.frame_load_queued()
            && !self.waiting_for_scripts()
    }

    fn waiting_for_scripts(&self) -> bool {
        let dom = self.realm.dom.as_ref().unwrap();
        dom.deferred_external_scripts
            || dom.prepared_dynamic.is_some()
            || !dom.async_scripts.is_empty()
    }

    /// Headers have arrived and the page is still receiving HTTP body data.
    pub fn receiving_response_body(&self) -> bool {
        self.realm.receiving_response_body()
    }

    pub fn has_pending_fetch(&self) -> bool {
        self.realm.has_pending_fetch()
            || self.realm.has_pending_module_imports()
            || self.extensions.borrow().has_pending_fetch()
            || self.waiting_for_scripts()
            || self.needs_script_resources()
    }

    pub fn poll_fetch(&mut self) -> bool {
        let (changed, errors) = self.realm.poll_fetch();
        self.realm.dom.as_mut().unwrap().errors.extend(errors);
        let extension_changed = self
            .extensions
            .borrow_mut()
            .poll_fetch(self.realm.dom.as_mut().unwrap());
        changed
            || extension_changed
            || self.realm.has_pending_module_imports()
            || self.needs_script_resources()
    }

    pub fn needs_script_resources(&self) -> bool {
        let dom = self.realm.dom.as_ref().unwrap();
        self.ready_for_load()
            || dom.deferred_external_scripts
            || dom
                .prepared_dynamic
                .as_ref()
                .is_some_and(|(_, _, task)| task.ready())
            || dom.image_sources_changed
            || dom.image_epoch != dom.document.image_epoch
            || dom.async_scripts.iter().any(|(_, _, task)| task.ready())
    }

    pub fn has_pending_window_tasks(&self) -> bool {
        self.realm.window_task_pending()
    }

    /// Set the callback CPU allowance. Only a directly activated frame uses the full ten seconds.
    pub fn set_callback_budget(&mut self, duration: std::time::Duration) {
        self.realm.callback_budget = duration.min(std::time::Duration::from_secs(10));
    }

    pub fn next_timer_delay(&self) -> Option<std::time::Duration> {
        (self.realm.pending_intersection_notifications()
            || self.realm.window_task_pending()
            || self.realm.dom.as_ref().unwrap().has_scroll_events()
            || self.realm.has_motion_events()
            || !self.realm.dom.as_ref().unwrap().resource_events.is_empty())
        .then_some(std::time::Duration::ZERO)
        .into_iter()
        .chain(self.realm.next_timer_delay())
        .chain(self.extensions.borrow().next_timer_delay())
        .chain(self.realm.worker_delay())
        .chain(self.realm.audio_delay())
        .min()
    }

    pub(crate) fn visual_revision(&self) -> (u64, u64, usize, u64, usize, usize) {
        let dom = self.realm.dom.as_ref().unwrap();
        (
            dom.document.revision,
            dom.forms.revision,
            dom.errors.len(),
            dom.scroll.revision,
            dom.resize_observers.len(),
            dom.intersection_observers.active.len(),
        )
    }

    fn poll_resource_event(&mut self) -> bool {
        let Some((node, name)) = self.realm.dom.as_mut().unwrap().resource_events.pop_front()
        else {
            return false;
        };
        self.realm.reset_budget();
        if matches!(name, "load" | "error") {
            self.realm.finish_image_decodes(node, name == "load");
        }
        if let Ok(target) = self.realm.dom_wrapper(node) {
            self.realm
                .dispatch_event_with(target, name, false, None, &[]);
        }
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        if name == "playing" && !self.file_video_pending() {
            self.complete_file_video_start(node, None);
        }
        true
    }

    /// Run due tasks up to the host's turn budget, reporting whether the
    /// document or its external resources need refreshing before paint.
    pub fn poll_timer_batch(&mut self, started: std::time::Instant, input_waiting: bool) -> bool {
        use std::time::Duration;
        let revision = self.visual_revision();
        // Drain short tasks together. Check input between tasks even if
        // the frame still has time left.
        for index in 0..16 {
            // Resource polling can consume the whole batch allowance on large
            // pages. Always give a due timer one turn unless new input arrived.
            let reserved = index == 0 && (input_waiting || !crate::js::input::pending());
            if crate::js::input::cancelled()
                || (!reserved
                    && (crate::js::input::pending()
                        || started.elapsed() >= Duration::from_millis(12)))
                || !self.poll_timer()
            {
                break;
            }
        }
        self.visual_revision() != revision || self.needs_script_resources()
    }

    pub fn poll_timer(&mut self) -> bool {
        let window_changed = self.realm.poll_window_task();
        let scroll_changed = self.realm.poll_scroll_event();
        let motion_changed = self.realm.poll_motion_events();
        let resource_changed = self.poll_resource_event();
        let intersections_changed = self.realm.notify_intersection_observers();
        let page_changed = self.realm.poll_timer();
        let worker_changed = self.realm.poll_workers();
        let audio_changed = self.realm.poll_audio();
        let extension_changed = self
            .extensions
            .borrow_mut()
            .poll_timer(self.realm.dom.as_mut().unwrap());
        window_changed
            || scroll_changed
            || motion_changed
            || resource_changed
            || intersections_changed
            || page_changed
            || worker_changed
            || audio_changed
            || extension_changed
    }

    pub fn poll_storage(&mut self) -> bool {
        self.realm.poll_storage()
    }

    pub(crate) fn run_inserted_scripts(&mut self, mut loader: impl ParserResources) {
        self.realm.reset_budget();
        self.realm.run_inserted_scripts(&mut loader);
        if self.ready_for_load() {
            self.complete_document_load(&mut loader);
        }
    }

    pub(crate) fn translations(&mut self) -> &mut crate::hash::HashMap<NodeId, (String, String)> {
        &mut self.realm.dom.as_mut().unwrap().document.translations
    }

    pub fn document(&self) -> &Document {
        &self.realm.dom.as_ref().unwrap().document
    }

    pub fn layout(
        &self,
        viewport: crate::css::Viewport,
        measure: &mut impl crate::layout::TextMeasurer,
    ) -> crate::layout::LayoutPage {
        crate::layout::layout_with_forms(
            self.document(),
            &crate::resources::Resources::default(),
            self.forms(),
            viewport,
            measure,
        )
    }

    pub fn render_layout(
        &mut self,
        viewport: Viewport,
        measure: &mut impl crate::layout::TextMeasurer,
    ) -> crate::layout::LayoutPage {
        let resources = self.realm.dom.as_ref().unwrap().css_resources.clone();
        let (mut layout, _) = self.layout_before_scroll(viewport, &resources, measure, 1.0, false);
        self.apply_element_scroll(&mut layout);
        self.position_viewport(&mut layout, viewport);
        self.sample_viewport_intersections(&layout, viewport);
        layout
    }

    pub(crate) fn sample_viewport_intersections(
        &mut self,
        layout: &crate::layout::LayoutPage,
        viewport: Viewport,
    ) -> crate::layout::Rect {
        let visible = crate::layout::Rect {
            x: self.realm.window_scroll[0].min((layout.content_width() - viewport.width).max(0.0)),
            y: self.realm.window_scroll[1]
                .min((layout.container.height - viewport.height).max(0.0)),
            width: viewport.width,
            height: viewport.height,
        };
        self.realm.sample_intersections(layout, visible);
        visible
    }

    pub(crate) fn sample_intersections(
        &mut self,
        layout: &crate::layout::LayoutPage,
        viewport: Viewport,
        scroll: f64,
    ) {
        self.realm.sample_intersections(
            layout,
            crate::layout::Rect {
                x: self.realm.window_scroll[0],
                y: scroll,
                width: viewport.width,
                height: viewport.height,
            },
        );
    }

    pub(crate) fn observes_intersections(&self) -> bool {
        !self
            .realm
            .dom
            .as_ref()
            .unwrap()
            .intersection_observers
            .active
            .is_empty()
    }

    pub(crate) fn intersection_sample_delay(&self) -> Option<std::time::Duration> {
        self.realm
            .dom
            .as_ref()
            .unwrap()
            .intersection_observers
            .next_sample
            .map(|due| due.saturating_duration_since(std::time::Instant::now()))
    }

    pub fn enable_css_animations(&mut self) {
        self.realm
            .dom
            .as_mut()
            .unwrap()
            .animation_start
            .get_or_insert_with(std::time::Instant::now);
    }

    pub(crate) fn css_animations_enabled(&self) -> bool {
        self.realm.dom.as_ref().unwrap().animation_start.is_some()
    }

    pub(crate) fn animation_frame_delay(&self) -> Option<std::time::Duration> {
        self.realm
            .dom
            .as_ref()
            .unwrap()
            .animation_frame
            .get()
            .map(|due| due.saturating_duration_since(std::time::Instant::now()))
    }

    pub(crate) fn position_viewport(
        &self,
        layout: &mut crate::layout::LayoutPage,
        viewport: Viewport,
    ) {
        layout.position_viewport(
            viewport,
            layout.clamp_scroll(viewport, self.realm.window_scroll),
        );
    }

    pub(crate) fn layout_before_scroll(
        &mut self,
        viewport: Viewport,
        resources: &Resources,
        measure: &mut impl crate::layout::TextMeasurer,
        scale: f64,
        transparent_canvas: bool,
    ) -> (crate::layout::LayoutPage, bool) {
        use resize_observer::Broadcast;
        let layout = |page: &Self, measure: &mut _| {
            page.layout_for_paint(viewport, resources, measure, transparent_canvas)
        };
        let mut current = layout(self, measure);
        if self.realm.dom.as_ref().unwrap().resize_observers.is_empty() {
            return (current, false);
        }
        let revision = |realm: &Realm| {
            let dom = realm.dom.as_ref().unwrap();
            (dom.document.revision, dom.forms.revision)
        };
        let mut depth = 0;
        self.realm.reset_budget();
        self.realm.remember_layout_geometry(&current, viewport);
        loop {
            let before = revision(&self.realm);
            let next = self.realm.broadcast_resizes(depth, scale);
            if before != revision(&self.realm) || !self.realm.layout_geometry_current(viewport) {
                current = layout(self, measure);
                self.realm.remember_layout_geometry(&current, viewport);
            }
            match next {
                Ok(Broadcast::Stable) => return (current, false),
                Ok(Broadcast::Delivered(next)) => depth = next,
                Ok(Broadcast::Skipped) => {
                    self.realm.report_resize_loop();
                    return (current, true);
                }
                Err(fault) => {
                    let error = self.realm.public_error(fault);
                    self.realm.dom.as_mut().unwrap().errors.push(error);
                    return (current, false);
                }
            }
        }
    }

    pub(crate) fn layout_for_paint(
        &self,
        viewport: Viewport,
        resources: &Resources,
        measure: &mut impl crate::layout::TextMeasurer,
        transparent_canvas: bool,
    ) -> crate::layout::LayoutPage {
        let dom = self.realm.dom.as_ref().unwrap();
        let script_failed =
            !dom.errors.is_empty() && matches!(dom.location.scheme(), "http" | "https");
        let fallback =
            (script_failed || self.receiving_response_body() || !dom.animations.is_empty())
                .then(|| crate::layout::search::answer_fallback(&dom.document, &dom.location))
                .flatten()
                .map(|mut snapshot| {
                    self.realm.complete_answer_reveals(&mut snapshot);
                    snapshot
                })
                .or_else(|| {
                    script_failed
                        .then(|| dom.document.header_fallback(&dom.server_headers))
                        .flatten()
                });
        let (layout, animate) = crate::layout::layout_document_at(
            fallback.as_ref().unwrap_or(&dom.document),
            resources,
            &dom.forms,
            viewport,
            measure,
            script_failed,
            transparent_canvas,
            &mut dom.paint_sheets.borrow_mut(),
            dom.animation_start
                .map(|start| start.elapsed().as_secs_f64()),
            Some(std::rc::Rc::clone(&dom.css_transitions)),
        );
        let next = if animate {
            Some(std::time::Instant::now() + std::time::Duration::from_millis(17))
        } else {
            // Nothing visible moves, but scripts wait for the end.
            let change = dom.css_transitions.borrow().next_change();
            dom.animation_start.zip(change).and_then(|(start, time)| {
                let time = std::time::Duration::try_from_secs_f64(time.max(0.0)).ok()?;
                start.checked_add(time)
            })
        };
        dom.animation_frame.set(next);
        layout
    }

    pub fn errors(&self) -> &[Error] {
        if std::env::var_os("KAZE_PROFILE_ALLOCATIONS").is_some() {
            eprintln!(
                "retained allocations: {}; scopes: {} ({} free); objects: {}",
                self.realm.allocations,
                self.realm.scopes.len(),
                self.realm.free_scopes.len(),
                self.realm.objects.len(),
            );
        }
        &self.realm.dom.as_ref().unwrap().errors
    }

    pub fn take_output(&mut self) -> Vec<String> {
        self.realm.print_profile("page tasks");
        self.realm.take_output()
    }

    /// Runs a collection between tasks; callers must not hold a `Value`
    /// returned by an earlier evaluation across this call.
    pub fn collect_garbage(&mut self) {
        self.realm.collect_garbage();
    }

    pub(crate) fn trim_idle_memory(&mut self) {
        self.realm.trim_idle_heap();
        let dom = self.realm.dom.as_mut().unwrap();
        // Style queries can rebuild these from the live document. Keep the
        // current geometry for observers and scroll APIs.
        dom.measurement = None;
        dom.style_snapshot.get_mut().take();
        dom.query_containers.get_mut().take();
        // The next layout starts from scratch.
        dom.paint_sheets.get_mut().release_styles();
    }

    pub fn live_objects(&self) -> usize {
        self.realm.live_objects()
    }

    pub fn live_scopes(&self) -> usize {
        self.realm.live_scopes()
    }

    pub fn evaluate(&mut self, source: &str) -> Result<Value, Error> {
        self.realm.evaluate(source)
    }

    pub fn click(&mut self, id: NodeId) -> Result<bool, Error> {
        self.pointer_click(id, PointerClick::default())
    }

    pub(crate) fn has_click_handler(&self, id: NodeId) -> bool {
        let dom = self.realm.dom.as_ref().unwrap();
        let Some(&target) = dom.wrappers.get(&id) else {
            return false;
        };
        dom.events.has_listener(&"click".into(), target)
            || self.realm.callable(
                &self
                    .realm
                    .property(&Value::Object(target), &"onclick".into()),
            )
    }

    pub(crate) fn pointer_click(&mut self, id: NodeId, input: PointerClick) -> Result<bool, Error> {
        self.finish_pointer_click(id, input, false)
    }

    pub(crate) fn pointer_event(&mut self, id: NodeId, name: &str, [x, y]: [f64; 2], held: bool) {
        self.realm.reset_budget();
        let id = self
            .realm
            .dom
            .as_ref()
            .unwrap()
            .pointer_capture
            .get(&1)
            .copied()
            .unwrap_or(id);
        let Ok(target) = self.realm.dom_wrapper(id) else {
            return;
        };
        let extra = [
            (
                "button",
                Value::Number(if name == "pointermove" { -1.0 } else { 0.0 }),
            ),
            ("buttons", Value::Number(if held { 1.0 } else { 0.0 })),
            ("clientX", Value::Number(x)),
            ("clientY", Value::Number(y)),
            ("pointerId", Value::Number(1.0)),
            ("pointerType", Value::String("mouse".into())),
            ("isPrimary", Value::Boolean(true)),
        ];
        self.realm
            .dispatch_event_with(target, name, true, None, &extra);
        if matches!(name, "pointerup" | "pointercancel") {
            let _ = self.realm.capture_pointer(1, None);
        }
        let errors = self.realm.microtask_checkpoint();
        self.realm.dom.as_mut().unwrap().errors.extend(errors);
    }

    pub(crate) fn finish_pointer_click(
        &mut self,
        id: NodeId,
        input: PointerClick,
        already_pressed: bool,
    ) -> Result<bool, Error> {
        self.realm.reset_budget();
        // A text run can be the deepest layout hit, but pointer events
        // target its owning element. Keep the actual descendant for delegation.
        let doc = self.document();
        let id = std::iter::once(id)
            .chain(forms::ancestors(doc, id))
            .find(|&node| doc.node(node).name().is_some())
            .unwrap_or(id);
        if matches!(
            doc.node(id).name(),
            Some("input" | "button" | "textarea" | "select")
        ) && forms::disabled(doc, id)
        {
            return Ok(false);
        }
        let target = self
            .realm
            .dom_wrapper(id)
            .map_err(|fault| self.realm.public_error(fault))?;
        let name = if input.middle { "auxclick" } else { "click" };
        let [x, y] = input.viewport_point.unwrap_or_default();
        let mut extra = [
            (
                "buttons",
                Value::Number(if input.middle { 0.0 } else { 1.0 }),
            ),
            (
                "button",
                Value::Number(if input.middle { 1.0 } else { 0.0 }),
            ),
            ("ctrlKey", Value::Boolean(input.control)),
            ("shiftKey", Value::Boolean(input.shift)),
            ("altKey", Value::Boolean(input.alt)),
            ("metaKey", Value::Boolean(input.meta)),
            ("clientX", Value::Number(x)),
            ("clientY", Value::Number(y)),
            ("pointerId", Value::Number(1.0)),
            ("pointerType", Value::String("mouse".into())),
            ("isPrimary", Value::Boolean(true)),
            (
                "detail",
                Value::Number(if input.viewport_point.is_some() {
                    1.0
                } else {
                    0.0
                }),
            ),
        ];
        let previous_active = if !input.middle {
            let forms = &mut self.realm.dom.as_mut().unwrap().forms;
            forms.revision += 1;
            forms.active.replace(id)
        } else {
            None
        };
        if !input.middle {
            self.realm.activate_audio();
            self.realm.activate_site_permissions();
            let mouse_down = already_pressed
                || self
                    .realm
                    .dispatch_event_with(target, "pointerdown", true, None, &extra);
            if mouse_down
                && self
                    .realm
                    .dispatch_event_with(target, "mousedown", true, None, &extra)
                && input.viewport_point.is_some()
            {
                let doc = self.document();
                let focus = std::iter::once(id)
                    .chain(forms::ancestors(doc, id))
                    .find(|&node| forms::focusable(doc, node));
                self.realm.dom.as_mut().unwrap().forms.pointer_focus = true;
                let _ = self.realm.update_focus(focus);
            }
            extra[0].1 = Value::Number(0.0);
            self.realm
                .dispatch_event_with(target, "pointerup", true, None, &extra);
            if mouse_down {
                self.realm
                    .dispatch_event_with(target, "mouseup", true, None, &extra);
            }
        }
        let allowed = self.activation_click(id, target, name, &extra);
        if !input.middle {
            let forms = &mut self.realm.dom.as_mut().unwrap().forms;
            forms.active = previous_active;
            forms.revision += 1;
        }
        let errors = self.realm.microtask_checkpoint();
        self.realm.dom.as_mut().unwrap().errors.extend(errors);
        let allowed = allowed?;
        if !allowed || input.middle {
            return Ok(allowed);
        }
        // A label forwards a click, not a second pointerdown/up sequence.
        let doc = self.document();
        let label = std::iter::once(id)
            .chain(forms::ancestors(doc, id))
            .find(|&n| {
                matches!(
                    doc.node(n).name(),
                    Some("label" | "input" | "button" | "select" | "textarea" | "a" | "summary")
                )
            });
        if let Some(label) = label.filter(|&n| forms::is_html(doc.node(n), "label"))
            && let Some(control) = forms::label_control(doc, label)
            && !forms::disabled(doc, control)
        {
            self.realm
                .focus_control(control)
                .map_err(|f| self.realm.public_error(f))?;
            let wrapper = self
                .realm
                .dom_wrapper(control)
                .map_err(|f| self.realm.public_error(f))?;
            let result = self.activation_click(control, wrapper, "click", &extra);
            let errors = self.realm.microtask_checkpoint();
            self.realm.dom.as_mut().unwrap().errors.extend(errors);
            return result;
        }
        Ok(true)
    }

    fn activation_click(
        &mut self,
        id: NodeId,
        target: ObjectId,
        name: &str,
        extra: &[(&str, Value)],
    ) -> Result<bool, Error> {
        let change = if name == "click" {
            self.realm.pre_check(id)
        } else {
            None
        };
        self.realm.dom.as_mut().unwrap().allow_popup = name == "click";
        let allowed = self
            .realm
            .dispatch_event_with(target, name, true, None, extra);
        self.realm.dom.as_mut().unwrap().allow_popup = false;
        let extension_allowed = self.extensions.borrow_mut().event(
            self.realm.dom.as_mut().unwrap(),
            id,
            name,
            None,
            extra,
        );
        let allowed = allowed && extension_allowed;
        if allowed && name == "click" {
            self.realm
                .invoke_target(id)
                .map_err(|f| self.realm.public_error(f))?;
            if forms::is_image_submitter(self.document().node(id)) {
                let coordinate = |key| {
                    extra
                        .iter()
                        .find_map(|(k, v)| match v {
                            Value::Number(n) if *k == key => Some(*n),
                            _ => None,
                        })
                        .unwrap_or_default()
                };
                self.realm
                    .activate_image_button(id, Some([coordinate("clientX"), coordinate("clientY")]))
                    .map_err(|f| self.realm.public_error(f))?;
            }
            self.realm
                .activate_reset(id)
                .map_err(|f| self.realm.public_error(f))?;
        }
        if self.realm.finish_check(id, change, allowed) {
            self.event(id, "input", None)?;
            self.change_control(id)?;
        }
        Ok(allowed)
    }

    pub(crate) fn keyboard(&mut self, id: NodeId, event: &KeyboardInput) -> bool {
        let forms = &mut self.realm.dom.as_mut().unwrap().forms;
        if std::mem::take(&mut forms.pointer_focus) {
            forms.revision += 1;
        }
        self.realm.reset_budget();
        let Ok(target) = self.realm.dom_wrapper(id) else {
            return false;
        };
        let key = event.modifiers;
        let extra = [
            ("key", Value::String(event.key.as_str().into())),
            ("code", Value::String(event.code.as_str().into())),
            ("keyCode", Value::Number(event.legacy.into())),
            ("which", Value::Number(event.legacy.into())),
            ("repeat", Value::Boolean(event.repeat)),
            ("shiftKey", Value::Boolean(key.shift)),
            ("ctrlKey", Value::Boolean(key.control)),
            ("altKey", Value::Boolean(key.alt)),
            ("metaKey", Value::Boolean(key.meta)),
            ("isComposing", Value::Boolean(false)),
        ];
        if event.release {
            self.realm
                .dispatch_event_with(target, "keyup", true, None, &extra);
            return false;
        }
        self.realm.activate_audio();
        self.realm.activate_site_permissions();
        if !self
            .realm
            .dispatch_event_with(target, "keydown", true, None, &extra)
        {
            return false;
        }
        key.control
            || key.alt
            || key.meta
            || (event.key.chars().count() != 1 && event.key != "Enter")
            || self
                .realm
                .dispatch_event_with(target, "keypress", true, None, &extra)
    }

    pub(crate) fn set_caret(&mut self, id: NodeId, anchor: usize, end: usize) {
        let dom = self.realm.dom.as_mut().unwrap();
        let value = dom.forms.value(&dom.document, id);
        let units = |n| value.chars().take(n).map(char::len_utf16).sum::<usize>();
        let start = units(anchor.min(end));
        let finish = if anchor == end {
            start
        } else {
            units(anchor.max(end))
        };
        let range = (
            start,
            finish,
            if anchor > end { "backward" } else { "none" },
        );
        let forms = &mut dom.forms;
        forms.text_ranges.insert(id, range);
        forms.caret = Some((id, anchor, end));
        forms.revision = forms.revision.wrapping_add(1);
    }

    pub(crate) fn input_text(
        &mut self,
        id: NodeId,
        kind: &str,
        data: Option<&str>,
        original: &str,
        value: String,
        end: usize,
    ) -> bool {
        self.realm.reset_budget();
        let Ok(target) = self.realm.dom_wrapper(id) else {
            return false;
        };
        let extra = [
            ("inputType", Value::String(kind.into())),
            (
                "data",
                data.map_or(Value::Null, |s| Value::String(s.into())),
            ),
        ];
        if kind != "insertLineBreak"
            && !self
                .realm
                .dispatch_event_with(target, "beforeinput", true, None, &extra)
        {
            return false;
        }
        let dom = self.realm.dom.as_mut().unwrap();
        if dom.forms.value(&dom.document, id) != original
            || dom.document.node(id).attribute("readonly").is_some()
            || forms::disabled(&dom.document, id)
        {
            return false;
        }
        dom.forms.set_value(&dom.document, id, value);
        dom.forms.user_edited.insert(id);
        self.set_caret(id, end, end);
        self.realm
            .dispatch_event_with(target, "input", true, None, &extra);
        true
    }

    pub(crate) fn enter_key(
        &mut self,
        id: NodeId,
        key: EnterKey,
        multiline: bool,
    ) -> Result<bool, Error> {
        self.realm.reset_budget();
        let target = self
            .realm
            .dom_wrapper(id)
            .map_err(|fault| self.realm.public_error(fault))?;
        let extra = [
            ("key", Value::String("Enter".into())),
            (
                "code",
                Value::String(if key.keypad { "NumpadEnter" } else { "Enter" }.into()),
            ),
            ("keyCode", Value::Number(13.0)),
            ("which", Value::Number(13.0)),
            (
                "location",
                Value::Number(if key.keypad { 3.0 } else { 0.0 }),
            ),
            ("shiftKey", Value::Boolean(key.shift)),
            ("ctrlKey", Value::Boolean(key.control)),
            ("altKey", Value::Boolean(key.alt)),
            ("metaKey", Value::Boolean(key.meta)),
            ("isComposing", Value::Boolean(false)),
        ];
        self.realm.activate_audio();
        self.realm.activate_site_permissions();
        let mut allowed = self
            .realm
            .dispatch_event_with(target, "keydown", true, None, &extra);
        if allowed && !key.control && !key.alt && !key.meta {
            allowed = self
                .realm
                .dispatch_event_with(target, "keypress", true, None, &extra);
        }
        if allowed && multiline {
            allowed = self.realm.dispatch_event_with(
                target,
                "beforeinput",
                true,
                None,
                &[
                    ("inputType", Value::String("insertLineBreak".into())),
                    ("data", Value::Null),
                ],
            );
        }
        Ok(allowed)
    }

    pub(crate) fn forms(&self) -> &FormState {
        &self.realm.dom.as_ref().unwrap().forms
    }

    pub(crate) fn hover_element(&mut self, hovered: Option<NodeId>) -> bool {
        let forms = &mut self.realm.dom.as_mut().unwrap().forms;
        forms.set_hovered(hovered)
    }

    pub(crate) fn focus_element(&mut self, focused: Option<NodeId>) -> Result<(), Error> {
        self.realm.reset_budget();
        self.realm
            .update_focus(focused)
            .map_err(|fault| self.realm.public_error(fault))
    }

    pub(crate) fn align_control(&mut self, id: NodeId, alignment: crate::layout::TextAlignment) {
        let forms = &mut self.realm.dom.as_mut().unwrap().forms;
        forms.text_alignments.insert(id, alignment);
        forms.revision = forms.revision.wrapping_add(1);
    }

    pub fn edit_control(&mut self, id: NodeId, value: String) -> Result<(), Error> {
        let dom = self.realm.dom.as_mut().unwrap();
        dom.forms.set_value(&dom.document, id, value);
        dom.forms.user_edited.insert(id);
        self.event(id, "input", None)?;
        Ok(())
    }

    pub(crate) fn select_files(
        &mut self,
        id: NodeId,
        files: Vec<forms::SelectedFile>,
    ) -> Result<(), Error> {
        self.realm.reset_budget();
        let dom = self.realm.dom.as_mut().unwrap();
        dom.forms
            .set_files(&dom.document, id, files)
            .map_err(|message| Error::new(ErrorKind::Range, message))?;
        dom.forms.user_edited.insert(id);
        self.realm
            .input_files(id, true)
            .map_err(|fault| self.realm.public_error(fault))?;
        self.event(id, "input", None)?;
        self.change_control(id)
    }

    pub(crate) fn validate_form(
        &mut self,
        form: NodeId,
        submitter: Option<NodeId>,
    ) -> Result<bool, Error> {
        self.realm.reset_budget();
        self.realm
            .validate_form_controls(form, submitter)
            .map_err(|fault| self.realm.public_error(fault))
    }

    pub(crate) fn take_validation_message(&mut self) -> Option<(NodeId, String)> {
        self.realm.dom.as_mut().unwrap().validation_message.take()
    }

    pub(crate) fn change_control(&mut self, id: NodeId) -> Result<(), Error> {
        self.event(id, "change", None)?;
        Ok(())
    }

    pub(crate) fn toggle_details(&mut self, details: NodeId) {
        let dom = self.realm.dom.as_mut().unwrap();
        let open = dom.document.node(details).attribute("open").is_some();
        self.realm
            .set_dom_attribute(details, "open".into(), (!open).then(String::new));
    }

    /// Move a slider as the user does. `position` runs from 0 to 1 along the
    /// track. Returns whether the value changed.
    pub(crate) fn slide_range(&mut self, id: NodeId, position: f64) -> Result<bool, Error> {
        let dom = self.realm.dom.as_mut().unwrap();
        let node = dom.document.node(id);
        if !forms::is_range(node) || forms::disabled(&dom.document, id) {
            return Ok(false);
        }
        let [min, max] = forms::range_limits(node);
        self.set_range(id, min + (max - min) * position.clamp(0.0, 1.0))
    }

    fn set_range(&mut self, id: NodeId, value: f64) -> Result<bool, Error> {
        let dom = self.realm.dom.as_mut().unwrap();
        let before = dom.forms.value(&dom.document, id).into_owned();
        dom.forms.set_value(&dom.document, id, value.to_string());
        dom.forms.user_edited.insert(id);
        if *dom.forms.value(&dom.document, id) == *before {
            return Ok(false);
        }
        self.event(id, "input", None)?;
        Ok(true)
    }

    /// Let an arrow or paging key change a focused slider or closed
    /// drop-down list. Returns whether the key belongs to the control, even
    /// when its value is already at the end.
    pub(crate) fn control_key(&mut self, id: NodeId, key: &str) -> Result<bool, Error> {
        let dom = self.realm.dom.as_ref().unwrap();
        let doc = &dom.document;
        let node = doc.node(id);
        if forms::disabled(doc, id) {
            return Ok(false);
        }
        if forms::is_range(node) {
            let value = dom.forms.value(doc, id).parse().unwrap_or(0.0);
            let backwards = std::iter::once(id)
                .chain(forms::ancestors(doc, id))
                .find_map(|node| doc.node(node).attribute("dir"))
                .is_some_and(|dir| dir.eq_ignore_ascii_case("rtl"));
            let Some(value) = forms::range_key(node, value, key, backwards) else {
                return Ok(false);
            };
            if self.set_range(id, value)? {
                self.change_control(id)?;
            }
            return Ok(true);
        }
        if !forms::is_dropdown(node)
            || !matches!(
                key,
                "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight" | "Home" | "End"
            )
        {
            return Ok(false);
        }
        let options = forms::select_options(doc, id);
        let current = dom.forms.selection(doc, id, &options).first().copied();
        if let Some(option) = forms::arrow_option(doc, id, current, key) {
            self.choose_option(id, option)?;
        }
        Ok(true)
    }

    pub(crate) fn choose_option(&mut self, select: NodeId, option: NodeId) -> Result<(), Error> {
        let dom = self.realm.dom.as_ref().unwrap();
        let doc = &dom.document;
        let options = forms::select_options(doc, select);
        if !forms::is_html(doc.node(select), "select")
            || forms::disabled(doc, select)
            || !options.contains(&option)
            || forms::option_disabled(doc, option, select)
            || dom.forms.selection(doc, select, &options).first() == Some(&option)
        {
            return Ok(());
        }
        self.realm.update_selection(select, Some(option));
        self.realm
            .dom
            .as_mut()
            .unwrap()
            .forms
            .user_edited
            .insert(select);
        self.event(select, "input", None)?;
        self.change_control(select)
    }

    pub(crate) fn choose_options(
        &mut self,
        select: NodeId,
        chosen: Vec<NodeId>,
    ) -> Result<(), Error> {
        let dom = self.realm.dom.as_mut().unwrap();
        let doc = &dom.document;
        if !forms::is_html(doc.node(select), "select")
            || doc.node(select).attribute("multiple").is_none()
            || forms::disabled(doc, select)
        {
            return Ok(());
        }
        let options = forms::select_options(doc, select);
        if chosen.len() > options.len()
            || chosen
                .iter()
                .any(|id| !options.contains(id) || forms::option_disabled(doc, *id, select))
        {
            return Ok(());
        }
        let previous = dom.forms.selection(doc, select, &options);
        let chosen = options
            .into_iter()
            .filter(|id| {
                chosen.contains(id)
                    || forms::option_disabled(doc, *id, select) && previous.contains(id)
            })
            .collect::<Vec<_>>();
        if chosen == previous {
            return Ok(());
        }
        dom.forms.select(select, chosen);
        dom.forms.user_edited.insert(select);
        self.event(select, "input", None)?;
        self.change_control(select)
    }

    pub(crate) fn submit(
        &mut self,
        form: NodeId,
        submitter: Option<NodeId>,
    ) -> Result<bool, Error> {
        self.event(form, "submit", submitter)
    }

    pub(crate) fn submit_dialog(
        &mut self,
        form: NodeId,
        submitter: Option<NodeId>,
    ) -> Result<(), Error> {
        self.realm
            .finish_dialog_submission(form, submitter)
            .map_err(|fault| self.realm.public_error(fault))
    }

    fn event(&mut self, id: NodeId, name: &str, submitter: Option<NodeId>) -> Result<bool, Error> {
        self.realm.reset_budget();
        let wrapper = self
            .realm
            .dom_wrapper(id)
            .map_err(|fault| self.realm.public_error(fault))?;
        let page_submitter = submitter
            .map(|id| self.realm.dom_wrapper(id))
            .transpose()
            .map_err(|fault| self.realm.public_error(fault))?;
        let page_allowed = self
            .realm
            .dispatch_event(wrapper, name, true, page_submitter);
        let extension_allowed = self.extensions.borrow_mut().event(
            self.realm.dom.as_mut().unwrap(),
            id,
            name,
            submitter,
            &[],
        );
        Ok(page_allowed && extension_allowed)
    }
}

fn is_module_script(kind: Option<&str>) -> bool {
    kind.is_some_and(|kind| kind.trim().eq_ignore_ascii_case("module"))
}

fn classic_javascript(media: Option<&str>) -> bool {
    let Some(media) = media else { return true };
    let media = media.trim_matches(|ch| matches!(ch, ' ' | '\t' | '\r' | '\n' | '\x0c'));
    matches!(
        media.to_ascii_lowercase().as_str(),
        "" | "application/ecmascript"
            | "application/javascript"
            | "application/x-ecmascript"
            | "application/x-javascript"
            | "text/ecmascript"
            | "text/javascript"
            | "text/javascript1.0"
            | "text/javascript1.1"
            | "text/javascript1.2"
            | "text/javascript1.3"
            | "text/javascript1.4"
            | "text/javascript1.5"
            | "text/jscript"
            | "text/livescript"
            | "text/x-ecmascript"
            | "text/x-javascript"
    )
}

const REFLECTED_BOOLEAN_ATTRIBUTES: &[(&str, &[&str])] = &[
    (
        "disabled",
        &[
            "button", "fieldset", "input", "link", "optgroup", "option", "select", "textarea",
        ],
    ),
    ("required", &["input", "select", "textarea"]),
    ("multiple", &["input", "select"]),
    ("readOnly", &["input", "textarea"]),
    ("noValidate", &["form"]),
    ("formNoValidate", &["button", "input"]),
];

fn reflects_boolean_attribute(node: &crate::html::Node, name: &str) -> bool {
    REFLECTED_BOOLEAN_ATTRIBUTES
        .iter()
        .any(|(key, tags)| *key == name && tags.iter().any(|tag| forms::is_html(node, tag)))
}

impl Realm {
    fn print_profile(&mut self, label: &str) {
        if let Some(profile) = self.profile.as_mut()
            && !profile.is_empty()
        {
            let total: u32 = profile.values().sum();
            let mut rows: Vec<_> = profile.drain().collect();
            rows.sort_by(|left, right| right.1.cmp(&left.1));
            eprintln!("KAZE_PROFILE {} samples for {}", total, label);
            for ((name, offset), count) in rows.into_iter().take(12) {
                eprintln!(
                    "KAZE_PROFILE   {count:5} {:>5.1}% {name}@{offset}",
                    count as f64 * 100.0 / total.max(1) as f64
                );
            }
        }
    }

    pub(super) fn set_document_location(&mut self, url: &url::Url) {
        if let Some(dom) = &mut self.dom {
            dom.location.clone_from(url);
            if let Some(cookies) = &mut dom.cookies {
                cookies.url.clone_from(url);
            }
        }
        self.update_fetch_source(url);
        self.update_storage_source(Arc::from(url.as_str()));
    }

    fn install_body_error_handler(&mut self) {
        let dom = self.dom.as_mut().unwrap();
        if dom.body_error_checked {
            return;
        }
        let Some((_, body)) = dom
            .document
            .walk(Document::ROOT)
            .find(|(_, node)| forms::is_html(node, "body"))
        else {
            return;
        };
        dom.body_error_checked = true;
        let Some(source) = body.attribute("onerror") else {
            return;
        };
        if source.len() > self.limits.source_bytes
            || !self.script_policy.allows_inline(source, None, true)
        {
            return;
        }
        // The legacy Window error handler receives five arguments.
        let handler = match super::parser::parse_dynamic_function(
            "event,source,lineno,colno,error",
            source,
        ) {
            Ok(function) => self.function_object(super::Closure {
                function,
                scope: self.intrinsics.scope,
            }),
            Err(_) => Ok(Value::Null),
        };
        let result = handler
            .and_then(|handler| self.assign_property(ObjectId::GLOBAL, "onerror".into(), handler));
        if let Err(fault) = result {
            let error = self.public_error(fault);
            self.dom.as_mut().unwrap().errors.push(error);
        }
    }

    pub(super) fn report_page_result(
        &mut self,
        result: RuntimeResult<Value>,
        script_url: Option<url::Url>,
    ) -> Result<Value, Error> {
        // Report the original thrown value before converting it to console text.
        // The final response URL matters when a classic script was redirected.
        match result {
            Ok(value) => Ok(value),
            Err(fault) => {
                let error = self.public_error(fault.clone());
                let location = &self.dom.as_ref().unwrap().location;
                let muted = script_url
                    .as_ref()
                    .is_some_and(|url| url.scheme() != "data" && url.origin() != location.origin());
                let url = script_url.unwrap_or_else(|| location.clone());
                let report = if error.kind == ErrorKind::Limit
                    || !self.has_event_subscription(ObjectId::GLOBAL, "error")
                {
                    Ok(true)
                } else if muted {
                    self.dispatch_script_error(Value::Null, "Script error.", "")
                } else {
                    self.rejection_reason(fault).and_then(|value| {
                        self.dispatch_script_error(
                            value,
                            &format!("Uncaught {error}"),
                            url.as_str(),
                        )
                    })
                };
                match report {
                    Ok(false) => Ok(Value::Undefined),
                    Ok(true) => Err(error),
                    Err(fault) => Err(self.public_error(fault)),
                }
            }
        }
    }

    fn evaluate_page_script(
        &mut self,
        script: NodeId,
        source: &str,
        label: &str,
        task: Option<ParseTask>,
        script_url: Option<url::Url>,
    ) {
        if self.allocation_profile.is_some() {
            eprintln!("{label}, allocated {}", self.allocations);
        }
        if self.trace_enabled {
            let path = format!("/tmp/hayate-script-{}.js", source.len());
            let _ = std::fs::write(&path, source);
            eprintln!("KAZE_SCRIPT {} {} {}", source.len(), path, label);
        }
        let previous = self.dom.as_mut().unwrap().current_script.replace(script);
        self.install_body_error_handler();
        self.reset_budget();
        crate::console_log::event("script", format_args!("start {} bytes", source.len()));
        let started = std::time::Instant::now();
        let prepared = task.and_then(ParseTask::finish).map(|result| {
            result.map(|script| {
                for (function, plan) in script.plans {
                    self.function_plans.insert(&function, plan);
                }
                script.statements
            })
        });
        let result = self.execute_parsed(source, || {
            prepared.unwrap_or_else(|| super::parser::parse(source))
        });
        crate::console_log::event(
            "script",
            format_args!(
                "{} bytes {}ms ok={}",
                source.len(),
                started.elapsed().as_millis(),
                result.is_ok()
            ),
        );
        if self.trace_enabled {
            eprintln!(
                "KAZE_SCRIPT_TIME {:.1}ms {}",
                started.elapsed().as_secs_f64() * 1000.0,
                label
            );
        }
        self.print_profile(label);
        self.dom.as_mut().unwrap().current_script = previous;
        let result = self.report_page_result(result, script_url);
        if let Err(mut error) = self.complete_evaluation(result) {
            if std::env::var_os("KAZE_TRACE").is_some() {
                if let Some(offset) = error.offset {
                    let start = offset.saturating_sub(60);
                    let end = (offset + 90).min(source.len());
                    if let Some(excerpt) = source.get(start..end) {
                        error.message.push_str(&format!("\n  near {:?}", excerpt));
                    }
                }
            }
            error.message.push_str(" (");
            error.message.push_str(label);
            error.message.push(')');
            self.dom.as_mut().unwrap().errors.push(error);
        }
    }

    fn evaluate_module_element(
        &mut self,
        script: NodeId,
        base: url::Url,
        input: ModuleInput,
        loader: &mut impl ParserResources,
    ) {
        let external = matches!(&input, ModuleInput::External(..));
        let input_label = match &input {
            ModuleInput::External(src, _) => Some(src.clone()),
            ModuleInput::Inline(..) => None,
        };
        let started = std::time::Instant::now();
        let result = match input {
            ModuleInput::External(src, attributes) => {
                match crate::browser::resource_address(&base, &src) {
                    Some(url) => {
                        self.run_module_script(base, Some(url), None, Some(&attributes), loader)
                    }
                    None => Err(Error::new(ErrorKind::Type, "invalid module script URL")),
                }
            }
            ModuleInput::Inline(source, attributes) => {
                self.run_module_script(base, None, Some(&source), Some(&attributes), loader)
            }
        };
        if self.trace_enabled {
            eprintln!(
                "KAZE_MODULE_TIME {:.1}ms {}",
                started.elapsed().as_secs_f64() * 1000.0,
                match &input_label {
                    Some(label) => label.as_str(),
                    None => "inline module",
                }
            );
        }
        let event = if let Err(mut error) = result {
            error.message.push_str(" (module script)");
            self.dom.as_mut().unwrap().errors.push(error);
            "error"
        } else {
            "load"
        };
        if external && let Ok(target) = self.dom_wrapper(script) {
            self.dispatch_listeners(target, event, false);
        }
    }

    fn run_inserted_scripts(&mut self, loader: &mut impl ParserResources) {
        self.dom.as_mut().unwrap().deferred_external_scripts = false;
        // Async scripts may finish out of source order. A dynamically inserted
        // script prepared during parsing retains its place until first paint.
        while self.steps > 0 {
            let dom = self.dom.as_mut().unwrap();
            let (id, label, download) = if let Some(index) = dom
                .async_scripts
                .iter()
                .position(|(_, _, task)| task.ready())
            {
                dom.async_scripts.remove(index)
            } else if dom
                .prepared_dynamic
                .as_ref()
                .is_some_and(|(_, _, task)| task.ready())
                && loader.can_load_external_scripts()
            {
                dom.prepared_dynamic.take().unwrap()
            } else {
                break;
            };
            let source = download.finish(|| loader.load_cancelled());
            let loaded = source.is_some();
            if let Some((text, url, task)) = source {
                self.evaluate_page_script(id, &text, &label, task, Some(url));
            }
            if let Ok(target) = self.dom_wrapper(id) {
                self.dispatch_listeners(target, if loaded { "load" } else { "error" }, false);
            }
        }
        if self.dom.as_ref().unwrap().prepared_dynamic.is_some() {
            // Waiting keeps load pending, but should not cause a redraw or
            // block timers and input on every turn of the event loop.
            return;
        }
        while self.steps > 0 {
            let dom = self.dom.as_ref().unwrap();
            // Most page turns have no inserted scripts. Avoid walking
            // the entire DOM just to discover that the set is empty.
            let pending = if dom.inserted_scripts.is_empty() {
                None
            } else {
                dom.document.walk(Document::ROOT).find(|(id, node)| {
                    dom.inserted_scripts.contains(id)
                        && node.attribute("nomodule").is_none()
                        && (classic_javascript(node.attribute("type"))
                            || is_module_script(node.attribute("type")))
                        && (node.attribute("src").is_some() || !node.children.is_empty())
                })
            };
            let Some((id, node)) = pending else {
                if !self.run_inserted_stylesheets(loader) && !self.run_pending_module_import(loader)
                {
                    break;
                }
                continue;
            };
            let src = node.attribute("src");
            if let Some(src) = src.filter(|src| !src.trim().is_empty()) {
                // Interactive pages can also discover scripts after first
                // paint. Use the bounded parser download pool then too.
                let can_execute = loader.can_load_external_scripts();
                let asynchronous = node.attribute("async").is_some();
                if (!can_execute || asynchronous)
                    && classic_javascript(node.attribute("type"))
                    && let Some(download) = loader.download_classic(
                        &dom.document,
                        src,
                        &self.script_policy,
                        &ScriptAttributes::from_node(node, true),
                        self.limits.source_bytes,
                    )
                {
                    let name = src
                        .split('?')
                        .next()
                        .unwrap_or(src)
                        .rsplit('/')
                        .next()
                        .unwrap_or(src);
                    let label = format!("dynamically inserted script {name:?}");
                    let dom = self.dom.as_mut().unwrap();
                    dom.inserted_scripts.remove(&id);
                    if asynchronous {
                        dom.async_scripts.push((id, label, download));
                        continue;
                    }
                    dom.prepared_dynamic = Some((id, label, download));
                    break;
                }
                if !can_execute {
                    self.dom.as_mut().unwrap().deferred_external_scripts = true;
                    break;
                }
            }
            if src.is_none()
                && !self.script_policy.allows_inline(
                    &dom.document.text_content(id),
                    node.attribute("nonce"),
                    false,
                )
            {
                self.dom.as_mut().unwrap().inserted_scripts.remove(&id);
                if self.charge(1).is_err() {
                    break;
                }
                continue;
            }
            let attributes = ScriptAttributes::from_node(node, true);
            if is_module_script(node.attribute("type")) {
                let base = loader.module_base(&dom.document);
                let input = match src {
                    Some(url) => ModuleInput::External(url.to_owned(), attributes),
                    None => ModuleInput::Inline(dom.document.text_content(id), attributes),
                };
                self.dom.as_mut().unwrap().inserted_scripts.remove(&id);
                if self.charge(1).is_err() {
                    break;
                }
                self.evaluate_module_element(id, base, input, loader);
                continue;
            }
            let label = src.map(|src| {
                src.split('?')
                    .next()
                    .unwrap_or(src)
                    .rsplit('/')
                    .next()
                    .unwrap_or(src)
                    .to_owned()
            });
            let source = match src {
                Some(src) if !src.trim().is_empty() => loader
                    .script(&dom.document, src, &self.script_policy, &attributes)
                    .map(|(text, url)| (text, Some(url))),
                Some(_) => None,
                None => Some((dom.document.text_content(id), None)),
            };
            self.dom.as_mut().unwrap().inserted_scripts.remove(&id);
            if let Some((source, url)) = &source {
                let label = label.as_ref().map_or_else(
                    || "dynamically inserted script".to_owned(),
                    |name| format!("dynamically inserted script {name:?}"),
                );
                self.evaluate_page_script(id, source, &label, None, url.clone());
            } else if self.charge(1).is_err() {
                break;
            }
            if label.is_some()
                && let Ok(target) = self.dom_wrapper(id)
            {
                self.dispatch_listeners(
                    target,
                    if source.is_some() { "load" } else { "error" },
                    false,
                );
            }
        }
    }

    fn run_inserted_stylesheets(&mut self, loader: &mut impl ParserResources) -> bool {
        let dom = self.dom.as_ref().unwrap();
        if dom.inserted_stylesheets.is_empty() {
            return false;
        }
        let pending = dom
            .document
            .walk(Document::ROOT)
            .filter_map(|(id, node)| {
                let last = dom.inserted_stylesheets.get(&id)?;
                let reference = node
                    .attribute("href")
                    .filter(|href| !href.trim().is_empty())?;
                let stylesheet = node
                    .attribute("rel")?
                    .split_ascii_whitespace()
                    .any(|rel| rel.eq_ignore_ascii_case("stylesheet"));
                (stylesheet && last.as_deref() != Some(reference))
                    .then(|| (id, reference.to_owned()))
            })
            .collect::<Vec<_>>();
        if pending.is_empty() || self.charge(pending.len()).is_err() {
            return false;
        }
        let dom = self.dom.as_mut().unwrap();
        dom.css_resources = loader.styles(&dom.document);
        dom.query_containers.get_mut().take();
        dom.geometry = None;
        dom.frame_layout = None;
        for (id, reference) in pending {
            let dom = self.dom.as_mut().unwrap();
            dom.inserted_stylesheets.insert(id, Some(reference));
            let loaded = dom.css_resources.styles.contains_key(&id);
            if let Ok(target) = self.dom_wrapper(id) {
                self.dispatch_listeners(target, if loaded { "load" } else { "error" }, false);
            }
        }
        true
    }

    fn validate_control(&mut self, node: NodeId, report: bool) -> RuntimeResult<bool> {
        let dom = self.dom.as_ref().unwrap();
        let invalid = if forms::is_html(dom.document.node(node), "form") {
            dom.forms.invalid_controls(&dom.document, node)
        } else if forms::will_validate(&dom.document, node)
            && !dom.forms.validity(&dom.document, node).valid()
        {
            vec![node]
        } else {
            Vec::new()
        };
        let mut first = None;
        for &id in &invalid {
            let wrapper = self.dom_wrapper(id)?;
            if self.fire_event(wrapper, "invalid", false, None, &[], true) && first.is_none() {
                first = Some(id);
            }
        }
        if report && let Some(id) = first {
            self.update_focus(Some(id))?;
            let dom = self.dom.as_mut().unwrap();
            let message = dom.forms.validation_message(&dom.document, id);
            dom.validation_message = Some((id, message));
        }
        Ok(invalid.is_empty())
    }

    // Labels can activate controls without a layout box. Only move
    // focus when the control itself is visible and rendered.
    fn focus_control(&mut self, node: NodeId) -> RuntimeResult<()> {
        let doc = &self.dom.as_ref().unwrap().document;
        if !forms::focusable(doc, node) {
            return Ok(());
        }
        let ancestors = forms::ancestors(doc, node)
            .take_while(|&id| id != Document::ROOT)
            .collect::<Vec<_>>();
        if self.computed_css(Some((node, None)))?.is_some_and(|style| {
            !style.visible
                || matches!(
                    style.display,
                    crate::css::Display::None | crate::css::Display::Contents
                )
        }) {
            return Ok(());
        }
        for ancestor in ancestors {
            if self
                .computed_css(Some((ancestor, None)))?
                .is_some_and(|style| style.display == crate::css::Display::None)
            {
                return Ok(());
            }
        }
        self.update_focus(Some(node))
    }

    fn update_focus(&mut self, target: Option<NodeId>) -> RuntimeResult<()> {
        let dom = self.dom.as_mut().unwrap();
        let previous = dom.forms.focused(&dom.document);
        if previous == target {
            return Ok(());
        }
        dom.forms.focus = target;
        if let Some(previous) = previous {
            let wrapper = self.dom_wrapper(previous)?;
            self.fire_event(wrapper, "blur", false, None, &[], false);
            self.fire_event(wrapper, "focusout", true, None, &[], false);
        }
        if let Some(target) = target
            && self.dom.as_ref().unwrap().forms.focus == Some(target)
        {
            let wrapper = self.dom_wrapper(target)?;
            self.fire_event(wrapper, "focus", false, None, &[], false);
            self.fire_event(wrapper, "focusin", true, None, &[], false);
        }
        Ok(())
    }

    fn reflect_single_selection(&mut self, select: NodeId, option: Option<NodeId>) {
        let dom = self.dom.as_mut().unwrap();
        let before = dom.document.node_count();
        let remaining = self.limits.allocations.saturating_sub(self.allocations);
        dom.document
            .reflect_single_selection(select, option, remaining);
        self.allocations += dom.document.node_count() - before;
    }

    fn update_selection(&mut self, select: NodeId, option: Option<NodeId>) {
        self.dom
            .as_mut()
            .unwrap()
            .forms
            .select(select, option.into_iter().collect());
        self.reflect_single_selection(select, option);
    }

    pub(super) fn install_navigator(
        &mut self,
        user_agent: &str,
        preferences: std::sync::Arc<crate::browser::settings::Settings>,
    ) {
        let navigator = self.builtin(ObjectKind::Ordinary);
        self.brand_platform_object(navigator, "Navigator");
        let language = preferences.preferred_language();
        let languages = self
            .array_values([Value::String(language.as_str().into())].into_iter())
            .unwrap_or(Value::Undefined);
        self.web_user_agent = user_agent.to_owned();
        let identity = preferences.platform.identity(user_agent);
        let agent = &identity.user_agent;
        self.web_time_zone = preferences
            .time_zone
            .as_deref()
            .and_then(|name| jiff::tz::TimeZone::get(name).ok());
        self.web_preferences = preferences;
        let version = agent.strip_prefix("Mozilla/").unwrap_or(agent).to_owned();
        for (key, value) in [
            ("userAgent", Value::String(agent.as_str().into())),
            ("appVersion", Value::String(version.as_str().into())),
            ("appName", Value::String("Netscape".into())),
            ("appCodeName", Value::String("Mozilla".into())),
            ("product", Value::String("Gecko".into())),
            ("productSub", Value::String(identity.product_sub.into())),
            ("vendor", Value::String(identity.vendor.into())),
            ("vendorSub", Value::String("".into())),
            ("onLine", Value::Boolean(true)),
            ("cookieEnabled", Value::Boolean(true)),
            ("webdriver", Value::Boolean(false)),
            ("hardwareConcurrency", Value::Number(8.0)),
            ("deviceMemory", Value::Number(8.0)),
            (
                "maxTouchPoints",
                Value::Number(if cfg!(target_os = "android") && identity.mobile {
                    5.0
                } else {
                    0.0
                }),
            ),
            ("language", Value::String(language.as_str().into())),
            ("languages", languages),
            (
                "platform",
                Value::String(identity.navigator_platform.into()),
            ),
        ] {
            self.objects[navigator.0]
                .properties
                .insert(key.into(), value);
            self.objects[navigator.0].descriptors.insert(
                key.into(),
                super::properties::Attributes::data(false, true, true),
            );
        }
        let prototype = self.objects[navigator.0].prototype.unwrap();
        self.platform_fields(prototype, "Navigator", "userAgent appVersion appName appCodeName product productSub vendor vendorSub onLine cookieEnabled webdriver hardwareConcurrency deviceMemory maxTouchPoints language languages platform", "");
        self.install_navigator_extras(navigator, &identity);
        #[cfg(any(target_os = "linux", windows))]
        self.install_webgpu(navigator);
        self.define_global("navigator", navigator);
    }

    fn install_dom(
        &mut self,
        user_agent: &str,
        preferences: std::sync::Arc<crate::browser::settings::Settings>,
    ) {
        // The DOM is built with `Realm.dom` still empty, so a collection in
        // the middle would not see the prototypes created here as roots.
        let installing = self.installing;
        self.installing = true;
        self.install_navigator(user_agent, preferences);
        let root = self.builtin(ObjectKind::DomNode(Document::ROOT));
        self.define_global("document", root);
        self.define_global("window", ObjectId::GLOBAL);
        self.define_global("self", ObjectId::GLOBAL);
        self.define_global("parent", ObjectId::GLOBAL);
        self.define_global("top", ObjectId::GLOBAL);
        self.install_window_api();
        for name in [
            "onhashchange",
            "onpopstate",
            "onunload",
            "onbeforeunload",
            "onunhandledrejection",
            "onrejectionhandled",
            "onpointerdown",
            "ontouchstart",
        ] {
            let _ = self.set_property(ObjectId::GLOBAL, name.into(), Value::Null);
        }
        let location = self.builtin(ObjectKind::Location);
        self.brand_platform_object(location, "Location");
        for (name, method, length) in [
            ("assign", LocationMethod::Assign, 1.0),
            ("replace", LocationMethod::Replace, 1.0),
            ("reload", LocationMethod::Reload, 0.0),
            ("toString", LocationMethod::ToString, 0.0),
        ] {
            let function = self.builtin(ObjectKind::Native(Native::Location(method)));
            let object = &mut self.objects[function.0];
            object
                .properties
                .insert("name".into(), Value::String(name.into()));
            object
                .properties
                .insert("length".into(), Value::Number(length));
            for key in ["name", "length"] {
                object.descriptors.insert(
                    key.into(),
                    super::properties::Attributes::data(false, false, true),
                );
            }
            self.objects[location.0]
                .properties
                .insert(name.into(), Value::Object(function));
        }
        self.define_global("location", location);
        let css = self.builtin(ObjectKind::Ordinary);
        let supports = self.builtin(ObjectKind::Native(Native::CssSupports));
        let function = &mut self.objects[supports.0];
        function
            .properties
            .insert("name".into(), Value::String("supports".into()));
        function
            .properties
            .insert("length".into(), Value::Number(1.0));
        for key in ["name", "length"] {
            function.descriptors.insert(
                key.into(),
                super::properties::Attributes::data(false, false, true),
            );
        }
        self.objects[css.0]
            .properties
            .insert("supports".into(), Value::Object(supports));
        self.install_css_register(css);
        self.symbol_property(
            css,
            self.symbol_key(super::symbols::WellKnown::ToStringTag),
            Value::String("CSS".into()),
            super::properties::Attributes::data(false, false, true),
        );
        self.define_global("CSS", css);
        // Chrome Web Store's install button drives chrome.webstore.install();
        // expose the same shape so the page can hand the install to Hayate.
        let webstore = self.builtin(ObjectKind::Ordinary);
        let install = self.function_builtin("install", 3, Native::WebstoreInstall);
        self.install_builtin_method(webstore, "install", install);
        let chrome = self.builtin(ObjectKind::Ordinary);
        self.objects[chrome.0]
            .properties
            .insert("webstore".into(), Value::Object(webstore));
        self.define_global("chrome", chrome);
        let mut methods = HashMap::default();
        let all = [
            DomMethod::Node,
            DomMethod::Element,
            DomMethod::HtmlElement,
            DomMethod::Document,
            DomMethod::DocumentFragment,
            DomMethod::CreateDocumentFragment,
            DomMethod::CreateComment,
            DomMethod::CloneNode,
            DomMethod::InsertBefore,
            DomMethod::MoveBefore,
            DomMethod::ReplaceChild,
            DomMethod::Append,
            DomMethod::Prepend,
            DomMethod::ReplaceChildren,
            DomMethod::Before,
            DomMethod::After,
            DomMethod::ReplaceWith,
            DomMethod::QuerySelectorAll,
            DomMethod::Matches,
            DomMethod::Closest,
            DomMethod::CollectionItem,
            DomMethod::CollectionNamedItem,
            DomMethod::Contains,
            DomMethod::CompareDocumentPosition,
            DomMethod::LookupPrefix,
            DomMethod::LookupNamespaceUri,
            DomMethod::IsDefaultNamespace,
            DomMethod::IsEqualNode,
            DomMethod::AttachShadow,
            DomMethod::GetRootNode,
            DomMethod::GetElementById,
            DomMethod::GetElementsByName,
            DomMethod::GetElementsByTagName,
            DomMethod::GetElementsByTagNameNs,
            DomMethod::GetElementsByClassName,
            DomMethod::HasChildNodes,
            DomMethod::IsSameNode,
            DomMethod::Normalize,
            DomMethod::CreateProcessingInstruction,
            DomMethod::CreateDocumentType,
            DomMethod::CreateDocument,
            DomMethod::AdoptNode,
            DomMethod::SubstringData,
            DomMethod::AppendData,
            DomMethod::InsertData,
            DomMethod::DeleteData,
            DomMethod::ReplaceData,
            DomMethod::QuerySelector,
            DomMethod::OpenDocument,
            DomMethod::CloseDocument,
            DomMethod::Write,
            DomMethod::Writeln,
            DomMethod::CreateElement,
            DomMethod::CreateElementNs,
            DomMethod::CreateAttribute,
            DomMethod::CreateAttributeNs,
            DomMethod::CreateEvent,
            DomMethod::CreateTextNode,
            DomMethod::CreateCdataSection,
            DomMethod::GetAttribute,
            DomMethod::HasAttribute,
            DomMethod::SetAttribute,
            DomMethod::RemoveAttribute,
            DomMethod::GetAttributeNode,
            DomMethod::GetAttributeNodeNs,
            DomMethod::SetAttributeNode,
            DomMethod::GetAttributeNs,
            DomMethod::HasAttributeNs,
            DomMethod::SetAttributeNs,
            DomMethod::RemoveAttributeNs,
            DomMethod::RemoveAttributeNode,
            DomMethod::SetAttributeNodeNs,
            DomMethod::GetAttributeNames,
            DomMethod::HasAttributes,
            DomMethod::GetClientRects,
            DomMethod::ScrollIntoViewIfNeeded,
            DomMethod::CheckVisibility,
            DomMethod::ToggleAttribute,
            DomMethod::InsertAdjacentHtml,
            DomMethod::InsertAdjacentText,
            DomMethod::InsertAdjacentElement,
            DomMethod::AppendChild,
            DomMethod::RemoveChild,
            DomMethod::Remove,
            DomMethod::Click,
            DomMethod::Focus,
            DomMethod::Blur,
            DomMethod::CheckValidity,
            DomMethod::ReportValidity,
            DomMethod::SelectText,
            DomMethod::SetSelectionRange,
            DomMethod::SetCustomValidity,
            DomMethod::Submit,
            DomMethod::RequestSubmit,
            DomMethod::ResetForm,
            DomMethod::StepUp,
            DomMethod::StepDown,
            DomMethod::GetBoundingClientRect,
            DomMethod::ScrollIntoView,
            DomMethod::Scroll,
            DomMethod::ScrollTo,
            DomMethod::ScrollBy,
            DomMethod::ElementFromPoint,
            DomMethod::ElementsFromPoint,
            DomMethod::Animate,
            DomMethod::GetAnimations,
        ];
        for method in all {
            let arity = match method {
                DomMethod::Animate
                | DomMethod::SetCustomValidity
                | DomMethod::CreateCdataSection => 1,
                DomMethod::GetElementsByTagNameNs
                | DomMethod::ElementFromPoint
                | DomMethod::ElementsFromPoint
                | DomMethod::CreateProcessingInstruction
                | DomMethod::IsSameNode
                | DomMethod::MoveBefore => 2,
                DomMethod::CreateDocument => 3,
                DomMethod::CreateDocumentType => 3,
                DomMethod::AdoptNode => 1,
                DomMethod::AppendData => 1,
                DomMethod::CollectionNamedItem => 1,
                DomMethod::SubstringData => 2,
                DomMethod::InsertData => 2,
                DomMethod::DeleteData => 2,
                DomMethod::ReplaceData => 3,
                DomMethod::Normalize | DomMethod::HasChildNodes => 0,
                DomMethod::CompareDocumentPosition
                | DomMethod::IsEqualNode
                | DomMethod::GetElementsByClassName => 1,
                DomMethod::CreateElementNs
                | DomMethod::SetAttribute
                | DomMethod::GetAttributeNodeNs
                | DomMethod::GetAttributeNs
                | DomMethod::HasAttributeNs
                | DomMethod::RemoveAttributeNs
                | DomMethod::CreateAttributeNs => 2,
                DomMethod::CreateElement
                | DomMethod::CreateAttribute
                | DomMethod::SetAttributeNode
                | DomMethod::LookupPrefix
                | DomMethod::IsDefaultNamespace
                | DomMethod::LookupNamespaceUri
                | DomMethod::GetAttributeNode
                | DomMethod::GetAttribute
                | DomMethod::HasAttribute
                | DomMethod::RemoveAttribute
                | DomMethod::RemoveAttributeNode
                | DomMethod::ToggleAttribute
                | DomMethod::Matches
                | DomMethod::Closest
                | DomMethod::CreateEvent
                | DomMethod::SetAttributeNodeNs => 1,
                DomMethod::SetAttributeNs => 3,
                _ => 0,
            };
            let id = self.function_builtin(method.name(), arity, Native::Dom(method));
            methods.insert(method.name(), (method, id));
        }
        let events = self.install_events(true);
        self.install_screen();
        self.install_messaging();
        self.install_worker_api(events.target_prototype);
        self.install_form_api(events.target_prototype);
        self.install_misc_api(events.target_prototype);
        self.install_capture(events.target_prototype);
        self.install_audio(events.target_prototype);
        let abort = self.install_abort(events.target_prototype);
        let node_prototype = self.builtin(ObjectKind::Ordinary);
        let first_child = self.function_builtin("get firstChild", 0, Native::NodeFirstChild);
        self.define_accessor(
            node_prototype,
            "firstChild",
            Value::Object(first_child),
            None,
            true,
        );
        let document_prototype = self.builtin(ObjectKind::Ordinary);
        let referrer = self.function_builtin("get referrer", 0, Native::DocumentReferrer);
        self.define_accessor(
            document_prototype,
            "referrer",
            Value::Object(referrer),
            None,
            true,
        );
        let all = self.function_builtin("get all", 0, Native::DocumentAll);
        self.define_accessor(document_prototype, "all", Value::Object(all), None, true);
        let images = self.function_builtin("get images", 0, Native::DocumentImages);
        self.define_accessor(
            document_prototype,
            "images",
            Value::Object(images),
            None,
            true,
        );
        self.install_dom_parser();
        let implementation = self.builtin(ObjectKind::DomImplementation(Document::ROOT));
        self.brand_platform_object(implementation, "DOMImplementation");
        let implementation_prototype = self.objects[implementation.0].prototype.unwrap();
        let dataset_prototype = self.platform_interface("DOMStringMap", None);
        let validity_prototype = self.platform_interface("ValidityState", None);
        let create_document = self.function_builtin(
            "createHTMLDocument",
            0,
            Native::Dom(DomMethod::CreateHtmlDocument),
        );
        self.install_builtin_method(
            implementation_prototype,
            "createHTMLDocument",
            create_document,
        );
        for (method, arity) in [
            (DomMethod::CreateDocument, 2),
            (DomMethod::CreateDocumentType, 3),
            (DomMethod::HasFeature, 0),
        ] {
            let name = method.name();
            let function = self.function_builtin(name, arity, Native::Dom(method));
            self.install_builtin_method(implementation_prototype, name, function);
        }
        let fragment_prototype = self.builtin(ObjectKind::Ordinary);
        let shadow_prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[shadow_prototype.0].prototype = Some(fragment_prototype);
        for name in ["elementFromPoint", "elementsFromPoint"] {
            self.install_builtin_method(shadow_prototype, name, methods[name].1);
        }
        let shadow_constructor =
            self.function_builtin("ShadowRoot", 0, Native::Dom(DomMethod::Node));
        self.link_constructor(shadow_constructor, shadow_prototype);
        self.define_global("ShadowRoot", shadow_constructor);
        let element_prototype = self.builtin(ObjectKind::Ordinary);
        let html_element_prototype = self.builtin(ObjectKind::Ordinary);
        // Polyfills copy the original descriptors before patching prototypes.
        // The saved accessors must keep using the underlying DOM after a patch.
        for (prototype, names) in [
            (
                node_prototype,
                &[
                    "nodeType",
                    "nodeName",
                    "ownerDocument",
                    "parentNode",
                    "parentElement",
                    "lastChild",
                    "nextSibling",
                    "previousSibling",
                    "childNodes",
                    "textContent",
                    "isConnected",
                ][..],
            ),
            (
                element_prototype,
                &[
                    "previousElementSibling",
                    "nextElementSibling",
                    "className",
                    "innerHTML",
                    "shadowRoot",
                ][..],
            ),
            (shadow_prototype, &["innerHTML"][..]),
            (document_prototype, &["designMode"][..]),
            (html_element_prototype, &["innerText", "lang"][..]),
        ]
        .into_iter()
        .chain(
            [element_prototype, document_prototype, fragment_prototype]
                .into_iter()
                .map(|p| {
                    (
                        p,
                        &[
                            "firstElementChild",
                            "lastElementChild",
                            "children",
                            "childElementCount",
                        ][..],
                    )
                }),
        ) {
            for &name in names {
                let getter = self.function_builtin(
                    &format!("get {name}"),
                    0,
                    Native::TreeProperty(name, false),
                );
                let setter = matches!(
                    name,
                    "className" | "innerHTML" | "textContent" | "innerText" | "lang" | "designMode"
                )
                .then(|| {
                    Value::Object(self.function_builtin(
                        &format!("set {name}"),
                        1,
                        Native::TreeProperty(name, true),
                    ))
                });
                self.define_accessor(prototype, name, Value::Object(getter), setter, true);
            }
        }
        let svg_element_prototype = self.builtin(ObjectKind::Ordinary);
        let mut svg_prototypes = HashMap::default();
        let input_prototype = self.builtin(ObjectKind::Ordinary);
        let iframe_prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[iframe_prototype.0].prototype = Some(html_element_prototype);
        self.install_iframe_accessors(iframe_prototype);
        let script_prototype = self.install_script_element(html_element_prototype);
        let dialog_prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[dialog_prototype.0].prototype = Some(html_element_prototype);
        let dialog_constructor =
            self.function_builtin("HTMLDialogElement", 0, Native::Dom(DomMethod::HtmlElement));
        self.link_constructor(dialog_constructor, dialog_prototype);
        self.define_global("HTMLDialogElement", dialog_constructor);
        for method in [
            DomMethod::ShowDialog,
            DomMethod::ShowDialogModal,
            DomMethod::CloseDialog,
        ] {
            let function = self.function_builtin(method.name(), 0, Native::Dom(method));
            self.install_builtin_method(dialog_prototype, method.name(), function);
        }
        let node_list_prototype = self.builtin(ObjectKind::Ordinary);
        let html_collection_prototype = self.builtin(ObjectKind::Ordinary);
        let all_prototype = self.builtin(ObjectKind::Ordinary);
        let named_node_map_prototype = self.builtin(ObjectKind::Ordinary);
        let array = self.intrinsics.array_prototype.unwrap();
        let Some(Value::Object(values)) = self.own_property(array, &"values".into()) else {
            unreachable!("array iterator installed before the DOM");
        };
        for (name, prototype) in [
            ("NodeList", node_list_prototype),
            ("HTMLCollection", html_collection_prototype),
            ("HTMLAllCollection", all_prototype),
            ("NamedNodeMap", named_node_map_prototype),
        ] {
            let constructor = self.function_builtin(name, 0, Native::Dom(DomMethod::HtmlElement));
            self.link_constructor(constructor, prototype);
            self.define_global(name, constructor);
            self.install_iterator_alias(prototype, values);
        }
        self.dom_interface_tag(named_node_map_prototype, "NamedNodeMap");
        self.install_named_node_map(named_node_map_prototype);
        self.dom_interface_tag(all_prototype, "HTMLAllCollection");
        for name in ["item", "namedItem"] {
            self.install_builtin_method(all_prototype, name, methods[name].1);
            self.install_builtin_method(html_collection_prototype, name, methods[name].1);
        }
        for name in ["keys", "values", "entries", "forEach"] {
            let Some(Value::Object(method)) = self.own_property(array, &name.into()) else {
                unreachable!("array method installed before the DOM");
            };
            self.install_builtin_method(node_list_prototype, name, method);
        }
        for &method in DomMethod::ELEMENT_METHODS {
            let name = method.name();
            self.install_builtin_method(element_prototype, name, methods[name].1);
        }
        let webkit_matches =
            self.function_builtin("webkitMatchesSelector", 1, Native::Dom(DomMethod::Matches));
        self.install_builtin_method(element_prototype, "webkitMatchesSelector", webkit_matches);
        let token_prototype = self.install_tokens(element_prototype);
        self.objects[node_prototype.0].prototype = Some(events.target_prototype);
        self.objects[document_prototype.0].prototype = Some(node_prototype);
        let get_title = self.function_builtin("get title", 0, Native::Dom(DomMethod::GetTitle));
        let set_title = self.function_builtin("set title", 1, Native::Dom(DomMethod::SetTitle));
        self.define_accessor(
            document_prototype,
            "title",
            Value::Object(get_title),
            Some(Value::Object(set_title)),
            true,
        );
        self.objects[fragment_prototype.0].prototype = Some(node_prototype);
        self.objects[element_prototype.0].prototype = Some(node_prototype);
        self.objects[html_element_prototype.0].prototype = Some(element_prototype);
        self.objects[svg_element_prototype.0].prototype = Some(element_prototype);
        let character_data_prototype = self.builtin(ObjectKind::Ordinary);
        let text_prototype = self.builtin(ObjectKind::Ordinary);
        let comment_prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[character_data_prototype.0].prototype = Some(node_prototype);
        self.objects[text_prototype.0].prototype = Some(character_data_prototype);
        self.objects[comment_prototype.0].prototype = Some(character_data_prototype);
        for (name, method, prototype) in [
            ("Text", DomMethod::Text, text_prototype),
            ("Comment", DomMethod::Comment, comment_prototype),
        ] {
            let constructor = self.function_builtin(name, 0, Native::Dom(method));
            self.link_constructor(constructor, prototype);
            self.define_global(name, constructor);
        }
        let character_data =
            self.function_builtin("CharacterData", 0, Native::Dom(DomMethod::HtmlElement));
        self.link_constructor(character_data, character_data_prototype);
        self.define_global("CharacterData", character_data);
        // Interfaces that sites feature-detect even though they cannot be
        // constructed (the shady DOM polyfill walks `window[name].prototype`).
        let cdata_prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[cdata_prototype.0].prototype = Some(text_prototype);
        let instruction_prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[instruction_prototype.0].prototype = Some(character_data_prototype);
        self.install_processing_instruction(instruction_prototype);
        let doctype_prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[doctype_prototype.0].prototype = Some(node_prototype);
        let attr_prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[attr_prototype.0].prototype = Some(node_prototype);
        self.dom_interface_tag(attr_prototype, "Attr");
        let unknown_prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[unknown_prototype.0].prototype = Some(html_element_prototype);
        for (name, prototype) in [
            ("CDATASection", cdata_prototype),
            ("DocumentType", doctype_prototype),
            ("Attr", attr_prototype),
            ("HTMLUnknownElement", unknown_prototype),
        ] {
            let constructor = self.function_builtin(name, 0, Native::Dom(DomMethod::HtmlElement));
            self.link_constructor(constructor, prototype);
            self.define_global(name, constructor);
        }
        // Element interfaces exist so `element instanceof HTMLDivElement` and the
        // `'HTMLTemplateElement' in window` probes behave like a browser. Tags
        // with dedicated prototypes (img, canvas, input, iframe, script, dialog,
        // form, select, textarea, button) keep their own interfaces.
        const ELEMENT_INTERFACES: &[(&str, &[&str])] = &[
            ("HTMLAnchorElement", &["a"]),
            ("HTMLAreaElement", &["area"]),
            ("HTMLBRElement", &["br"]),
            ("HTMLBaseElement", &["base"]),
            ("HTMLBodyElement", &["body"]),
            ("HTMLDListElement", &["dl"]),
            ("HTMLDataElement", &["data"]),
            ("HTMLDataListElement", &["datalist"]),
            ("HTMLDetailsElement", &["details"]),
            ("HTMLDivElement", &["div"]),
            ("HTMLEmbedElement", &["embed"]),
            ("HTMLFieldSetElement", &["fieldset"]),
            ("HTMLHRElement", &["hr"]),
            ("HTMLHeadElement", &["head"]),
            ("HTMLHeadingElement", &["h1", "h2", "h3", "h4", "h5", "h6"]),
            ("HTMLHtmlElement", &["html"]),
            ("HTMLLIElement", &["li"]),
            ("HTMLLabelElement", &["label"]),
            ("HTMLLegendElement", &["legend"]),
            ("HTMLLinkElement", &["link"]),
            ("HTMLMapElement", &["map"]),
            ("HTMLMenuElement", &["menu"]),
            ("HTMLMetaElement", &["meta"]),
            ("HTMLMeterElement", &["meter"]),
            ("HTMLModElement", &["del", "ins"]),
            ("HTMLOListElement", &["ol"]),
            ("HTMLObjectElement", &["object"]),
            ("HTMLOptGroupElement", &["optgroup"]),
            ("HTMLOptionElement", &["option"]),
            ("HTMLOutputElement", &["output"]),
            ("HTMLParagraphElement", &["p"]),
            ("HTMLPictureElement", &["picture"]),
            ("HTMLPreElement", &["pre"]),
            ("HTMLProgressElement", &["progress"]),
            ("HTMLQuoteElement", &["blockquote", "q"]),
            ("HTMLSlotElement", &["slot"]),
            ("HTMLSourceElement", &["source"]),
            ("HTMLSpanElement", &["span"]),
            ("HTMLStyleElement", &["style"]),
            ("HTMLTableCaptionElement", &["caption"]),
            ("HTMLTableCellElement", &["td", "th"]),
            ("HTMLTableColElement", &["col", "colgroup"]),
            ("HTMLTableElement", &["table"]),
            ("HTMLTableRowElement", &["tr"]),
            ("HTMLTableSectionElement", &["tbody", "thead", "tfoot"]),
            ("HTMLTemplateElement", &["template"]),
            ("HTMLTimeElement", &["time"]),
            ("HTMLTitleElement", &["title"]),
            ("HTMLTrackElement", &["track"]),
            ("HTMLUListElement", &["ul"]),
            ("HTMLVideoElement", &["video"]),
            ("HTMLAudioElement", &["audio"]),
            ("HTMLFontElement", &["font"]),
            ("HTMLDirectoryElement", &["dir"]),
            ("HTMLMarqueeElement", &["marquee"]),
            ("HTMLFrameSetElement", &["frameset"]),
            ("HTMLFrameElement", &["frame"]),
            ("HTMLParamElement", &["param"]),
            ("HTMLBaseFontElement", &["basefont"]),
            ("HTMLContentElement", &[]),
            ("HTMLShadowElement", &["shadow"]),
        ];
        let mut element_prototypes = HashMap::default();
        for (name, tags) in ELEMENT_INTERFACES {
            let prototype = self.builtin(ObjectKind::Ordinary);
            self.objects[prototype.0].prototype = Some(html_element_prototype);
            let constructor = self.function_builtin(name, 0, Native::Dom(DomMethod::HtmlElement));
            self.link_constructor(constructor, prototype);
            self.define_global(name, constructor);
            self.dom_interface_tag(prototype, name);
            if matches!(*name, "HTMLAnchorElement" | "HTMLAreaElement") {
                for field in [
                    "protocol", "username", "password", "host", "hostname", "port", "pathname",
                    "search", "hash", "origin",
                ] {
                    let get = self.function_builtin(
                        &format!("get {field}"),
                        0,
                        Native::Hyperlink(field, false),
                    );
                    let set = (field != "origin").then(|| {
                        Value::Object(self.function_builtin(
                            &format!("set {field}"),
                            1,
                            Native::Hyperlink(field, true),
                        ))
                    });
                    self.define_accessor(prototype, field, Value::Object(get), set, true);
                }
            }
            self.install_table_api(prototype, tags);
            for tag in *tags {
                element_prototypes.insert(*tag, prototype);
            }
        }
        // `HTMLMediaElement` is the shared base of audio/video.
        let media_prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[media_prototype.0].prototype = Some(html_element_prototype);
        let media_constructor =
            self.function_builtin("HTMLMediaElement", 0, Native::Dom(DomMethod::HtmlElement));
        self.link_constructor(media_constructor, media_prototype);
        self.define_global("HTMLMediaElement", media_constructor);
        for tag in ["video", "audio"] {
            if let Some(&prototype) = element_prototypes.get(tag) {
                self.objects[prototype.0].prototype = Some(media_prototype);
            }
        }
        // `Window` is an interface object even though it cannot be constructed;
        // the shady DOM polyfill walks `window.Window.prototype`.
        let window_prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[window_prototype.0].prototype = Some(events.target_prototype);
        let window_constructor =
            self.function_builtin("Window", 0, Native::Dom(DomMethod::HtmlElement));
        self.link_constructor(window_constructor, window_prototype);
        self.define_global("Window", window_constructor);
        // `XMLSerializer` serializes a node with the HTML serializer.
        let serializer_prototype = self.builtin(ObjectKind::Ordinary);
        let serializer =
            self.function_builtin("XMLSerializer", 0, Native::Dom(DomMethod::XmlSerializer));
        self.link_constructor(serializer, serializer_prototype);
        self.define_global("XMLSerializer", serializer);
        let serialize = self.function_builtin(
            "serializeToString",
            1,
            Native::Dom(DomMethod::SerializeHtml),
        );
        self.install_builtin_method(serializer_prototype, "serializeToString", serialize);
        self.xml_serializer_prototype = Some(serializer_prototype);
        let _ = self.evaluate_builtin(&crate::js::runtime::scripts::CHARACTER_DATA);
        let split_text = self.function_builtin("splitText", 1, Native::Dom(DomMethod::SplitText));
        self.install_builtin_method(text_prototype, "splitText", split_text);
        // Event handler content properties, so `"onclick" in element` mirrors a
        // browser. Frameworks probe these before choosing how to bind events.
        for &name in handlers::EVENT_HANDLERS {
            for prototype in [element_prototype, html_element_prototype] {
                self.objects[prototype.0]
                    .properties
                    .insert(name.into(), Value::Null);
                self.objects[prototype.0].descriptors.insert(
                    name.into(),
                    super::properties::Attributes::data(true, false, true),
                );
            }
        }
        for prototype in [document_prototype, ObjectId::GLOBAL] {
            for name in ["onbeforeinput", "oninput", "onchange"] {
                self.objects[prototype.0]
                    .properties
                    .insert(name.into(), Value::Null);
                self.objects[prototype.0].descriptors.insert(
                    name.into(),
                    super::properties::Attributes::data(true, false, true),
                );
            }
        }

        self.objects[input_prototype.0].prototype = Some(html_element_prototype);
        self.objects[root.0].prototype = Some(document_prototype);
        for (&name, &(method, id)) in &methods {
            for (prototype, kind, active) in [
                (node_prototype, NodeKind::Comment(String::new()), false),
                (document_prototype, NodeKind::Document, true),
                (fragment_prototype, NodeKind::Fragment, false),
            ] {
                if method.on_prototype(&kind, active) {
                    self.objects[prototype.0]
                        .properties
                        .insert(name.into(), Value::Object(id));
                    self.objects[prototype.0].descriptors.insert(
                        name.into(),
                        super::properties::Attributes::data(true, true, true),
                    );
                }
            }
        }

        for (name, prototype) in [
            ("Node", node_prototype),
            ("Element", element_prototype),
            ("HTMLElement", html_element_prototype),
            ("Document", document_prototype),
            ("DocumentFragment", fragment_prototype),
        ] {
            let (_, constructor) = methods[name];
            self.link_constructor(constructor, prototype);
            self.define_global(name, constructor);
        }
        let (_, document_constructor) = methods["Document"];
        for name in ["HTMLDocument", "XMLDocument"] {
            self.define_global(name, document_constructor);
        }
        let node_types = [
            ("ELEMENT_NODE", 1),
            ("ATTRIBUTE_NODE", 2),
            ("TEXT_NODE", 3),
            ("CDATA_SECTION_NODE", 4),
            ("ENTITY_REFERENCE_NODE", 5),
            ("ENTITY_NODE", 6),
            ("PROCESSING_INSTRUCTION_NODE", 7),
            ("COMMENT_NODE", 8),
            ("DOCUMENT_NODE", 9),
            ("DOCUMENT_TYPE_NODE", 10),
            ("DOCUMENT_FRAGMENT_NODE", 11),
            ("NOTATION_NODE", 12),
        ];
        for (name, flag) in POSITION_FLAGS.into_iter().chain(node_types) {
            for target in [node_prototype, methods["Node"].1] {
                self.objects[target.0]
                    .properties
                    .insert(name.into(), Value::Number(f64::from(flag)));
                self.objects[target.0].descriptors.insert(
                    name.into(),
                    super::properties::Attributes::data(false, true, false),
                );
            }
        }
        self.objects[methods["Element"].1.0].prototype = Some(methods["Node"].1);
        self.objects[methods["HTMLElement"].1.0].prototype = Some(methods["Element"].1);
        {
            let constructor =
                self.function_builtin("SVGElement", 0, Native::Dom(DomMethod::HtmlElement));
            self.link_constructor(constructor, svg_element_prototype);
            self.define_global("SVGElement", constructor);
            let mut parents = vec![("SVGElement", constructor, svg_element_prototype)];
            for (name, parent, tags) in SVG_INTERFACES {
                let (_, parent, inherited) = *parents
                    .iter()
                    .find(|(known, ..)| known == parent)
                    .expect("SVG interfaces are listed after their parents");
                let prototype = self.builtin(ObjectKind::Ordinary);
                self.objects[prototype.0].prototype = Some(inherited);
                let constructor =
                    self.function_builtin(name, 0, Native::Dom(DomMethod::HtmlElement));
                self.objects[constructor.0].prototype = Some(parent);
                self.link_constructor(constructor, prototype);
                self.define_global(name, constructor);
                self.dom_interface_tag(prototype, name);
                parents.push((name, constructor, prototype));
                for tag in *tags {
                    svg_prototypes.insert(*tag, prototype);
                }
            }
        }
        for (name, tags) in [
            ("HTMLIFrameElement", &["iframe"][..]),
            ("HTMLInputElement", &["input"][..]),
            ("HTMLTextAreaElement", &["textarea"][..]),
            ("HTMLSelectElement", &["select"][..]),
            ("HTMLButtonElement", &["button"][..]),
            ("HTMLFormElement", &["form"][..]),
        ] {
            let prototype = match name {
                "HTMLInputElement" => input_prototype,
                "HTMLIFrameElement" => iframe_prototype,
                _ => {
                    let prototype = self.builtin(ObjectKind::Ordinary);
                    self.objects[prototype.0].prototype = Some(html_element_prototype);
                    prototype
                }
            };
            let constructor = self.function_builtin(name, 0, Native::Dom(DomMethod::HtmlElement));
            self.link_constructor(constructor, prototype);
            self.define_global(name, constructor);
            self.dom_interface_tag(prototype, name);
            for tag in tags {
                element_prototypes.insert(*tag, prototype);
            }
            if matches!(name, "HTMLTextAreaElement" | "HTMLInputElement") {
                self.install_builtin_method(prototype, "select", methods["select"].1);
            }
            if name == "HTMLTextAreaElement" {
                let get = self.function_builtin(
                    "get defaultValue",
                    0,
                    Native::TreeProperty("defaultValue", false),
                );
                let set = self.function_builtin(
                    "set defaultValue",
                    1,
                    Native::TreeProperty("defaultValue", true),
                );
                self.define_accessor(
                    prototype,
                    "defaultValue",
                    Value::Object(get),
                    Some(Value::Object(set)),
                    true,
                );
            }
            if name == "HTMLInputElement" {
                for key in ["stepUp", "stepDown"] {
                    self.install_builtin_method(prototype, key, methods[key].1);
                }
            }
            if name == "HTMLFormElement" {
                for key in ["submit", "requestSubmit", "reset"] {
                    self.install_builtin_method(prototype, key, methods[key].1);
                }
            }
            if name == "HTMLSelectElement" {
                self.install_iterator_alias(prototype, values);
            }
            if name != "HTMLIFrameElement" {
                for method in [
                    DomMethod::CheckValidity,
                    DomMethod::ReportValidity,
                    DomMethod::SetCustomValidity,
                ] {
                    if name == "HTMLFormElement" && matches!(method, DomMethod::SetCustomValidity) {
                        continue;
                    }
                    let function = methods[method.name()].1;
                    self.install_builtin_method(prototype, method.name(), function);
                }
            }
        }
        let option_prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[option_prototype.0].prototype = Some(html_element_prototype);
        let constructor =
            self.function_builtin("HTMLOptionElement", 0, Native::Dom(DomMethod::HtmlElement));
        self.link_constructor(constructor, option_prototype);
        self.define_global("HTMLOptionElement", constructor);
        self.dom_interface_tag(option_prototype, "HTMLOptionElement");
        let factory = self.function_builtin("Option", 0, Native::Dom(DomMethod::OptionConstructor));
        self.objects[factory.0]
            .properties
            .insert("prototype".into(), Value::Object(option_prototype));
        self.objects[factory.0].descriptors.insert(
            "prototype".into(),
            super::properties::Attributes::data(false, false, false),
        );
        self.define_global("Option", factory);
        element_prototypes.insert("option", option_prototype);
        // Frameworks choose property assignment or setAttribute with the
        // "in" operator. For boolean attributes even the string "false"
        // means present, so the prototype must expose the IDL setter.
        for &(name, tags) in REFLECTED_BOOLEAN_ATTRIBUTES {
            for tag in tags {
                let prototype = element_prototypes[tag];
                let get = self.function_builtin(
                    &format!("get {name}"),
                    0,
                    Native::TreeProperty(name, false),
                );
                let set = self.function_builtin(
                    &format!("set {name}"),
                    1,
                    Native::TreeProperty(name, true),
                );
                self.define_accessor(
                    prototype,
                    name,
                    Value::Object(get),
                    Some(Value::Object(set)),
                    true,
                );
            }
        }
        let get = self.function_builtin("get size", 0, Native::InputSizeGet);
        let set = self.function_builtin("set size", 1, Native::InputSizeSet);
        self.objects[input_prototype.0].descriptors.insert(
            "size".into(),
            super::properties::Attributes::accessor(Value::Object(get), Value::Object(set)),
        );
        for (name, field) in [
            ("type", InputField::Type),
            ("name", InputField::Name),
            ("valueAsNumber", InputField::ValueAsNumber),
            ("valueAsDate", InputField::ValueAsDate),
        ] {
            let get = self.function_builtin(
                &format!("get {name}"),
                0,
                Native::InputProperty(field, false),
            );
            let set = self.function_builtin(
                &format!("set {name}"),
                1,
                Native::InputProperty(field, true),
            );
            self.define_accessor(
                input_prototype,
                name,
                Value::Object(get),
                Some(Value::Object(set)),
                true,
            );
        }
        self.install_reflections(
            element_prototype,
            html_element_prototype,
            svg_element_prototype,
            &element_prototypes,
            script_prototype,
            dialog_prototype,
        );
        self.install_platform_properties(
            document_prototype,
            element_prototype,
            html_element_prototype,
            dialog_prototype,
            &element_prototypes,
        );
        self.install_interactions(
            document_prototype,
            element_prototype,
            html_element_prototype,
            shadow_prototype,
            text_prototype,
            dialog_prototype,
            &element_prototypes,
        );
        for name in ["scroll", "scrollTo", "scrollBy"] {
            self.install_builtin_method(element_prototype, name, methods[name].1);
        }
        for tag in ["input", "textarea"] {
            self.install_builtin_method(
                element_prototypes[tag],
                "setSelectionRange",
                methods["setSelectionRange"].1,
            );
        }
        let computed_style_prototype = self.install_computed_style();
        let (stylesheet_prototype, rule_prototypes) = self.install_stylesheets();
        self.install_style_property(element_prototype);
        let visual_target = self.install_visual_viewport(events.target_prototype);
        let media_prototype = self.install_media(events.target_prototype);
        let image_prototype = self.install_image(html_element_prototype);
        // Reactive libraries use Object.prototype.toString to decide which
        // values can be wrapped in a Proxy. Preserve Web IDL brands on the
        // specialized interfaces outside ELEMENT_INTERFACES as well.
        for (prototype, name) in [
            (node_prototype, "Node"),
            (document_prototype, "HTMLDocument"),
            (fragment_prototype, "DocumentFragment"),
            (shadow_prototype, "ShadowRoot"),
            (character_data_prototype, "CharacterData"),
            (text_prototype, "Text"),
            (comment_prototype, "Comment"),
            (element_prototype, "Element"),
            (html_element_prototype, "HTMLElement"),
            (svg_element_prototype, "SVGElement"),
            (unknown_prototype, "HTMLUnknownElement"),
            (image_prototype, "HTMLImageElement"),
            (dialog_prototype, "HTMLDialogElement"),
            (script_prototype, "HTMLScriptElement"),
            (window_prototype, "Window"),
        ] {
            self.dom_interface_tag(prototype, name);
        }
        let canvas = self.install_canvas(Some(html_element_prototype));
        self.install_path2d(html_element_prototype);
        self.install_animation(events.target_prototype);
        self.install_websocket(events.target_prototype);
        let history = self.install_history();
        let radio_list = self.platform_interface("RadioNodeList", Some(node_list_prototype));
        let option_list =
            self.platform_interface("HTMLOptionsCollection", Some(html_collection_prototype));
        let control_list = self.platform_interface(
            "HTMLFormControlsCollection",
            Some(html_collection_prototype),
        );
        self.platform_fields(radio_list, "radio", "", "value");
        self.platform_fields(option_list, "options", "", "length selectedIndex");
        self.platform_methods(option_list, "options", "add remove");
        let mutation_observers = self.install_mutation_observers();
        let resize_interfaces = self.install_resize_observers();
        let intersection_observers = self.install_intersection_observers();
        let custom_elements = self.install_custom_elements();
        self.dom = Some(DomState {
            custom_elements,
            mutation_observers,
            canvas,
            canvas_contexts: HashMap::default(),
            webgl_contexts: HashMap::default(),
            geometry: None,
            frame_layout: None,
            document_modes: Default::default(),
            document_writes: Default::default(),
            measurement: None,
            geometry_moving: None,
            paint_sheets: Default::default(),
            scroll: Default::default(),
            computed_cascade: Default::default(),
            style_text: None,
            style_snapshot: std::cell::RefCell::new(None),
            resize_interfaces,
            resize_observers: Default::default(),
            intersection_observers,
            cookies: None,
            forms: FormState::default(),
            css_resources: Resources::default(),
            query_containers: Default::default(),
            viewport: Viewport::default(),
            computed_style_prototype,
            visual_target,
            visual_viewport: Default::default(),
            media_prototype,
            media_lists: Vec::new(),
            document: Document::default(),
            wrappers: HashMap::from_iter([(Document::ROOT, root)]),
            methods,
            node_prototype,
            attr_prototype,
            document_prototype,
            implementation,
            other_implementations: Default::default(),
            dataset_prototype,
            validity_prototype,
            fragment_prototype,
            shadow_prototype,
            shadows: HashMap::default(),
            shadow_hosts: HashMap::default(),
            slot_snapshot: Default::default(),
            pending_toggles: Default::default(),
            pointer_capture: Default::default(),
            element_prototype,
            html_element_prototype,
            unknown_prototype,
            text_prototype,
            cdata_prototype,
            cdata_sections: HashSet::default(),
            xml_documents: HashSet::default(),
            document_mimes: HashMap::default(),
            comment_prototype,
            doctype_prototype,
            instruction_prototype,
            element_prototypes,
            svg_prototypes,
            svg_element_prototype,
            node_list_prototype,
            html_collection_prototype,
            radio_list,
            option_list,
            control_list,
            all_prototype,
            named_node_map_prototype,
            input_prototype,
            iframe_prototype,
            script_prototype,
            dialog_prototype,
            image_prototype,
            token_prototype,
            token_lists: HashMap::default(),
            stylesheet_prototype,
            rule_prototypes,
            style_rules: HashMap::default(),
            style_sheets: HashMap::default(),
            adopted_styles_arrays: Default::default(),
            font_set: None,
            animation_start: None,
            css_transitions: Default::default(),
            animation_frame: Default::default(),
            style_declarations: HashMap::default(),
            datasets: HashMap::default(),
            location: url::Url::parse("about:blank").expect("valid default URL"),
            character_set: "UTF-8",
            document_domain: None,
            location_object: location,
            history,
            navigation: None,
            print_requested: false,
            allow_popup: false,
            popup: None,
            pending_form_submission: None,
            firing_form_submission_events: HashSet::default(),
            extension_install: None,
            extension_install_callbacks: None,
            collections: HashMap::default(),
            image_collections: HashMap::default(),
            all_collections: HashMap::default(),
            option_collections: HashMap::default(),
            table_collections: HashMap::default(),
            form_collections: HashMap::default(),
            file_lists: HashMap::default(),
            validity_states: HashMap::default(),
            validation_message: None,
            attribute_maps: HashMap::default(),
            events,
            activating: HashSet::default(),
            resetting: HashSet::default(),
            abort,
            ready: ReadyState::Loading,
            waiting_for_frames: false,
            errors: ConsoleErrors::default(),
            script_steps: self.limits.steps,
            write_buffer: None,
            body_error_checked: false,
            inline_handlers_enabled: false,
            written_bytes: 0,
            inserted_scripts: HashSet::default(),
            deferred_external_scripts: false,
            async_scripts: Vec::new(),
            server_headers: Vec::new(),
            prepared_dynamic: None,
            image_sources_changed: false,
            image_epoch: 0,
            pending_image_events: Default::default(),
            image_decodes: HashMap::default(),
            resource_events: Default::default(),
            inserted_stylesheets: HashMap::default(),
            current_script: None,
            animations: Vec::new(),
            named_elements: std::cell::RefCell::new(None),
        });
        // Install on Document.prototype only after the native DOM interfaces
        // and backing tree exist. Keep the cursor helper private to this closure.
        let cursor = self.function_builtin("DOM cursor", 3, Native::Dom(DomMethod::LiveCursor));
        if let Ok(install) = self.evaluate_builtin(&crate::js::runtime::scripts::DOM) {
            let _ = self.call(install, Value::Undefined, vec![Value::Object(cursor)]);
        }
        let _ = self.evaluate_builtin(&crate::js::runtime::scripts::EDITING);
        self.install_geometry();
        let internals = self.function_builtin(
            "internals",
            3,
            Native::Platform("@internals", "update", None),
        );
        if let Ok(install) = self.evaluate_builtin(&crate::js::runtime::scripts::SVG) {
            let _ = self.call(install, Value::Undefined, vec![Value::Object(cursor)]);
        }
        if let Ok(install) = self.evaluate_builtin(&crate::js::runtime::scripts::HTML_APIS) {
            let _ = self.call(install, Value::Undefined, vec![Value::Object(internals)]);
        }
        self.install_typed_om();
        let fonts = self.install_font_loading();
        self.dom.as_mut().unwrap().font_set = Some(fonts);
        self.install_stream_extras();
        self.installing = installing;
        // DOM installation happens after the core library and is part of the
        // environment, not page allocations.
        self.allocations = 0;
        self.gc_baseline = self.heap_cost();
    }

    pub(super) fn css_supports(&mut self, arguments: Vec<Value>) -> RuntimeResult<Value> {
        let mut arguments = arguments.into_iter();
        let first = arguments.next().ok_or_else(|| {
            Error::new(
                ErrorKind::Type,
                "CSS.supports requires a condition or property",
            )
        })?;
        let first = self.as_string(first)?.to_string_lossy();
        self.charge(1 + first.len())?;
        let result = if let Some(value) = arguments.next() {
            let value = self.as_string(value)?.to_string_lossy();
            self.charge(1 + value.len())?;
            supports_property(&first, &value)
        } else {
            supports_text(&first)
        };
        Ok(Value::Boolean(result))
    }

    /// The host element of a shadow root node.
    pub(super) fn shadow_host_of(&self, root: NodeId) -> Option<NodeId> {
        self.dom.as_ref().unwrap().shadow_hosts.get(&root).copied()
    }

    pub(super) fn dom_wrapper(&mut self, node: NodeId) -> RuntimeResult<ObjectId> {
        if let Some(&id) = self.dom.as_ref().unwrap().wrappers.get(&node) {
            return Ok(id);
        }
        let id = self.object(ObjectKind::DomNode(node))?;
        let dom = self.dom.as_mut().unwrap();
        let entry = dom.document.node(node);
        self.objects[id.0].prototype = Some(match entry.kind {
            NodeKind::Document => dom.document_prototype,
            NodeKind::Fragment if dom.shadow_hosts.contains_key(&node) => dom.shadow_prototype,
            NodeKind::Fragment => dom.fragment_prototype,
            NodeKind::Element { .. } if forms::is_html(entry, "img") => dom.image_prototype,
            NodeKind::Element { .. } if forms::is_html(entry, "canvas") => dom.canvas.element,
            NodeKind::Element { .. } if forms::is_html(entry, "input") => dom.input_prototype,
            NodeKind::Element { .. } if forms::is_html(entry, "iframe") => dom.iframe_prototype,
            NodeKind::Element { .. } if forms::is_html(entry, "script") => dom.script_prototype,
            NodeKind::Element { .. } if forms::is_html(entry, "dialog") => dom.dialog_prototype,
            NodeKind::Element {
                namespace: Namespace::Html,
                ref name,
                ..
            } => dom
                .element_prototypes
                .get(name.as_str())
                .copied()
                .unwrap_or_else(|| {
                    if name.bytes().any(|b| b.is_ascii_uppercase()) {
                        dom.unknown_prototype
                    } else {
                        dom.html_element_prototype
                    }
                }),
            NodeKind::Element {
                namespace: Namespace::Svg,
                ref name,
                ..
            } => dom
                .svg_prototypes
                .get(name.as_str())
                .copied()
                .unwrap_or(dom.svg_element_prototype),
            NodeKind::Element { .. } => dom.element_prototype,
            NodeKind::Text(_) if dom.cdata_sections.contains(&node) => dom.cdata_prototype,
            NodeKind::Text(_) => dom.text_prototype,
            NodeKind::Comment(_) => dom.comment_prototype,
            NodeKind::Doctype { .. } => dom.doctype_prototype,
            NodeKind::ProcessingInstruction { .. } => dom.instruction_prototype,
        });
        dom.wrappers.insert(node, id);
        self.install_element_handlers(node);
        Ok(id)
    }

    fn dom_value(&mut self, node: Option<NodeId>) -> RuntimeResult<Value> {
        node.map(|node| self.dom_wrapper(node).map(Value::Object))
            .unwrap_or(Ok(Value::Null))
    }

    fn activate_reset(&mut self, target: NodeId) -> RuntimeResult<()> {
        let doc = &self.dom.as_ref().unwrap().document;
        let button = std::iter::once(target)
            .chain(forms::ancestors(doc, target))
            .find(|&id| {
                ["button", "input", "a"]
                    .iter()
                    .any(|tag| forms::is_html(doc.node(id), tag))
            });
        if let Some(id) = button
            && !forms::is_html(doc.node(id), "a")
            && doc
                .node(id)
                .attribute("type")
                .is_some_and(|t| t.eq_ignore_ascii_case("reset"))
            && !forms::disabled(doc, id)
            && let Some(form) = forms::owner(doc, id)
        {
            self.reset_form(form)?;
        }
        Ok(())
    }

    fn reset_form(&mut self, form: NodeId) -> RuntimeResult<()> {
        let target = self.dom_wrapper(form)?;
        if !self.dom.as_mut().unwrap().resetting.insert(form) {
            return Ok(());
        }
        let result = self.run_form_reset(form, target);
        self.dom.as_mut().unwrap().resetting.remove(&form);
        result
    }

    fn run_form_reset(&mut self, form: NodeId, target: ObjectId) -> RuntimeResult<()> {
        if !self.fire_event(target, "reset", true, None, &[], true) {
            return Ok(());
        }
        // A reset listener may move, add or remove controls.
        let doc = &self.dom.as_ref().unwrap().document;
        let controls = forms::listed_controls(doc, form).collect::<Vec<_>>();
        self.charge(controls.len())?;
        for id in controls {
            let dom = self.dom.as_mut().unwrap();
            dom.forms.reset_control(id);
            if dom
                .document
                .node(id)
                .platform
                .as_ref()
                .is_some_and(|s| s.submitted)
            {
                dom.document
                    .update_element_state(id, |s| s.submitted = false);
            }
            if forms::is_html(dom.document.node(id), "select") {
                let options = forms::select_options(&dom.document, id);
                for &option in &options {
                    dom.document.reset_option(option);
                }
                let selected = dom.forms.selection(&dom.document, id, &options);
                self.reflect_single_selection(id, selected.first().copied());
            } else if dom.file_lists.contains_key(&id) {
                self.input_files(id, true)?;
            }
        }
        Ok(())
    }

    // Both trusted clicks and HTMLElement.click() expose the new checked
    // state to listeners, then undo the whole radio-group change on cancel.
    fn pre_check(&mut self, node: NodeId) -> Option<CheckChange> {
        let dom = self.dom.as_mut().unwrap();
        let kind = forms::input(dom.document.node(node))?;
        if !matches!(kind, Input::Checkbox | Input::Radio) {
            return None;
        }
        let checked = dom.forms.checked(&dom.document, node);
        if kind == Input::Radio && checked {
            return None;
        }
        let previous = dom.forms.set_checked(&dom.document, node, !checked);
        Some(CheckChange {
            indeterminate: kind == Input::Checkbox && dom.forms.indeterminate.remove(&node),
            kind,
            checked,
            previous,
        })
    }

    fn finish_check(&mut self, node: NodeId, change: Option<CheckChange>, allowed: bool) -> bool {
        let Some(change) = change else {
            return false;
        };
        let dom = self.dom.as_mut().unwrap();
        if !allowed && forms::input(dom.document.node(node)) == Some(change.kind) {
            dom.forms.set_checked(&dom.document, node, change.checked);
            if change.kind == Input::Checkbox {
                if change.indeterminate {
                    dom.forms.indeterminate.insert(node);
                } else {
                    dom.forms.indeterminate.remove(&node);
                }
            }
            if let Some(previous) = change.previous {
                dom.forms.set_checked(&dom.document, previous, true);
            }
        }
        allowed
            && std::iter::successors(Some(node), |&id| dom.document.dom_parent(id))
                .last()
                .is_some_and(|id| matches!(dom.document.node(id).kind, NodeKind::Document))
    }

    fn click_element(&mut self, node: NodeId) -> RuntimeResult<()> {
        let target = self.dom_wrapper(node)?;
        let dom = self.dom.as_mut().unwrap();
        let entry = dom.document.node(node);
        let kind = forms::input(entry);
        if (kind.is_some() || forms::is_html(entry, "button") || forms::is_html(entry, "select"))
            && forms::disabled(&dom.document, node)
        {
            return Ok(());
        }
        if !dom.activating.insert(node) {
            return Ok(());
        }
        let change = self.pre_check(node);
        let allowed = self.fire_event(target, "click", true, None, &[], false);
        let dom = self.dom.as_mut().unwrap();
        let label = forms::is_html(dom.document.node(node), "label");
        let label_target = if allowed && label {
            forms::label_control(&dom.document, node)
        } else {
            None
        };
        if self.finish_check(node, change, allowed) {
            self.fire_event(target, "input", true, None, &[], true);
            self.fire_event(target, "change", true, None, &[], true);
        }
        let result = if let Some(control) = label_target {
            self.click_element(control)
        } else {
            if allowed {
                let dom = self.dom.as_mut().unwrap();
                if let Some(details) = forms::details_for_summary(&dom.document, node) {
                    let open = dom.document.node(details).attribute("open").is_some();
                    self.set_dom_attribute(details, "open".into(), (!open).then(String::new));
                }
            }
            if allowed {
                self.invoke_target(node)?;
                self.activate_reset(node)?;
            }
            if allowed && forms::is_image_submitter(self.dom.as_ref().unwrap().document.node(node))
            {
                self.activate_image_button(node, None)
            } else {
                self.activate_dialog_submitter(node, allowed)
            }
        };
        self.dom.as_mut().unwrap().activating.remove(&node);
        result
    }

    fn input_receiver(&self, receiver: &Value) -> RuntimeResult<NodeId> {
        let node = self.node_id(receiver)?;
        if !forms::is_html(self.dom.as_ref().unwrap().document.node(node), "input") {
            return Err(Error::new(ErrorKind::Type, "HTMLInputElement receiver required").into());
        }
        Ok(node)
    }

    fn install_script_element(&mut self, base: ObjectId) -> ObjectId {
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.objects[prototype.0].prototype = Some(base);
        let constructor =
            self.function_builtin("HTMLScriptElement", 0, Native::Dom(DomMethod::HtmlElement));
        self.link_constructor(constructor, prototype);
        self.define_global("HTMLScriptElement", constructor);
        for (name, field) in [
            ("src", ScriptField::Source),
            ("type", ScriptField::Type),
            ("text", ScriptField::Text),
            ("defer", ScriptField::Defer),
            ("async", ScriptField::Async),
            ("noModule", ScriptField::NoModule),
        ] {
            let get = self.function_builtin(
                &format!("get {name}"),
                0,
                Native::ScriptProperty(field, false),
            );
            let set = self.function_builtin(
                &format!("set {name}"),
                1,
                Native::ScriptProperty(field, true),
            );
            self.objects[prototype.0].descriptors.insert(
                name.into(),
                super::properties::Attributes::accessor(Value::Object(get), Value::Object(set)),
            );
        }
        prototype
    }

    pub(super) fn script_property(
        &mut self,
        receiver: Value,
        field: ScriptField,
        write: Option<Value>,
    ) -> RuntimeResult<Value> {
        let node = self.node_id(&receiver)?;
        let dom = self.dom.as_ref().unwrap();
        let entry = dom.document.node(node);
        if !forms::is_html(entry, "script") {
            return Err(Error::new(ErrorKind::Type, "HTMLScriptElement receiver required").into());
        }
        let attr = field.attribute();
        let boolean = matches!(
            field,
            ScriptField::Defer | ScriptField::Async | ScriptField::NoModule
        );
        if let Some(value) = write {
            let value = if boolean {
                value.truthy().then(String::new)
            } else {
                Some(self.as_string(value)?.to_string_lossy())
            };
            self.allocate()?;
            let document = &mut self.dom.as_mut().unwrap().document;
            if matches!(field, ScriptField::Text) {
                document.replace_text(node, value.unwrap());
            } else {
                document.set_attribute(node, attr.into(), value);
                if matches!(attr, "src" | "type" | "nomodule") {
                    self.dom.as_mut().unwrap().schedule_external_script(node);
                }
            }
            return Ok(Value::Undefined);
        }
        if boolean {
            return Ok(Value::Boolean(entry.attribute(attr).is_some()));
        }
        let text = match field {
            ScriptField::Text => dom.document.text_content(node),
            ScriptField::Source => entry.attribute(attr).map_or_else(String::new, |source| {
                dom.resolve_document_url(source)
                    .map_or_else(|_| source.to_owned(), |url| url.to_string())
            }),
            _ => entry.attribute(attr).unwrap_or("").to_owned(),
        };
        Ok(Value::String(text.as_str().into()))
    }

    pub(super) fn input_size_get(&self, receiver: Value) -> RuntimeResult<Value> {
        let node = self.input_receiver(&receiver)?;
        let entry = self.dom.as_ref().unwrap().document.node(node);
        Ok(Value::Number(f64::from(forms::input_size(entry))))
    }

    pub(super) fn input_property(
        &mut self,
        receiver: Value,
        field: InputField,
        value: Option<Value>,
    ) -> RuntimeResult<Value> {
        let node = self.input_receiver(&receiver)?;
        let attribute = match field {
            InputField::ValueAsDate => {
                let dom = self.dom.as_ref().unwrap();
                let kind = forms::input_type(dom.document.node(node).attribute("type"));
                let applicable = matches!(kind, "date" | "time" | "week" | "month");
                if let Some(value) = value {
                    let millis = if value.nullish() {
                        f64::NAN
                    } else {
                        self.date_value(&value)
                            .ok_or_else(|| Error::new(ErrorKind::Type, "Expected a Date"))?
                    };
                    if !applicable {
                        return Err(Fault::Throw(self.dom_exception(
                            "InvalidStateError".into(),
                            "Input has no date value".into(),
                        )?));
                    }
                    let text = if millis.is_nan() {
                        String::new()
                    } else if kind == "month" {
                        forms::temporal_string("date", millis)
                            .and_then(|d| d.rsplit_once('-').map(|(m, _)| m.to_owned()))
                            .unwrap_or_default()
                    } else {
                        forms::temporal_string(kind, millis).unwrap_or_default()
                    };
                    let dom = self.dom.as_mut().unwrap();
                    dom.forms.set_value(&dom.document, node, text);
                    return Ok(Value::Undefined);
                }
                if !applicable {
                    return Ok(Value::Null);
                }
                let text = dom.forms.value(&dom.document, node);
                let ms = if kind == "month" {
                    forms::numeric_value("date", &format!("{text}-01"))
                } else {
                    forms::numeric_value(kind, &text)
                };
                let Some(ms) = ms else {
                    return Ok(Value::Null);
                };
                let date = self.object(ObjectKind::Date(ms))?;
                self.objects[date.0].prototype = self.intrinsics.date_prototype;
                return Ok(Value::Object(date));
            }
            InputField::ValueAsNumber => {
                let number = value.map(|v| self.as_number(v)).transpose()?;
                let dom = self.dom.as_mut().unwrap();
                let kind = forms::input_type(dom.document.node(node).attribute("type"));
                let Some(n) = number else {
                    return Ok(Value::Number(
                        forms::numeric_value(kind, &dom.forms.value(&dom.document, node))
                            .unwrap_or(f64::NAN),
                    ));
                };
                if n.is_infinite() {
                    return Err(Error::new(ErrorKind::Type, "Infinite input value").into());
                }
                if !matches!(
                    kind,
                    "range" | "number" | "date" | "week" | "month" | "time" | "datetime-local"
                ) {
                    return Err(Fault::Throw(self.dom_exception(
                        "InvalidStateError".into(),
                        "Input has no numeric value".into(),
                    )?));
                }
                let text = if n.is_nan() {
                    String::new()
                } else if matches!(kind, "range" | "number") {
                    super::number_text(n)
                } else {
                    forms::temporal_string(kind, n).unwrap_or_default()
                };
                dom.forms.set_value(&dom.document, node, text);
                return Ok(Value::Undefined);
            }
            InputField::Type => "type",
            InputField::Name => "name",
        };
        if let Some(value) = value {
            let value = self.as_string(value)?.to_string_lossy();
            self.allocate()?;
            self.set_dom_attribute(node, attribute.into(), Some(value));
            return Ok(Value::Undefined);
        }
        let raw = self
            .dom
            .as_ref()
            .unwrap()
            .document
            .node(node)
            .attribute_ns(None, attribute);
        Ok(Value::String(
            match field {
                InputField::ValueAsNumber | InputField::ValueAsDate => unreachable!(),
                InputField::Type => forms::input_type(raw),
                InputField::Name => raw.unwrap_or(""),
            }
            .into(),
        ))
    }

    fn set_dom_attribute(&mut self, node: NodeId, name: String, value: Option<String>) {
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        if name == "src"
            && matches!(
                self.dom.as_ref().unwrap().document.node(node).name(),
                Some("audio" | "video")
            )
        {
            self.reset_file_video(node);
            self.attach_mse(node, value.as_deref());
        }
        let dom = self.dom.as_mut().unwrap();
        let entry = dom.document.node(node);
        if name == "open"
            && forms::is_html(entry, "details")
            && entry.attribute("open").is_some() != value.is_some()
        {
            self.details_changed(node, value);
            return;
        }
        if name == "popover"
            && value.is_none()
            && entry.platform.as_ref().is_some_and(|s| s.popover)
        {
            dom.document
                .update_element_state(node, |s| s.popover = false);
            dom.document.set_attribute(node, name, value);
            return;
        }
        let policy_changed = matches!(name.as_str(), "crossorigin" | "referrerpolicy")
            && forms::is_html(entry, "img")
            && image::policy_state(&name, entry.attribute(&name))
                != image::policy_state(&name, value.as_deref());
        let image_attribute = matches!(
            name.as_str(),
            "src" | "srcset" | "sizes" | "media" | "type" | "loading"
        ) && matches!(entry.name(), Some("img" | "source"))
            && (value.is_some() || entry.attribute(&name).is_some());
        if name == "type" && forms::is_html(dom.document.node(node), "input") {
            dom.forms.set_input_type(&mut dom.document, node, value);
        } else if policy_changed {
            dom.document.set_attribute(node, name, value);
            self.image_source_changed(node);
        } else if image_attribute
            || name.starts_with("on")
            || (matches!(name.as_str(), "src" | "type" | "nomodule")
                && forms::is_html(entry, "script"))
        {
            dom.document.set_attribute(node, name.clone(), value);
            self.content_attribute_changed(node, &name);
        } else {
            dom.document.set_attribute(node, name, value);
        }
    }

    fn content_attribute_changed(&mut self, node: NodeId, name: &str) {
        if name.starts_with("on") {
            self.update_element_handler(node, name);
            return;
        }
        let dom = self.dom.as_mut().unwrap();
        let entry = dom.document.node(node);
        if forms::is_html(entry, "script") && matches!(name, "src" | "type" | "nomodule") {
            dom.schedule_external_script(node);
            return;
        }
        let image = forms::is_html(entry, "img") && matches!(name, "src" | "srcset" | "sizes");
        let source = forms::is_html(entry, "source")
            && matches!(name, "srcset" | "sizes" | "media" | "type");
        if name == "loading" && forms::is_html(entry, "img") {
            dom.image_sources_changed = true;
        }
        if image {
            self.image_source_changed(node);
        } else if source
            && let Some(parent) = dom.document.node(node).parent
            && forms::is_html(dom.document.node(parent), "picture")
        {
            let images = dom
                .document
                .node(parent)
                .children
                .iter()
                .copied()
                .skip_while(|id| *id != node)
                .filter(|&id| forms::is_html(dom.document.node(id), "img"))
                .collect::<Vec<_>>();
            for id in images {
                self.image_source_changed(id);
            }
        }
    }

    pub(super) fn input_size_set(&mut self, receiver: Value, value: Value) -> RuntimeResult<Value> {
        let node = self.input_receiver(&receiver)?;
        let size = super::to_u32(self.as_number(value)?);
        if size == 0 {
            return Err(Fault::Throw(self.dom_exception(
                "IndexSizeError".into(),
                "The input size must be greater than zero.".into(),
            )?));
        }
        let size = if size <= forms::MAX_REFLECTED_INPUT_SIZE {
            size
        } else {
            forms::DEFAULT_INPUT_SIZE
        };
        self.allocate()?;
        self.dom.as_mut().unwrap().document.set_attribute(
            node,
            "size".into(),
            Some(size.to_string()),
        );
        Ok(Value::Undefined)
    }

    pub(super) fn dom_get(
        &mut self,
        id: ObjectId,
        node: NodeId,
        property: &JsString,
    ) -> RuntimeResult<Value> {
        let key = super::PropertyKey::from(property.clone());
        if self.own_property(id, &key).is_some() || self.custom_element_overrides(node, id, &key) {
            return self.read_property(&Value::Object(id), &key);
        }
        // A shadow DOM polyfill may upgrade a fragment by replacing its
        // prototype. Honor its methods before the native Node shortcuts.
        let dom = self.dom.as_ref().unwrap();
        if matches!(dom.document.node(node).kind, NodeKind::Fragment) {
            let mut next = self.objects[id.0].prototype;
            while let Some(proto) = next.filter(|&p| p != dom.fragment_prototype) {
                if self.own_property(proto, &key).is_some() {
                    return self.read_property(&Value::Object(id), &key);
                }
                next = self.objects[proto.0].prototype;
            }
        }
        self.builtin_dom_get(id, node, property, true)
    }

    pub(super) fn hyperlink_property(
        &mut self,
        receiver: Value,
        field: &str,
        assigned: Option<Value>,
    ) -> RuntimeResult<Value> {
        use url::quirks;
        let node = self.node_id(&receiver)?;
        let dom = self.dom.as_ref().unwrap();
        let element = dom.document.node(node);
        if !forms::is_html(element, "a") && !forms::is_html(element, "area") {
            return Err(Error::new(ErrorKind::Type, "hyperlink receiver required").into());
        }
        let parsed = element
            .attribute("href")
            .and_then(|source| dom.resolve_document_url(source).ok());
        if let Some(value) = assigned {
            let text = self.as_string(value)?.to_string_lossy();
            if let Some(mut url) = parsed {
                let changed = match field {
                    "protocol" => quirks::set_protocol(&mut url, &text).is_ok(),
                    "username" => quirks::set_username(&mut url, &text).is_ok(),
                    "password" => quirks::set_password(&mut url, &text).is_ok(),
                    "host" => quirks::set_host(&mut url, &text).is_ok(),
                    "hostname" => quirks::set_hostname(&mut url, &text).is_ok(),
                    "port" => quirks::set_port(&mut url, &text).is_ok(),
                    "pathname" => {
                        quirks::set_pathname(&mut url, &text);
                        true
                    }
                    "search" => {
                        crate::browser::set_document_query(
                            &mut url,
                            &text,
                            self.dom.as_ref().unwrap().output_encoding(),
                        );
                        true
                    }
                    "hash" => {
                        quirks::set_hash(&mut url, &text);
                        true
                    }
                    _ => false,
                };
                if changed {
                    self.allocate()?;
                    self.set_dom_attribute(node, "href".into(), Some(url.into()));
                }
            }
            return Ok(Value::Undefined);
        }
        let empty = if field == "protocol" { ":" } else { "" };
        let Some(url) = parsed else {
            return Ok(Value::String(empty.into()));
        };
        let value = match field {
            "protocol" => quirks::protocol(&url),
            "username" => quirks::username(&url),
            "password" => quirks::password(&url),
            "host" => quirks::host(&url),
            "hostname" => quirks::hostname(&url),
            "port" => quirks::port(&url),
            "pathname" => quirks::pathname(&url),
            "search" => quirks::search(&url),
            "hash" => quirks::hash(&url),
            "origin" => return Ok(Value::String(quirks::origin(&url).as_str().into())),
            _ => unreachable!(),
        };
        Ok(Value::String(value.into()))
    }

    pub(super) fn tree_property(
        &mut self,
        receiver: Value,
        name: &str,
        value: Option<Value>,
    ) -> RuntimeResult<Value> {
        if let Value::Object(id) = receiver
            && matches!(self.objects[id.0].kind, ObjectKind::DomAttribute(_))
            && value.is_none()
            && matches!(name, "nodeType" | "nodeName")
        {
            return self.dom_attribute_get(id, &name.into());
        }
        let node = self.node_id(&receiver)?;
        let Value::Object(id) = receiver else {
            unreachable!()
        };
        let entry = self.dom.as_ref().unwrap().document.node(node);
        if matches!(
            name,
            "className" | "shadowRoot" | "nextElementSibling" | "previousElementSibling"
        ) && entry.name().is_none()
            || matches!(name, "innerText" | "lang") && entry.namespace() != Some(Namespace::Html)
            || name == "designMode" && !matches!(entry.kind, NodeKind::Document)
            || name == "defaultValue" && !forms::is_html(entry, "textarea")
            || name == "innerHTML"
                && entry.name().is_none()
                && !matches!(entry.kind, NodeKind::Fragment)
        {
            return Err(Error::new(ErrorKind::Type, "invalid tree accessor receiver").into());
        }
        if let Some(value) = value {
            // Accessor calls bypass set_property, including setters saved by
            // polyfills. Deliver CEReactions before returning to the caller.
            self.set_property(id, name.into(), value)?;
            Ok(Value::Undefined)
        } else {
            self.builtin_dom_get(id, node, &name.into(), false)
        }
    }

    fn builtin_dom_get(
        &mut self,
        id: ObjectId,
        node: NodeId,
        property: &JsString,
        fallback: bool,
    ) -> RuntimeResult<Value> {
        let name = property.to_string_lossy();
        let dom = self.dom.as_ref().unwrap();
        let entry = dom.document.node(node);
        if let Some(attr) = super::tokens::reflected(entry, &name) {
            return self.token_list((node, attr));
        }
        let element = entry.name().is_some();
        let is_document = matches!(entry.kind, NodeKind::Document);
        if let Some(&(method, native)) = dom.methods.get(name.as_str())
            && method.applies_to(entry)
        {
            // Libraries wrap prototype methods to observe DOM mutations.
            // Respect accessors, replacements and deletion on the chain.
            if method.on_node_prototype()
                || (element && DomMethod::ELEMENT_METHODS.contains(&method))
                || matches!(
                    method,
                    DomMethod::ElementFromPoint | DomMethod::ElementsFromPoint
                )
                || method.on_prototype(&entry.kind, node == Document::ROOT)
            {
                return self.read_property(&Value::Object(id), &property.clone().into());
            }
            return Ok(Value::Object(native));
        }
        Ok(match name.as_str() {
            "srcObject" if forms::is_html(entry, "video") || forms::is_html(entry, "audio") => {
                self.get_video_stream(node)
            }
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            "load" if matches!(entry.name(), Some("video" | "audio")) => {
                return Ok(Value::Object(self.function_builtin(
                    "load",
                    0,
                    Native::Capture(super::media_capture::Method::LoadMedia),
                )));
            }
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            "canPlayType" if matches!(entry.name(), Some("video" | "audio")) => {
                let method = self.function_builtin(
                    "canPlayType",
                    1,
                    Native::Capture(super::media_capture::Method::CanPlayVideoType),
                );
                return Ok(Value::Object(method));
            }
            "play" | "pause"
                if forms::is_html(entry, "video") || forms::is_html(entry, "audio") =>
            {
                return self.capture_video_method(name == "play");
            }
            "paused" if forms::is_html(entry, "video") || forms::is_html(entry, "audio") => {
                Value::Boolean(self.capture_video_paused(node))
            }
            "videoWidth" | "videoHeight" if forms::is_html(entry, "video") => {
                Value::Number(dom.document.canvas_images.get(&node).map_or(0.0, |image| {
                    f64::from(if name == "videoWidth" {
                        image.width
                    } else {
                        image.height
                    })
                }))
            }
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            "currentTime" | "duration" | "volume" | "muted" | "playbackRate" | "seeking"
            | "readyState" | "networkState"
                if matches!(entry.name(), Some("video" | "audio"))
                    && self.get_video_stream(node).nullish() =>
            {
                let media = dom.document.media_state(node);
                match name.as_str() {
                    "currentTime" => Value::Number(media.time),
                    "duration" => Value::Number(media.duration),
                    "volume" => Value::Number(media.volume),
                    "playbackRate" => Value::Number(media.rate),
                    "muted" => Value::Boolean(media.muted),
                    "seeking" => Value::Boolean(media.seeking),
                    "readyState" => Value::Number(if media.ready { 4.0 } else { 0.0 }),
                    _ => Value::Number(if media.failed {
                        3.0
                    } else if media.ready {
                        1.0
                    } else if media.playing || media.seeking {
                        2.0
                    } else {
                        0.0
                    }),
                }
            }
            "controls" | "loop" | "autoplay" | "defaultMuted"
                if matches!(entry.name(), Some("video" | "audio")) =>
            {
                Value::Boolean(
                    entry
                        .attribute(if name == "defaultMuted" {
                            "muted"
                        } else {
                            &name
                        })
                        .is_some(),
                )
            }

            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            "ended" if matches!(entry.name(), Some("video" | "audio")) => {
                Value::Boolean(dom.document.media_state(node).ended)
            }
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            "currentSrc" if matches!(entry.name(), Some("video" | "audio")) => Value::String(
                self.media_capture
                    .sources
                    .get(&node)
                    .map(url::Url::as_str)
                    .or_else(|| self.attached_mse_url(node))
                    .unwrap_or_default()
                    .into(),
            ),
            "preload" if matches!(entry.name(), Some("video" | "audio")) => {
                Value::String(entry.attribute("preload").unwrap_or("metadata").into())
            }
            "poster" if forms::is_html(entry, "video") => Value::String(
                entry
                    .attribute("poster")
                    .and_then(|value| dom.resolve_document_url(value).ok())
                    .map_or_else(|| "".into(), |url| url.as_str().into()),
            ),
            "srcset" | "sizes" | "type" | "media"
                if forms::is_html(entry, "source")
                    || name == "media" && matches!(entry.name(), Some("style" | "link")) =>
            {
                Value::String(entry.attribute(name.as_str()).unwrap_or_default().into())
            }
            "src"
                if ["video", "audio", "source", "iframe"]
                    .iter()
                    .any(|tag| forms::is_html(entry, tag)) =>
            {
                let Some(src) = entry.attribute("src") else {
                    return Ok(Value::String("".into()));
                };
                Value::String(
                    dom.resolve_document_url(src)
                        .map_or_else(|_| src.into(), |url| url.as_str().into()),
                )
            }
            "lang" if entry.namespace() == Some(Namespace::Html) => {
                Value::String(entry.attribute("lang").unwrap_or_default().into())
            }
            "name" if document_all::reflects_name(entry) => {
                Value::String(entry.attribute("name").unwrap_or_default().into())
            }
            "content" if forms::is_html(entry, "meta") => {
                Value::String(entry.attribute("content").unwrap_or_default().into())
            }
            "srcdoc" | "name" if forms::is_html(entry, "iframe") => {
                Value::String(entry.attribute(name.as_str()).unwrap_or("").into())
            }
            "adoptedStyleSheets"
                if node == Document::ROOT || dom.shadow_hosts.contains_key(&node) =>
            {
                return self.adopted_stylesheets(node);
            }
            "styleSheets" if node == Document::ROOT => return self.document_style_sheets(),
            "fonts" if node == Document::ROOT => {
                dom.font_set.map_or(Value::Undefined, Value::Object)
            }
            "sheet" if forms::is_html(entry, "style") => {
                let enabled = entry
                    .attribute("type")
                    .is_none_or(|kind| kind.is_empty() || kind.eq_ignore_ascii_case("text/css"));
                // A style sheet exists once the element sits in a document,
                // including documents made by createHTMLDocument(), whose
                // root is not this realm's main document.
                let connected = matches!(
                    dom.document.node(dom.tree_root(node, true)).kind,
                    NodeKind::Document
                );
                if enabled && connected {
                    return self.css_sheet(node);
                }
                Value::Null
            }
            "activeElement" if is_document => {
                let active = dom.forms.focused(&dom.document).or_else(|| {
                    dom.document
                        .walk(node)
                        .find_map(|(child, entry)| forms::is_html(entry, "body").then_some(child))
                });
                return self.dom_value(active);
            }
            "nodeType" => Value::Number(match &entry.kind {
                NodeKind::Element { .. } => 1.0,
                NodeKind::Text(_) if dom.cdata_sections.contains(&node) => 4.0,
                NodeKind::Text(_) => 3.0,
                NodeKind::ProcessingInstruction { .. } => 7.0,
                NodeKind::Comment(_) => 8.0,
                NodeKind::Document => 9.0,
                NodeKind::Doctype { .. } => 10.0,
                NodeKind::Fragment => 11.0,
            }),
            "namespaceURI" if element => dom
                .document
                .node_namespace(node)
                .map_or(Value::Null, |s| Value::String(s.into())),
            "prefix" if element => dom
                .document
                .node_prefix(node)
                .map_or(Value::Null, |s| Value::String(s.into())),
            "localName" if element => Value::String(entry.name().unwrap().into()),
            "nodeName" => Value::String(match &entry.kind {
                NodeKind::Document => "#document".into(),
                NodeKind::Fragment => "#document-fragment".into(),
                NodeKind::Text(_) if dom.cdata_sections.contains(&node) => "#cdata-section".into(),
                NodeKind::Text(_) => "#text".into(),
                NodeKind::Comment(_) => "#comment".into(),
                NodeKind::Doctype { name, .. } => name.as_str().into(),
                NodeKind::ProcessingInstruction { target, .. } => target.as_str().into(),
                NodeKind::Element { .. } => return self.dom_get(id, node, &"tagName".into()),
            }),
            "scrollTop" | "scrollLeft" if element => {
                let position = self.element_scroll_position(node)?;
                Value::Number(position[usize::from(name == "scrollTop")])
            }
            "scrollParent" if element => {
                let parent = self.scroll_parent(node)?;
                return self.dom_value(parent);
            }
            "scrollingElement" if is_document => {
                let target = self.scrolling_element(node)?;
                return self.dom_value(target);
            }
            "clientWidth" | "clientHeight" | "offsetWidth" | "offsetHeight" | "scrollWidth"
            | "scrollHeight" | "clientLeft" | "clientTop"
                if element =>
            {
                let viewport = dom.viewport;
                let root = entry
                    .parent
                    .filter(|&parent| matches!(dom.document.node(parent).kind, NodeKind::Document));
                let body = forms::is_html(entry, "body")
                    .then(|| entry.parent)
                    .flatten()
                    .and_then(|parent| dom.document.node(parent).parent)
                    .filter(|&document| {
                        matches!(dom.document.node(document).kind, NodeKind::Document)
                    });
                let viewport_root = root
                    .filter(|&doc| !dom.quirks_document(doc))
                    .or_else(|| body.filter(|&doc| dom.quirks_document(doc)));
                if let Some(document) = viewport_root {
                    let horizontal = name.ends_with("Width");
                    if matches!(name.as_str(), "clientWidth" | "clientHeight") {
                        let viewport = if document == Document::ROOT {
                            viewport
                        } else if let Some(frame) = self.blank_document_frame(document) {
                            self.blank_viewport(frame)?
                        } else {
                            return Ok(Value::Number(0.0));
                        };
                        let size = if horizontal {
                            viewport.width
                        } else {
                            viewport.height
                        };
                        return Ok(Value::Number(size.round()));
                    }
                    if matches!(name.as_str(), "scrollWidth" | "scrollHeight")
                        && document == Document::ROOT
                        && (root.is_some() || self.scrolling_element(document)? == Some(node))
                    {
                        let extent = self.viewport_extent()?;
                        let size = if horizontal {
                            self.dom
                                .as_ref()
                                .unwrap()
                                .geometry
                                .as_ref()
                                .unwrap()
                                .scroll_width
                        } else {
                            extent[1]
                        };
                        return Ok(Value::Number(size.round()));
                    }
                }
                let geometry = self.node_geometry(node)?;
                let dimension = match name.as_str() {
                    // The table wrapper contains the grid's borders. Keep its
                    // client dimensions separate from the grid's scrollport.
                    "clientWidth" if geometry.table_wrapper => geometry.border.width,
                    "clientHeight" if geometry.table_wrapper => geometry.border.height,
                    "clientWidth" => geometry.client[0],
                    "clientHeight" => geometry.client[1],
                    "offsetWidth" => geometry.border.width,
                    "offsetHeight" => geometry.border.height,
                    "clientLeft" => geometry.client_origin[0],
                    "clientTop" => geometry.client_origin[1],
                    "scrollWidth" => geometry.overflow[0],
                    _ => geometry.overflow[1],
                };
                Value::Number(dimension.round())
            }
            "offsetLeft" | "offsetTop" | "offsetParent" if element => {
                let geometry = self.node_geometry(node)?;
                let parent = if geometry.layout_box || geometry.border.width > 0.0 {
                    self.offset_parent(node)?
                } else {
                    return Ok(if name == "offsetParent" {
                        Value::Null
                    } else {
                        Value::Number(0.0)
                    });
                };
                if name == "offsetParent" {
                    return parent.map_or(Ok(Value::Null), |node| {
                        self.dom_wrapper(node).map(Value::Object)
                    });
                }
                let parent = parent
                    .map(|node| self.cached_node_geometry(node))
                    .unwrap_or_default();
                let offset = if name == "offsetLeft" {
                    geometry.border.x - parent.border.x - parent.client_origin[0]
                } else {
                    geometry.border.y - parent.border.y - parent.client_origin[1]
                };
                Value::Number(offset.round())
            }
            "tagName" if element => {
                let mut name = dom.document.qualified_name(node, entry.name().unwrap());
                if dom.html_attribute_names(node) {
                    name.to_mut().make_ascii_uppercase();
                }
                Value::String(name.as_ref().into())
            }
            "id" if element => Value::String(entry.attribute("id").unwrap_or("").into()),
            "dir" if is_document || entry.namespace() == Some(Namespace::Html) => {
                let target = if is_document {
                    dom.document
                        .document_element(node)
                        .map(|id| dom.document.node(id))
                        .filter(|n| forms::is_html(n, "html"))
                } else {
                    Some(entry)
                };
                let value = target.and_then(|n| n.attribute("dir")).unwrap_or("");
                let direction = ["ltr", "rtl", "auto"]
                    .into_iter()
                    .find(|direction| direction.eq_ignore_ascii_case(value))
                    .unwrap_or("");
                Value::String(direction.into())
            }
            "hidden" if entry.namespace() == Some(Namespace::Html) => {
                match entry.attribute("hidden") {
                    Some(value) if value.eq_ignore_ascii_case("until-found") => {
                        Value::String("until-found".into())
                    }
                    value => Value::Boolean(value.is_some()),
                }
            }
            "dataset" if element && entry.namespace() != Some(Namespace::Other) => {
                if let Some(&cached) = self.dom.as_ref().unwrap().datasets.get(&node) {
                    return Ok(Value::Object(cached));
                }
                let object = self.object(ObjectKind::Dataset(node))?;
                self.objects[object.0].prototype =
                    Some(self.dom.as_ref().unwrap().dataset_prototype);
                self.dom.as_mut().unwrap().datasets.insert(node, object);
                return Ok(Value::Object(object));
            }
            "className" if element => Value::String(entry.attribute("class").unwrap_or("").into()),
            "required" | "multiple" | "disabled" | "readOnly" | "noValidate" | "formNoValidate"
                if reflects_boolean_attribute(entry, &name) =>
            {
                Value::Boolean(entry.attribute(&name.to_ascii_lowercase()).is_some())
            }
            "pattern" | "min" | "max" | "step" | "accept" if forms::is_html(entry, "input") => {
                Value::String(entry.attribute(&name).unwrap_or("").into())
            }
            "placeholder"
                if ["input", "textarea"]
                    .iter()
                    .any(|tag| forms::is_html(entry, tag)) =>
            {
                Value::String(entry.attribute("placeholder").unwrap_or("").into())
            }
            "alt"
                if ["img", "area", "input"]
                    .iter()
                    .any(|tag| forms::is_html(entry, tag)) =>
            {
                Value::String(entry.attribute("alt").unwrap_or("").into())
            }
            "elements" | "length" if forms::is_html(entry, "form") => {
                let id = if let Some(&id) = dom.form_collections.get(&node) {
                    id
                } else {
                    let id = self.new_dom_collection(Collection::FormControls(node))?;
                    self.dom.as_mut().unwrap().form_collections.insert(node, id);
                    id
                };
                if name == "length" {
                    let (_, length) = self.dom_collection_lookup(id, None)?;
                    return Ok(Value::Number(length as f64));
                }
                return Ok(Value::Object(id));
            }
            "acceptCharset" if forms::is_html(entry, "form") => {
                Value::String(entry.attribute("accept-charset").unwrap_or("").into())
            }
            "target"
                if ["a", "area", "base", "form"]
                    .iter()
                    .any(|tag| forms::is_html(entry, tag)) =>
            {
                Value::String(entry.attribute("target").unwrap_or("").into())
            }
            "htmlFor"
                if ["label", "output"]
                    .iter()
                    .any(|tag| forms::is_html(entry, tag)) =>
            {
                Value::String(entry.attribute("for").unwrap_or("").into())
            }
            "minLength" | "maxLength"
                if forms::is_html(entry, "input") || forms::is_html(entry, "textarea") =>
            {
                Value::Number(
                    entry
                        .attribute(&name.to_ascii_lowercase())
                        .and_then(|value| value.parse::<u32>().ok())
                        .map_or(-1.0, f64::from),
                )
            }
            "form"
                if ["input", "select", "textarea", "button"]
                    .iter()
                    .any(|tag| forms::is_html(entry, tag)) =>
            {
                return self.dom_value(forms::owner(&dom.document, node));
            }
            "files" if forms::is_html(entry, "input") => {
                return if forms::input(entry) == Some(Input::File) {
                    self.input_files(node, false)
                } else {
                    Ok(Value::Null)
                };
            }
            "validity"
                if ["input", "select", "textarea", "button"]
                    .iter()
                    .any(|tag| forms::is_html(entry, tag)) =>
            {
                return self.control_validity(node);
            }
            "willValidate"
                if ["input", "select", "textarea", "button"]
                    .iter()
                    .any(|tag| forms::is_html(entry, tag)) =>
            {
                Value::Boolean(forms::will_validate(&dom.document, node))
            }
            "validationMessage"
                if ["input", "select", "textarea", "button"]
                    .iter()
                    .any(|tag| forms::is_html(entry, tag)) =>
            {
                Value::String(
                    dom.forms
                        .validation_message(&dom.document, node)
                        .as_str()
                        .into(),
                )
            }
            "defaultSelected" if forms::is_html(entry, "option") => {
                Value::Boolean(entry.attribute("selected").is_some())
            }
            "selected" if forms::is_html(entry, "option") => {
                let select = forms::ancestors(&dom.document, node)
                    .find(|&id| forms::is_html(dom.document.node(id), "select"));
                Value::Boolean(select.map_or_else(
                    || dom.document.option_selected(node),
                    |select| {
                        dom.forms
                            .selection(
                                &dom.document,
                                select,
                                &forms::select_options(&dom.document, select),
                            )
                            .contains(&node)
                    },
                ))
            }
            "options" | "selectedOptions" if forms::is_html(entry, "select") => {
                let key = (node, name == "selectedOptions");
                if let Some(&id) = dom.option_collections.get(&key) {
                    return Ok(Value::Object(id));
                }
                let collection = self.new_dom_collection(Collection::Options(node, key.1))?;
                self.dom
                    .as_mut()
                    .unwrap()
                    .option_collections
                    .insert(key, collection);
                return Ok(Value::Object(collection));
            }
            "value" | "selectedIndex" if forms::is_html(entry, "select") => {
                self.charge(1 + dom.document.node_count() / 32)?;
                let dom = self.dom.as_ref().unwrap();
                let selected = dom.forms.first_selected(&dom.document, node);
                if name == "selectedIndex" {
                    Value::Number(selected.map_or(-1.0, |(index, _)| index as f64))
                } else {
                    Value::String(
                        selected
                            .map_or_else(String::new, |(_, option)| {
                                forms::option_value(&dom.document, option)
                            })
                            .as_str()
                            .into(),
                    )
                }
            }
            "defaultValue" if forms::is_html(entry, "textarea") => {
                self.charge(1 + entry.children.len() / 32)?;
                let document = &self.dom.as_ref().unwrap().document;
                Value::String(document.child_text_content(node).as_str().into())
            }
            "value" if forms::is_html(entry, "option") => {
                Value::String(forms::option_value(&dom.document, node).as_str().into())
            }
            "selectionStart" | "selectionEnd" | "selectionDirection"
                if forms::input(entry).is_some() =>
            {
                if !forms::supports_selection(entry) {
                    return Ok(Value::Null);
                }
                let (start, end, direction) = dom.text_range(node);
                match name.as_str() {
                    "selectionStart" => Value::Number(start as f64),
                    "selectionEnd" => Value::Number(end as f64),
                    _ => Value::String(direction.into()),
                }
            }
            "value" if forms::input(entry).is_some() || forms::is_html(entry, "button") => {
                let value = dom.forms.value(&dom.document, node);
                let text = match forms::input(entry) {
                    Some(Input::Textarea) => normalize_newlines(&value),
                    _ => value.to_string(),
                };
                Value::String(text.as_str().into())
            }
            "checked" if forms::is_html(entry, "input") => {
                Value::Boolean(dom.forms.checked(&dom.document, node))
            }
            "open" if forms::is_html(entry, "details") || forms::is_html(entry, "dialog") => {
                Value::Boolean(entry.attribute("open").is_some())
            }
            "returnValue"
                if forms::is_html(entry, "dialog")
                    && self.own_property(id, &"returnValue".into()).is_none() =>
            {
                Value::String("".into())
            }
            "control" if forms::is_html(entry, "label") => {
                return self.dom_value(forms::label_control(&dom.document, node));
            }
            "href"
                if ["a", "area", "link"]
                    .iter()
                    .any(|tag| forms::is_html(entry, tag)) =>
            {
                Value::String(
                    entry
                        .attribute(&name)
                        .map_or_else(String::new, |source| {
                            dom.resolve_document_url(source)
                                .map_or_else(|_| source.to_owned(), |url| url.to_string())
                        })
                        .as_str()
                        .into(),
                )
            }
            "rel"
                if ["a", "area", "link", "form"]
                    .iter()
                    .any(|tag| forms::is_html(entry, tag)) =>
            {
                Value::String(entry.attribute("rel").unwrap_or("").into())
            }
            "currentScript" if node == Document::ROOT => return self.dom_value(dom.current_script),
            "data" | "nodeValue" => match &entry.kind {
                NodeKind::Text(text)
                | NodeKind::Comment(text)
                | NodeKind::ProcessingInstruction { data: text, .. } => {
                    Value::String(text.as_str().into())
                }
                _ if name == "nodeValue" => Value::Null,
                _ => return self.read_property(&Value::Object(id), &property.clone().into()),
            },
            "target" if matches!(entry.kind, NodeKind::ProcessingInstruction { .. }) => {
                let NodeKind::ProcessingInstruction { target, .. } = &entry.kind else {
                    unreachable!()
                };
                Value::String(target.as_str().into())
            }
            "name" | "publicId" | "systemId" if matches!(entry.kind, NodeKind::Doctype { .. }) => {
                let NodeKind::Doctype {
                    name: doctype_name,
                    public_id,
                    system_id,
                } = &entry.kind
                else {
                    unreachable!()
                };
                let value = match name.as_str() {
                    "publicId" => public_id.as_deref(),
                    "systemId" => system_id.as_deref(),
                    _ => Some(doctype_name.as_str()),
                };
                Value::String(value.unwrap_or_default().into())
            }
            "innerHTML" if element || matches!(entry.kind, NodeKind::Fragment) => {
                self.charge(1 + self.dom.as_ref().unwrap().document.node_count() / 16)?;
                let document = &self.dom.as_ref().unwrap().document;
                Value::String(serialize_html(document, node, false).as_str().into())
            }
            "outerHTML" if element => {
                self.charge(1 + self.dom.as_ref().unwrap().document.node_count() / 16)?;
                let document = &self.dom.as_ref().unwrap().document;
                Value::String(serialize_html(document, node, true).as_str().into())
            }
            "innerText" if entry.namespace() == Some(Namespace::Html) => {
                let text = self.rendered_text(node)?;
                Value::String(text.as_str().into())
            }
            "textContent" => match &entry.kind {
                NodeKind::Document | NodeKind::Doctype { .. } => Value::Null,
                NodeKind::Comment(text) | NodeKind::ProcessingInstruction { data: text, .. } => {
                    Value::String(text.as_str().into())
                }
                _ => {
                    self.charge(1 + self.dom.as_ref().unwrap().document.node_count() / 32)?;
                    let text = self.dom.as_ref().unwrap().document.text_content(node);
                    Value::String(text.as_str().into())
                }
            },
            "cookie" if is_document => {
                let value = if node == Document::ROOT {
                    dom.cookies
                        .as_ref()
                        .map_or_else(String::new, DocumentCookies::get)
                } else {
                    String::new()
                };
                self.charge(1 + value.len() / 16)?;
                Value::String(value.as_str().into())
            }
            "content" if forms::is_html(entry, "template") => {
                return self.dom_value(dom.document.template_content(node));
            }
            "ownerDocument" => return self.dom_value(dom.document.owner_document(node)),
            "parentNode" => return self.dom_value(dom.document.dom_parent(node)),
            "parentElement" => {
                return self.dom_value(
                    dom.document
                        .dom_parent(node)
                        .filter(|&parent| dom.document.node(parent).name().is_some()),
                );
            }
            "lastChild" => return self.dom_value(dom.document.dom_children(node).last().copied()),
            "firstElementChild" | "lastElementChild" => {
                let children = dom.document.dom_children(node);
                let element = if name == "firstElementChild" {
                    children
                        .iter()
                        .find(|&&child| Self::is_element_node(&dom.document, child))
                } else {
                    children
                        .iter()
                        .rev()
                        .find(|&&child| Self::is_element_node(&dom.document, child))
                };
                return self.dom_value(element.copied());
            }
            "childElementCount" => {
                return Ok(Value::Number(
                    dom.document
                        .dom_children(node)
                        .iter()
                        .filter(|&&child| Self::is_element_node(&dom.document, child))
                        .count() as f64,
                ));
            }
            "nextElementSibling" | "previousElementSibling" | "nextSibling" | "previousSibling" => {
                let (before, after) = dom.document.sibling_slices(node);
                let element = |id: &&NodeId| Self::is_element_node(&dom.document, **id);
                let sibling = match name.as_str() {
                    "nextSibling" => after.first(),
                    "previousSibling" => before.last(),
                    "nextElementSibling" => after.iter().find(element),
                    _ => before.iter().rev().find(element),
                }
                .copied();
                return self.dom_value(sibling);
            }
            "children" | "childNodes" => {
                let elements = name == "children";
                if let Some(&id) = dom.collections.get(&(node, elements)) {
                    return Ok(Value::Object(id));
                }
                let id = self.new_dom_collection(Collection::Children(node, elements))?;
                self.dom
                    .as_mut()
                    .unwrap()
                    .collections
                    .insert((node, elements), id);
                Value::Object(id)
            }
            "attributes" if entry.name().is_some() => {
                if let Some(&id) = dom.attribute_maps.get(&node) {
                    return Ok(Value::Object(id));
                }
                let prototype = dom.named_node_map_prototype;
                let id = self.object(ObjectKind::DomAttributes(node))?;
                self.objects[id.0].prototype = Some(prototype);
                self.dom.as_mut().unwrap().attribute_maps.insert(node, id);
                Value::Object(id)
            }
            "isConnected" => Value::Boolean(matches!(
                dom.document.node(dom.tree_root(node, true)).kind,
                NodeKind::Document
            )),
            "shadowRoot" if element => {
                return self.dom_value(
                    dom.shadows
                        .get(&node)
                        .filter(|root| root.open)
                        .map(|root| root.root),
                );
            }
            "host" if dom.shadow_hosts.contains_key(&node) => {
                return self.dom_value(dom.shadow_hosts.get(&node).copied());
            }
            "mode" if dom.shadow_hosts.contains_key(&node) => Value::String(
                if dom.shadows[&dom.shadow_hosts[&node]].open {
                    "open"
                } else {
                    "closed"
                }
                .into(),
            ),
            "documentElement" if is_document => {
                return self.dom_value(dom.document.document_element(node));
            }
            "implementation" if node == Document::ROOT => Value::Object(dom.implementation),
            "implementation" if is_document => {
                if let Some(&implementation) = dom.other_implementations.get(&node) {
                    return Ok(Value::Object(implementation));
                }
                let prototype = self.objects[dom.implementation.0].prototype;
                let implementation = self.object(ObjectKind::DomImplementation(node))?;
                self.objects[implementation.0].prototype = prototype;
                self.dom
                    .as_mut()
                    .unwrap()
                    .other_implementations
                    .insert(node, implementation);
                Value::Object(implementation)
            }
            "forms" | "scripts" | "embeds" if is_document => {
                let tag = match name.as_str() {
                    "forms" => "form",
                    "scripts" => "script",
                    "embeds" => "embed",
                    _ => "img",
                };
                return Ok(Value::Object(
                    self.new_dom_collection(Collection::Tag(node, tag.into()))?,
                ));
            }
            "doctype" if is_document => {
                return self.dom_value(
                    entry
                        .children
                        .iter()
                        .copied()
                        .find(|&id| matches!(dom.document.node(id).kind, NodeKind::Doctype { .. })),
                );
            }
            "head" | "body" if is_document => {
                let found = entry
                    .children
                    .iter()
                    .filter(|&&id| forms::is_html(dom.document.node(id), "html"))
                    .flat_map(|&id| dom.document.dom_children(id))
                    .copied()
                    .find(|&id| {
                        let entry = dom.document.node(id);
                        forms::is_html(entry, name.as_str())
                            || (name == "body" && forms::is_html(entry, "frameset"))
                    });
                return self.dom_value(found);
            }
            "URL" | "documentURI" if is_document => {
                if node == Document::ROOT {
                    Value::String(dom.location.as_str().into())
                } else {
                    Value::String("about:blank".into())
                }
            }
            "designMode" if is_document => Value::String(
                if dom.document.design_mode.contains(&node) {
                    "on"
                } else {
                    "off"
                }
                .into(),
            ),
            "contentType" if is_document => {
                let value = if let Some(mime) = dom.document_mimes.get(&node) {
                    mime.as_str()
                } else if node == Document::ROOT {
                    if dom.document.is_html() {
                        "text/html"
                    } else {
                        "application/xml"
                    }
                } else {
                    let root = dom.document.document_element(node);
                    if root.is_some_and(|root| {
                        dom.document.node(root).namespace() == Some(Namespace::Svg)
                            && dom.document.node(root).name() == Some("svg")
                    }) {
                        "image/svg+xml"
                    } else {
                        "application/xml"
                    }
                };
                Value::String(value.into())
            }
            "hidden" if is_document => Value::Boolean(false),
            "visibilityState" if is_document => Value::String("visible".into()),
            "wasDiscarded" if is_document => Value::Boolean(false),
            "startViewTransition" if is_document => self
                .start_view_transition
                .map(Value::Object)
                .unwrap_or(Value::Undefined),
            "domain" if is_document => {
                // The legacy document.domain: the host, optionally relaxed to
                // a parent domain by the setter below.
                let domain = dom
                    .document_domain
                    .clone()
                    .or_else(|| dom.location.host_str().map(str::to_owned))
                    .unwrap_or_default();
                Value::String(domain.as_str().into())
            }
            "compatMode" if is_document => Value::String(
                if dom.quirks_document(node) {
                    "BackCompat"
                } else {
                    "CSS1Compat"
                }
                .into(),
            ),
            "characterSet" | "charset" | "inputEncoding" if is_document => {
                let encoding = if node == Document::ROOT {
                    dom.character_set
                } else {
                    "UTF-8"
                };
                Value::String(encoding.into())
            }
            "location" if node == Document::ROOT => Value::Object(dom.location_object),
            "location" if is_document => Value::Null,
            "defaultView" if is_document => {
                if node == Document::ROOT {
                    Value::Object(ObjectId::GLOBAL)
                } else {
                    self.blank_frame_view(id)
                }
            }
            "baseURI" => Value::String(
                crate::browser::document_base(&dom.document, &dom.location)
                    .as_str()
                    .into(),
            ),
            "readyState" if is_document && node != Document::ROOT => Value::String(
                if dom.document_writes.contains_key(&node) {
                    "loading"
                } else {
                    "complete"
                }
                .into(),
            ),
            "readyState" if node == Document::ROOT => Value::String(
                match dom.ready {
                    ReadyState::Loading => "loading",
                    ReadyState::Interactive => "interactive",
                    ReadyState::Complete => "complete",
                }
                .into(),
            ),
            _ if !fallback => Value::Undefined,
            _ if forms::is_html(entry, "form")
                && self.object_property(id, &property.clone().into()).is_none() =>
            {
                return self.form_named(node, &name);
            }
            _ => return self.read_property(&Value::Object(id), &property.clone().into()),
        })
    }

    pub(super) fn dom_interface_tag(&mut self, prototype: ObjectId, name: &str) {
        self.symbol_property(
            prototype,
            self.symbol_key(super::symbols::WellKnown::ToStringTag),
            Value::String(name.into()),
            super::properties::Attributes::data(false, false, true),
        );
    }

    pub(super) fn dom_select_indexed_property(
        &mut self,
        node: NodeId,
        key: &super::PropertyKey,
    ) -> RuntimeResult<Option<Value>> {
        let length = super::is_ascii(key.units(), "length");
        let index = super::array_index(key.units());
        if !length && index.is_none() {
            return Ok(None);
        }
        let dom = self.dom.as_ref().unwrap();
        if forms::is_html(dom.document.node(node), "form")
            && let Some(index) = index
        {
            let item = forms::listed_controls(&dom.document, node).nth(index as usize);
            return item.map(|id| self.dom_value(Some(id))).transpose();
        }
        if !forms::is_html(dom.document.node(node), "select") {
            return Ok(None);
        }
        self.charge(1 + dom.document.node_count() / 32)?;
        let document = &self.dom.as_ref().unwrap().document;
        let options = forms::select_options(document, node);
        if length {
            return Ok(Some(Value::Number(options.len() as f64)));
        }
        options
            .get(index.unwrap() as usize)
            .map(|&option| self.dom_value(Some(option)))
            .transpose()
    }

    // These keys follow attribute order and are recomputed after each DOM mutation.
    pub(super) fn attribute_keys(
        &self,
        id: ObjectId,
        enumerable_only: bool,
    ) -> Vec<super::PropertyKey> {
        let (node, dataset) = match self.objects[id.0].kind {
            ObjectKind::Dataset(node) => (node, true),
            ObjectKind::DomAttributes(node) => (node, false),
            _ => return Vec::new(),
        };
        let entry = self.dom.as_ref().unwrap().document.node(node);
        let NodeKind::Element { attributes, .. } = &entry.kind else {
            return Vec::new();
        };
        let mut keys = Vec::with_capacity(attributes.len());
        if !dataset {
            keys.extend((0..attributes.len()).map(super::PropertyKey::index));
            if enumerable_only {
                return keys;
            }
        }
        let html = self.dom.as_ref().unwrap().html_attribute_names(node);
        for attr in attributes {
            if dataset {
                if attr.namespace.is_some() {
                    continue;
                }
                let Some(suffix) = attr.name.strip_prefix("data-") else {
                    continue;
                };
                if suffix.bytes().any(|b| b.is_ascii_uppercase()) {
                    continue;
                }
                let mut name = String::new();
                let mut chars = suffix.chars().peekable();
                while let Some(c) = chars.next() {
                    if c == '-'
                        && let Some(next) = chars.next_if(|c| c.is_ascii_lowercase())
                    {
                        name.push(next.to_ascii_uppercase());
                    } else {
                        name.push(c);
                    }
                }
                keys.push(super::PropertyKey::from(name.as_str()));
            } else {
                let key = super::PropertyKey::from(attr.name.as_str());
                if attr.name != "length"
                    && !(html && attr.name.bytes().any(|b| b.is_ascii_uppercase()))
                    && super::array_index(key.units()).is_none()
                    && self.objects[id.0]
                        .prototype
                        .is_none_or(|p| self.object_property(p, &key).is_none())
                {
                    keys.push(key);
                }
            }
        }
        keys
    }

    pub(super) fn dom_attributes_property(
        &mut self,
        map: ObjectId,
        node: NodeId,
        name: &super::PropertyKey,
    ) -> RuntimeResult<Option<Value>> {
        let Some(key) = name.as_string() else {
            return Ok(None);
        };
        let dom = self.dom.as_ref().unwrap();
        let entry = dom.document.node(node);
        let NodeKind::Element { attributes, .. } = &entry.kind else {
            unreachable!()
        };
        if super::is_ascii(key.units(), "length") {
            return Ok(Some(Value::Number(attributes.len() as f64)));
        }
        let attribute = if let Some(index) = super::array_index(key.units()) {
            attributes.get(index as usize)
        } else {
            if self.objects[map.0]
                .prototype
                .is_some_and(|p| self.object_property(p, name).is_some())
            {
                return Ok(None);
            }
            let name = key.to_string_lossy();
            if dom.html_attribute_names(node) && name.bytes().any(|b| b.is_ascii_uppercase()) {
                return Ok(None);
            }
            entry.qualified_attribute(&name)
        };
        let Some(attribute) = attribute else {
            return Ok(None);
        };
        let attribute = attribute.clone();
        let state = self
            .dom
            .as_mut()
            .unwrap()
            .document
            .track_attribute(node, &attribute);
        self.attribute_node(attribute, state).map(Some)
    }

    fn attribute_node(
        &mut self,
        attribute: Attribute,
        state: crate::html::AttributeHandle,
    ) -> RuntimeResult<Value> {
        let existing = state.lock().expect("attribute state lock").script_wrapper;
        if let Some(existing) = existing
            && let Some(object) = self.objects.get(existing)
            && let ObjectKind::DomAttribute(node) = &object.kind
            && std::sync::Arc::ptr_eq(&node.state, &state)
        {
            return Ok(Value::Object(ObjectId::new(existing)));
        }
        let node = AttributeNode {
            attribute,
            state: state.clone(),
        };
        let id = self.object(ObjectKind::DomAttribute(node))?;
        self.objects[id.0].prototype = Some(self.dom.as_ref().unwrap().attr_prototype);
        state.lock().expect("attribute state lock").script_wrapper = Some(id.0);
        Ok(Value::Object(id))
    }

    pub(super) fn dom_attribute_get(
        &mut self,
        id: ObjectId,
        key: &JsString,
    ) -> RuntimeResult<Value> {
        let ObjectKind::DomAttribute(node) = &self.objects[id.0].kind else {
            unreachable!()
        };
        let dom = self.dom.as_ref().unwrap();
        match key.to_string_lossy().as_str() {
            "compareDocumentPosition" => {
                Ok(Value::Object(dom.methods["compareDocumentPosition"].1))
            }
            "isEqualNode" => Ok(Value::Object(dom.methods["isEqualNode"].1)),
            "name" | "nodeName" => Ok(Value::String(node.attribute.name.as_str().into())),
            "localName" => Ok(Value::String(node.attribute.local_name().into())),
            "namespaceURI" => Ok(node
                .attribute
                .namespace
                .as_ref()
                .map_or(Value::Null, |namespace| {
                    Value::String(namespace.uri().into())
                })),
            "prefix" => Ok(node
                .attribute
                .namespace
                .as_ref()
                .and_then(|_| node.attribute.name.split_once(':'))
                .map_or(Value::Null, |(prefix, _)| Value::String(prefix.into()))),
            "value" | "nodeValue" | "textContent" => {
                Ok(Value::String(node.value(&dom.document).as_str().into()))
            }
            "specified" => Ok(Value::Boolean(true)),
            "nodeType" => Ok(Value::Number(2.0)),
            "ownerElement" => self.dom_value(node.owner()),
            "ownerDocument" => {
                let state = node.state.lock().expect("attribute state lock");
                let document = state
                    .owner
                    .and_then(|owner| dom.document.owner_document(owner))
                    .unwrap_or(state.document);
                drop(state);
                self.dom_value(Some(document))
            }
            "parentElement" | "parentNode" | "previousSibling" | "nextSibling" | "firstChild"
            | "lastChild" => Ok(Value::Null),
            _ => self.read_property(&Value::Object(id), &key.clone().into()),
        }
    }

    pub(super) fn dom_attribute_set(
        &mut self,
        id: ObjectId,
        key: &JsString,
        value: Value,
    ) -> RuntimeResult<()> {
        let text = if value == Value::Null && !super::is_ascii(key.units(), "value") {
            String::new()
        } else {
            self.as_string(value)?.to_string_lossy()
        };
        self.allocate()?;
        let ObjectKind::DomAttribute(node) = &self.objects[id.0].kind else {
            unreachable!()
        };
        if let Some(owner) = node.owner() {
            let mut attribute = node.attribute.clone();
            attribute.value = text;
            if attribute.namespace.is_none() && attribute.name == "type" {
                self.set_dom_attribute(owner, attribute.name, Some(attribute.value));
            } else {
                self.dom
                    .as_mut()
                    .unwrap()
                    .document
                    .set_attribute_ns(owner, attribute);
            }
            self.run_custom_element_reactions()?;
        } else {
            node.state.lock().expect("attribute state lock").value = text;
        }
        Ok(())
    }

    fn html_collection(&self, id: ObjectId) -> bool {
        matches!(&self.objects[id.0].kind,ObjectKind::DomCollection(c) if !matches!(c,Collection::Radio(..)|Collection::Labels(_)|Collection::Static(_)|Collection::Children(_,false)|Collection::Name(..)|Collection::All(_)))
    }

    fn collection_names(
        &mut self,
        id: ObjectId,
    ) -> RuntimeResult<crate::hash::IndexMap<String, NodeId>> {
        let mut names = crate::hash::IndexMap::default();
        if !self.html_collection(id) {
            return Ok(names);
        }
        let mut nodes = Vec::new();
        self.query_collection(id, None, Some(&mut nodes))?;
        self.charge(nodes.len())?;
        let doc = &self.dom.as_ref().unwrap().document;
        for node in nodes {
            let el = doc.node(node);
            for attr in ["id", "name"] {
                if attr == "name" && el.namespace() != Some(Namespace::Html) {
                    continue;
                }
                if let Some(name) = el.attribute(attr).filter(|n| !n.is_empty()) {
                    names.entry(name.to_owned()).or_insert(node);
                }
            }
        }
        Ok(names)
    }

    fn visible_collection_name(&self, id: ObjectId, key: &super::PropertyKey) -> bool {
        key.as_string().is_some_and(|s| !s.units().is_empty())
            && super::array_index(key.units()).is_none()
            && !["length", "item", "namedItem"]
                .iter()
                .any(|n| super::is_ascii(key.units(), n))
            && self.own_property(id, key).is_none()
            && self.objects[id.0]
                .prototype
                .is_none_or(|p| self.object_property(p, key).is_none())
    }

    pub(super) fn collection_named_keys(
        &mut self,
        id: ObjectId,
    ) -> RuntimeResult<Vec<super::PropertyKey>> {
        Ok(self
            .collection_names(id)?
            .into_keys()
            .map(|s| super::PropertyKey::from(s.as_str()))
            .filter(|key| self.visible_collection_name(id, key))
            .collect())
    }

    pub(super) fn collection_named_node(
        &mut self,
        id: ObjectId,
        key: &super::PropertyKey,
    ) -> RuntimeResult<Option<NodeId>> {
        if !self.html_collection(id) || !self.visible_collection_name(id, key) {
            return Ok(None);
        }
        let name = key.as_string().unwrap().to_string_lossy();
        Ok(self.collection_names(id)?.get(&name).copied())
    }

    pub(super) fn dom_collection_property(
        &mut self,
        id: ObjectId,
        key: &super::PropertyKey,
    ) -> RuntimeResult<Option<Value>> {
        if super::is_ascii(key.units(), "item") {
            return Ok(Some(Value::Object(
                self.dom.as_ref().unwrap().methods["item"].1,
            )));
        }
        if super::is_ascii(key.units(), "namedItem")
            && (id.is_html_dda() || self.html_collection(id))
        {
            return Ok(Some(Value::Object(
                self.dom.as_ref().unwrap().methods["namedItem"].1,
            )));
        }
        if super::is_ascii(key.units(), "length") {
            let (_, length) = self.dom_collection_lookup(id, None)?;
            return Ok(Some(Value::Number(length as f64)));
        }
        if let Some(index) = super::array_index(key.units()) {
            let (node, _) = self.dom_collection_lookup(id, Some(index as usize))?;
            return node.map(|node| self.dom_value(Some(node))).transpose();
        }
        if id.is_html_dda()
            && let Some(name) = key.as_string()
            && self.own_property(id, key).is_none()
            && self
                .object_property(self.dom.as_ref().unwrap().all_prototype, key)
                .is_none()
        {
            let value = self.all_named(id, &name.to_string_lossy())?;
            return Ok((value != Value::Null).then_some(value));
        }
        if let ObjectKind::DomCollection(Collection::FormControls(form)) = self.objects[id.0].kind
            && self.visible_collection_name(id, key)
        {
            let value = self.form_named(form, &key.as_string().unwrap().to_string_lossy())?;
            return Ok((value != Value::Undefined).then_some(value));
        }
        if let Some(node) = self.collection_named_node(id, key)? {
            return self.dom_value(Some(node)).map(Some);
        }
        Ok(None)
    }

    fn new_dom_collection(&mut self, collection: Collection) -> RuntimeResult<ObjectId> {
        let dom = self.dom.as_ref().unwrap();
        let prototype = match collection {
            Collection::Radio(..) => dom.radio_list,
            Collection::Labels(_) => dom.node_list_prototype,
            Collection::Options(_, false) => dom.option_list,
            Collection::FormControls(_) => dom.control_list,
            Collection::All(_) => dom.all_prototype,
            Collection::Static(_) | Collection::Children(_, false) | Collection::Name(..) => {
                dom.node_list_prototype
            }
            Collection::Tag(..)
            | Collection::AllNamed(..)
            | Collection::TagNs { .. }
            | Collection::Named(_)
            | Collection::Images(_)
            | Collection::Class { .. }
            | Collection::Children(_, true)
            | Collection::Table(..)
            | Collection::Options(_, true) => dom.html_collection_prototype,
        };
        let id = self.object(ObjectKind::DomCollection(collection))?;
        self.objects[id.0].prototype = Some(prototype);
        Ok(id)
    }

    /// Named access on the Window object: an element found by `id`, or by the
    /// `name` attribute of a linkable element, exposed as a global property.
    pub(super) fn window_named(&mut self, name: &str) -> RuntimeResult<Option<Value>> {
        let Some(dom) = self.dom.as_ref() else {
            return Ok(None);
        };
        if !dom.document.is_html() {
            return Ok(None);
        }
        let revision = dom.document.revision;
        let stale = !dom
            .named_elements
            .borrow()
            .as_ref()
            .is_some_and(|(cached, _)| *cached == revision);
        if stale {
            let cost = 1 + dom.document.node_count() / 16;
            self.charge(cost)?;
            let mut map: HashMap<String, Vec<NodeId>> = HashMap::default();
            let dom = self.dom.as_ref().unwrap();
            for (id, node) in dom.document.walk(Document::ROOT).skip(1) {
                if let Some(value) = node.attribute("id").filter(|value| !value.is_empty()) {
                    let nodes = map.entry(value.to_string()).or_default();
                    if !nodes.contains(&id) {
                        nodes.push(id);
                    }
                }
                if let Some(tag) = node.name()
                    && matches!(
                        tag,
                        "a" | "applet"
                            | "area"
                            | "embed"
                            | "form"
                            | "frame"
                            | "frameset"
                            | "iframe"
                            | "img"
                            | "object"
                    )
                    && let Some(value) = node.attribute("name").filter(|value| !value.is_empty())
                {
                    let nodes = map.entry(value.to_string()).or_default();
                    if !nodes.contains(&id) {
                        nodes.push(id);
                    }
                }
            }
            *dom.named_elements.borrow_mut() = Some((revision, map));
        }
        let dom = self.dom.as_ref().unwrap();
        let cache = dom.named_elements.borrow();
        let Some((_, map)) = cache.as_ref() else {
            return Ok(None);
        };
        let Some(nodes) = map.get(name) else {
            return Ok(None);
        };
        let nodes = nodes.clone();
        drop(cache);
        Ok(Some(match nodes.as_slice() {
            [single] => self.dom_value(Some(*single))?,
            _ => Value::Object(self.new_dom_collection(Collection::Named(nodes))?),
        }))
    }

    pub(super) fn window_named_has(&mut self, name: &str) -> RuntimeResult<bool> {
        Ok(self.window_named(name)?.is_some())
    }

    /// Converts a CharacterData offset argument, raising IndexSizeError past the end.
    fn character_data_offset(&mut self, value: Value, length: usize) -> RuntimeResult<usize> {
        let number = self.as_number(value)?;
        let offset = super::to_u32(number) as usize;
        if offset > length {
            let error = self.dom_exception(
                "IndexSizeError".into(),
                "the offset is larger than the data length".into(),
            )?;
            return Err(Fault::Throw(error));
        }
        Ok(offset)
    }

    /// `Node.normalize`: merge adjacent text nodes and drop empty ones.
    fn normalize_node(&mut self, node: NodeId) {
        let document = &mut self.dom.as_mut().unwrap().document;
        let children = document.node(node).children.clone();
        let mut previous: Option<NodeId> = None;
        let mut descendants = Vec::new();
        for child in children {
            match document.node(child).kind.clone() {
                NodeKind::Text(text) => {
                    if let Some(target) = previous {
                        let length = document
                            .text_mut(target)
                            .map_or(0, |content| content.encode_utf16().count());
                        document.replace_character_data(target, length, 0, &text);
                        document.cursor_merge(child, target, length);
                        document.remove_child(node, child);
                    } else if text.is_empty() {
                        document.remove_child(node, child);
                    } else {
                        previous = Some(child);
                    }
                }
                NodeKind::Element { .. } => {
                    descendants.push(child);
                    previous = None;
                }
                _ => previous = None,
            }
        }
        for child in descendants {
            self.normalize_node(child);
        }
    }

    pub(super) fn dom_collection_has_property(
        &mut self,
        id: ObjectId,
        key: &super::PropertyKey,
    ) -> RuntimeResult<bool> {
        if super::is_ascii(key.units(), "length") || super::is_ascii(key.units(), "item") {
            return Ok(true);
        }
        if let Some(index) = super::array_index(key.units()) {
            let (node, _) = self.dom_collection_lookup(id, Some(index as usize))?;
            return Ok(node.is_some());
        }
        if id.is_html_dda() {
            return Ok(self.dom_collection_property(id, key)?.is_some());
        }
        Ok(self.collection_named_node(id, key)?.is_some())
    }

    pub(super) fn dom_collection_length(&mut self, id: ObjectId) -> RuntimeResult<usize> {
        self.dom_collection_lookup(id, None)
            .map(|(_, length)| length)
    }

    fn dom_collection_lookup(
        &mut self,
        id: ObjectId,
        index: Option<usize>,
    ) -> RuntimeResult<(Option<NodeId>, usize)> {
        self.query_collection(id, index, None)
    }

    // Use the same traversal for indexed reads and named properties. Repeated
    // item(i) calls would walk the entire subtree once per element.
    fn query_collection(
        &mut self,
        id: ObjectId,
        index: Option<usize>,
        mut snapshot: Option<&mut Vec<NodeId>>,
    ) -> RuntimeResult<(Option<NodeId>, usize)> {
        if matches!(
            self.objects[id.0].kind,
            ObjectKind::DomCollection(Collection::Class { .. })
        ) {
            self.refresh_class_collection(id)?;
            let ObjectKind::DomCollection(Collection::Class {
                cache: Some((_, nodes)),
                ..
            }) = &self.objects[id.0].kind
            else {
                unreachable!();
            };
            if let Some(out) = snapshot {
                out.extend_from_slice(nodes);
            }
            return Ok((
                index.and_then(|index| nodes.get(index)).copied(),
                nodes.len(),
            ));
        }
        let ObjectKind::DomCollection(collection) = &self.objects[id.0].kind else {
            return Err(Error::new(ErrorKind::Type, "DOM collection receiver required").into());
        };
        if matches!(collection, Collection::Table(..)) {
            let result = self.table_collection_item(id, index)?;
            if let Some(out) = snapshot
                && let ObjectKind::DomCollection(Collection::Table(_, _, Some((_, items)))) =
                    &self.objects[id.0].kind
            {
                out.extend_from_slice(items);
            }
            return Ok(result);
        }
        if let Collection::Options(select, selected) = collection {
            let dom = self.dom.as_ref().unwrap();
            let options = forms::select_options(&dom.document, *select);
            let options = if *selected {
                dom.forms.selection(&dom.document, *select, &options)
            } else {
                options
            };
            if let Some(out) = snapshot {
                out.extend_from_slice(&options);
            }
            return Ok((
                index.and_then(|index| options.get(index).copied()),
                options.len(),
            ));
        }
        if let Collection::Static(nodes) | Collection::Named(nodes) = collection {
            if let Some(out) = snapshot {
                out.extend_from_slice(nodes);
            }
            return Ok((
                index.and_then(|index| nodes.get(index)).copied(),
                nodes.len(),
            ));
        }
        let document = &self.dom.as_ref().unwrap().document;
        let cost = match collection {
            Collection::Children(_, false) => 1,
            Collection::Children(root, true) => 1 + document.dom_children(*root).len(),
            Collection::Tag(..)
            | Collection::AllNamed(..)
            | Collection::TagNs { .. }
            | Collection::Images(_)
            | Collection::All(_)
            | Collection::Name(..)
            | Collection::Labels(_)
            | Collection::Radio(..)
            | Collection::FormControls(_) => document.node_count(),
            Collection::Static(_)
            | Collection::Named(_)
            | Collection::Class { .. }
            | Collection::Table(..)
            | Collection::Options(..) => {
                unreachable!()
            }
        };
        self.charge(cost)?;
        let dom = self.dom.as_ref().unwrap();
        let doc = &dom.document;
        let ObjectKind::DomCollection(collection) = &self.objects[id.0].kind else {
            unreachable!()
        };
        Ok(match collection {
            Collection::Children(root, false) => {
                let nodes = doc.dom_children(*root);
                (
                    index.and_then(|index| nodes.get(index).copied()),
                    nodes.len(),
                )
            }
            Collection::Children(root, true) => {
                doc.live_elements(*root, None, false, index, snapshot)
            }
            Collection::Tag(root, tag) => {
                doc.live_elements(*root, Some(tag), dom.html_context(*root), index, snapshot)
            }
            Collection::Labels(control) => {
                let root = forms::ancestors(doc, *control).last().unwrap_or(*control);
                let items: Vec<_> = doc
                    .walk(root)
                    .filter_map(|(id, el)| {
                        (forms::is_html(el, "label")
                            && forms::label_control(doc, id) == Some(*control))
                        .then_some(id)
                    })
                    .collect();
                if let Some(out) = snapshot {
                    out.extend_from_slice(&items);
                }
                (index.and_then(|i| items.get(i).copied()), items.len())
            }
            Collection::Radio(form, name) => {
                let items = platform::named_controls(doc, *form, name);
                if let Some(out) = snapshot {
                    out.extend_from_slice(&items);
                }
                (index.and_then(|i| items.get(i).copied()), items.len())
            }
            Collection::FormControls(form) => {
                let mut nodes = forms::listed_controls(doc, *form);
                if let Some(out) = snapshot.take() {
                    out.extend(nodes);
                    (None, out.len())
                } else if let Some(i) = index {
                    (nodes.nth(i), 0)
                } else {
                    (None, nodes.count())
                }
            }
            Collection::All(root) | Collection::AllNamed(root, _) => {
                let mut nodes = doc.walk(*root).skip(1).filter_map(|(id, node)| {
                    node.name()?;
                    if let Collection::AllNamed(_, name) = collection
                        && !document_all::matches(node, name)
                    {
                        return None;
                    }
                    Some(id)
                });
                if let Some(out) = snapshot.take() {
                    out.extend(nodes);
                    (None, out.len())
                } else if let Some(i) = index {
                    (nodes.nth(i), 0)
                } else {
                    (None, nodes.count())
                }
            }
            Collection::Images(root) => {
                let mut nodes = doc
                    .walk(*root)
                    .skip(1)
                    .filter_map(|(id, node)| forms::is_html(node, "img").then_some(id));
                if let Some(out) = snapshot.take() {
                    out.extend(nodes);
                    (None, out.len())
                } else if let Some(i) = index {
                    (nodes.nth(i), 0)
                } else {
                    (None, nodes.count())
                }
            }
            Collection::Name(root, name) => {
                let mut nodes = doc.walk(*root).skip(1).filter_map(|(id, node)| {
                    (node.namespace() == Some(Namespace::Html)
                        && node.attribute("name") == Some(name.as_str()))
                    .then_some(id)
                });
                if let Some(out) = snapshot.take() {
                    out.extend(nodes);
                    (None, out.len())
                } else if let Some(i) = index {
                    (nodes.nth(i), 0)
                } else {
                    (None, nodes.count())
                }
            }
            Collection::TagNs {
                root,
                namespace,
                local,
            } => {
                let mut nodes = doc.walk(*root).skip(1).filter_map(|(id, node)| {
                    let tag = node.name()?;
                    let namespace_matches = match namespace.as_deref() {
                        None => true,
                        Some("") => doc.node_namespace(id).is_none(),
                        Some(uri) => doc.node_namespace(id) == Some(uri),
                    };
                    (namespace_matches && (local == "*" || tag == local)).then_some(id)
                });
                if let Some(out) = snapshot.take() {
                    out.extend(nodes);
                    (None, out.len())
                } else if let Some(i) = index {
                    (nodes.nth(i), 0)
                } else {
                    (None, nodes.count())
                }
            }
            Collection::Static(_)
            | Collection::Named(_)
            | Collection::Class { .. }
            | Collection::Table(..)
            | Collection::Options(..) => {
                unreachable!()
            }
        })
    }

    fn refresh_class_collection(&mut self, id: ObjectId) -> RuntimeResult<()> {
        let doc = &self.dom.as_ref().unwrap().document;
        let revision = doc.revision;
        let ObjectKind::DomCollection(Collection::Class { cache, .. }) = &self.objects[id.0].kind
        else {
            unreachable!();
        };
        if cache
            .as_ref()
            .is_some_and(|(cached, _)| *cached == revision)
        {
            return Ok(());
        }
        let ObjectKind::DomCollection(Collection::Class { root, names, .. }) =
            &self.objects[id.0].kind
        else {
            unreachable!();
        };
        let root = *root;
        let cost = if names.is_empty() {
            1
        } else {
            doc.node_count().saturating_mul(names.len())
        };
        self.charge(cost)?;
        let doc = &self.dom.as_ref().unwrap().document;
        let quirks = doc.quirks_mode
            && (root == Document::ROOT || doc.owner_document(root) == Some(Document::ROOT));
        let ObjectKind::DomCollection(Collection::Class { names, cache, .. }) =
            &mut self.objects[id.0].kind
        else {
            unreachable!();
        };
        let nodes = if names.is_empty() {
            Vec::new()
        } else {
            doc.walk(root)
                .skip(1)
                .filter_map(|(id, node)| {
                    let classes = node.attribute("class")?;
                    names
                        .iter()
                        .all(|name| {
                            classes.split(dom_space).any(|class| {
                                class == name || (quirks && class.eq_ignore_ascii_case(name))
                            })
                        })
                        .then_some(id)
                })
                .collect()
        };
        *cache = Some((revision, nodes));
        Ok(())
    }

    /// `document.domain = value`: the legacy same-origin relaxation. The new
    /// domain must be a suffix of the current host, otherwise the assignment
    /// throws a SecurityError.
    fn assign_document_domain(&mut self, value: Value) -> RuntimeResult<()> {
        let requested = self.as_string(value)?.to_string_lossy();
        let requested = requested.trim().trim_end_matches('.').to_ascii_lowercase();
        if requested.is_empty() {
            return Err(Fault::Throw(
                self.dom_exception("SecurityError".into(), "invalid domain".into())?,
            ));
        }
        let host = self
            .dom
            .as_ref()
            .unwrap()
            .location
            .host_str()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let allowed = host == requested
            || (host.ends_with(&requested)
                && host
                    .as_bytes()
                    .get(host.len().wrapping_sub(requested.len() + 1))
                    == Some(&b'.'));
        if !allowed || host.is_empty() {
            return Err(Fault::Throw(self.dom_exception(
                "SecurityError".into(),
                "the new domain must be a suffix of the current host".into(),
            )?));
        }
        self.dom.as_mut().unwrap().document_domain = Some(requested);
        Ok(())
    }

    fn require_text_selection(&mut self, node: NodeId) -> RuntimeResult<()> {
        if !forms::supports_selection(self.dom.as_ref().unwrap().document.node(node)) {
            return Err(Fault::Throw(self.dom_exception(
                "InvalidStateError".into(),
                "Input does not support text selection".into(),
            )?));
        }
        Ok(())
    }

    pub(super) fn dom_set(
        &mut self,
        id: ObjectId,
        node: NodeId,
        key: JsString,
        value: Value,
    ) -> RuntimeResult<()> {
        let name = key.to_string_lossy();
        if let Some(attr) =
            super::tokens::reflected(self.dom.as_ref().unwrap().document.node(node), &name)
        {
            let text = self.as_string(value)?.to_string_lossy();
            self.dom
                .as_mut()
                .unwrap()
                .document
                .set_attribute(node, attr.into(), Some(text));
            return Ok(());
        }
        let element = self
            .dom
            .as_ref()
            .unwrap()
            .document
            .node(node)
            .name()
            .is_some();
        match name.as_str() {
            "selectionStart" | "selectionEnd" | "selectionDirection"
                if forms::input(self.dom.as_ref().unwrap().document.node(node)).is_some() =>
            {
                self.require_text_selection(node)?;
                let (mut start, mut end, mut direction) =
                    self.dom.as_ref().unwrap().text_range(node);
                match name.as_str() {
                    "selectionStart" => {
                        start = super::to_u32(self.as_number(value)?) as usize;
                        end = end.max(start);
                    }
                    "selectionEnd" => end = super::to_u32(self.as_number(value)?) as usize,
                    _ => direction = selection_direction(&self.as_string(value)?.to_string_lossy()),
                }
                self.dom
                    .as_mut()
                    .unwrap()
                    .set_text_range(node, start, end, direction);
            }
            #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
            "currentTime" | "volume" | "muted" | "playbackRate"
                if matches!(
                    self.dom.as_ref().unwrap().document.node(node).name(),
                    Some("video" | "audio")
                ) && self.get_video_stream(node).nullish() =>
            {
                let number = if name == "muted" {
                    f64::from(u8::from(value.truthy()))
                } else {
                    self.as_number(value)?
                };
                return self.change_media(node, &name, number);
            }
            "controls" | "loop" | "autoplay" | "defaultMuted"
                if matches!(
                    self.dom.as_ref().unwrap().document.node(node).name(),
                    Some("video" | "audio")
                ) =>
            {
                self.set_dom_attribute(
                    node,
                    if name == "defaultMuted" {
                        "muted".into()
                    } else {
                        name
                    },
                    value.truthy().then(String::new),
                );
            }
            "hidden"
                if self.dom.as_ref().unwrap().document.node(node).namespace()
                    == Some(Namespace::Html) =>
            {
                let attribute = match &value {
                    Value::String(text)
                        if text.to_string_lossy().eq_ignore_ascii_case("until-found") =>
                    {
                        Some("until-found".to_owned())
                    }
                    _ => value.truthy().then(String::new),
                };
                self.set_dom_attribute(node, name, attribute);
            }
            "scrollParent" if element => {}
            "scrollTop" | "scrollLeft" if element => {
                let number = self.as_number(value)?;
                let mut position = self.element_scroll_position(node)?;
                position[usize::from(name == "scrollTop")] =
                    if number.is_finite() { number } else { 0.0 };
                return self.move_element_scroll(node, position);
            }
            "srcObject"
                if forms::is_html(self.dom.as_ref().unwrap().document.node(node), "video")
                    || forms::is_html(self.dom.as_ref().unwrap().document.node(node), "audio") =>
            {
                return self.set_video_stream(node, value);
            }
            "designMode"
                if matches!(
                    self.dom.as_ref().unwrap().document.node(node).kind,
                    NodeKind::Document
                ) =>
            {
                let value = self.as_string(value)?.to_string_lossy();
                let doc = &mut self.dom.as_mut().unwrap().document;
                let changed = if value.eq_ignore_ascii_case("on") {
                    doc.design_mode.insert(node)
                } else if value.eq_ignore_ascii_case("off") {
                    doc.design_mode.remove(&node)
                } else {
                    false
                };
                if changed {
                    doc.revision += 1;
                }
            }
            "title"
                if matches!(
                    self.dom.as_ref().unwrap().document.node(node).kind,
                    NodeKind::Document
                ) =>
            {
                return self.assign_property_checked(id, key.into(), value, false);
            }
            "adoptedStyleSheets"
                if node == Document::ROOT
                    || self.dom.as_ref().unwrap().shadow_hosts.contains_key(&node) =>
            {
                return self.adopt_stylesheets(node, value);
            }
            "location" if node == Document::ROOT => return self.navigate_location(value),
            "domain" if node == Document::ROOT => return self.assign_document_domain(value),
            "URL" | "documentURI" | "compatMode" | "hidden" | "visibilityState"
            | "wasDiscarded" | "scrollingElement"
                if node == Document::ROOT => {}
            "defaultView" | "characterSet" | "charset" | "inputEncoding"
                if matches!(
                    self.dom.as_ref().unwrap().document.node(node).kind,
                    NodeKind::Document
                ) => {}
            "baseURI" => {}
            "contentWindow" | "contentDocument"
                if forms::is_html(self.dom.as_ref().unwrap().document.node(node), "iframe") => {}
            "preload" | "poster"
                if matches!(
                    self.dom.as_ref().unwrap().document.node(node).name(),
                    Some("audio" | "video")
                ) =>
            {
                let text = self.as_string(value)?.to_string_lossy();
                if name == "poster" {
                    self.dom.as_mut().unwrap().image_sources_changed = true;
                }
                self.set_dom_attribute(node, name, Some(text));
            }
            "src" | "srcdoc" | "name" | "content" | "lang" | "media" | "srcset" | "sizes"
            | "type"
                if {
                    let entry = self.dom.as_ref().unwrap().document.node(node);
                    (name == "src" && matches!(entry.name(), Some("video" | "audio" | "source")))
                        || (matches!(name.as_str(), "srcset" | "sizes" | "type" | "media")
                            && forms::is_html(entry, "source"))
                        || (name == "media" && matches!(entry.name(), Some("style" | "link")))
                        || (matches!(name.as_str(), "src" | "srcdoc" | "name")
                            && forms::is_html(entry, "iframe"))
                        || (name == "lang" && entry.namespace() == Some(Namespace::Html))
                        || (name == "name" && document_all::reflects_name(entry))
                        || (name == "content" && forms::is_html(entry, "meta"))
                } =>
            {
                let text = self.as_string(value)?.to_string_lossy();
                self.allocate()?;
                self.set_dom_attribute(node, name, Some(text));
            }
            "href" | "rel"
                if ["a", "area", "link"].iter().any(|tag| {
                    forms::is_html(self.dom.as_ref().unwrap().document.node(node), tag)
                }) || (name == "rel"
                    && forms::is_html(self.dom.as_ref().unwrap().document.node(node), "form")) =>
            {
                let value = self.as_string(value)?.to_string_lossy();
                self.allocate()?;
                self.dom
                    .as_mut()
                    .unwrap()
                    .document
                    .set_attribute(node, name, Some(value));
            }
            "cookie" if node == Document::ROOT => {
                let value = self.as_string(value)?.to_string_lossy();
                self.charge(1 + value.len() / 16)?;
                if let Some(cookies) = &self.dom.as_ref().unwrap().cookies {
                    cookies.set(&value);
                }
            }
            "required" | "multiple" | "disabled" | "readOnly" | "noValidate" | "formNoValidate"
                if reflects_boolean_attribute(
                    self.dom.as_ref().unwrap().document.node(node),
                    &name,
                ) =>
            {
                self.set_dom_attribute(
                    node,
                    name.to_ascii_lowercase(),
                    value.truthy().then(String::new),
                );
            }
            "acceptCharset"
                if forms::is_html(self.dom.as_ref().unwrap().document.node(node), "form") =>
            {
                let text = self.as_string(value)?.to_string_lossy();
                self.set_dom_attribute(node, "accept-charset".into(), Some(text));
            }
            "pattern" | "min" | "max" | "step" | "accept"
                if forms::is_html(self.dom.as_ref().unwrap().document.node(node), "input") =>
            {
                let text = self.as_string(value)?.to_string_lossy();
                self.set_dom_attribute(node, name, Some(text));
            }
            "placeholder" | "alt" | "target" | "htmlFor"
                if {
                    let entry = self.dom.as_ref().unwrap().document.node(node);
                    let tags: &[&str] = match name.as_str() {
                        "placeholder" => &["input", "textarea"],
                        "alt" => &["img", "area", "input"],
                        "target" => &["a", "area", "base", "form"],
                        "htmlFor" => &["label", "output"],
                        _ => &["form"],
                    };
                    tags.iter().any(|tag| forms::is_html(entry, tag))
                } =>
            {
                let text = self.as_string(value)?.to_string_lossy();
                let attribute = if name == "htmlFor" {
                    "for".into()
                } else {
                    name
                };
                self.set_dom_attribute(node, attribute, Some(text));
            }
            "minLength" | "maxLength"
                if ["input", "textarea"].iter().any(|tag| {
                    forms::is_html(self.dom.as_ref().unwrap().document.node(node), tag)
                }) =>
            {
                let number = super::to_u32(self.as_number(value)?) as i32;
                if number < 0 {
                    return Err(Fault::Throw(self.dom_exception(
                        "IndexSizeError".into(),
                        "Length must be nonnegative".into(),
                    )?));
                }
                self.set_dom_attribute(node, name.to_ascii_lowercase(), Some(number.to_string()));
            }
            "length"
                if forms::is_html(self.dom.as_ref().unwrap().document.node(node), "select") =>
            {
                self.resize_select_options(node, value)?
            }
            "command"
                if forms::is_html(self.dom.as_ref().unwrap().document.node(node), "button") =>
            {
                let command = self.as_string(value)?.to_string_lossy();
                self.set_dom_attribute(node, name, Some(command));
            }
            "files"
                if forms::input(self.dom.as_ref().unwrap().document.node(node))
                    == Some(Input::File)
                    && !value.nullish() =>
            {
                self.assign_files(node, value)?
            }
            "files" | "validity" | "willValidate" | "validationMessage" | "options"
            | "selectedOptions" => {}
            "defaultSelected"
                if forms::is_html(self.dom.as_ref().unwrap().document.node(node), "option") =>
            {
                self.set_dom_attribute(node, "selected".into(), value.truthy().then(String::new));
            }
            "selected"
                if forms::is_html(self.dom.as_ref().unwrap().document.node(node), "option") =>
            {
                let selected = value.truthy();
                let dom = self.dom.as_mut().unwrap();
                let select = forms::ancestors(&dom.document, node)
                    .find(|&id| forms::is_html(dom.document.node(id), "select"));
                if let Some(select) = select {
                    let options = forms::select_options(&dom.document, select);
                    let mut selection = dom.forms.selection(&dom.document, select, &options);
                    if selected {
                        if dom.document.node(select).attribute("multiple").is_none() {
                            selection.clear();
                        }
                        if !selection.contains(&node) {
                            selection.push(node);
                        }
                    } else {
                        selection.retain(|&id| id != node);
                    }
                    dom.forms.select(select, selection);
                }
                dom.document.set_option_selected(node, selected, true);
            }
            "value" | "selectedIndex"
                if forms::is_html(self.dom.as_ref().unwrap().document.node(node), "select") =>
            {
                let index = (name == "selectedIndex")
                    .then(|| self.as_number(value.clone()))
                    .transpose()?;
                let text = if index.is_none() {
                    Some(self.as_string(value)?.to_string_lossy())
                } else {
                    None
                };
                let doc = &self.dom.as_ref().unwrap().document;
                self.charge(1 + doc.node_count() / 32)?;
                let doc = &self.dom.as_ref().unwrap().document;
                let options = forms::select_options(doc, node);
                let option = if let Some(index) = index {
                    let index = super::to_u32(index) as i32;
                    usize::try_from(index)
                        .ok()
                        .and_then(|index| options.get(index).copied())
                } else {
                    let text = text.unwrap();
                    options
                        .into_iter()
                        .find(|&option| forms::option_value(doc, option) == text)
                };
                self.update_selection(node, option);
            }
            "defaultValue"
                if forms::is_html(self.dom.as_ref().unwrap().document.node(node), "textarea") =>
            {
                let text = self.as_string(value)?.to_string_lossy();
                self.charge(1 + text.len() / 16)?;
                self.allocate()?;
                self.dom.as_mut().unwrap().document.replace_text(node, text);
            }
            "value"
                if {
                    let entry = self.dom.as_ref().unwrap().document.node(node);
                    forms::input(entry).is_some() || forms::is_html(entry, "button")
                } =>
            {
                let text = self.as_string(value)?.to_string_lossy();
                self.allocate()?;
                if forms::input(self.dom.as_ref().unwrap().document.node(node)) == Some(Input::File)
                {
                    if !text.is_empty() {
                        return Err(Fault::Throw(self.dom_exception(
                            "InvalidStateError".into(),
                            "A file input can only be cleared by script".into(),
                        )?));
                    }
                    let dom = self.dom.as_mut().unwrap();
                    dom.forms.set_value(&dom.document, node, text);
                    self.input_files(node, true)?;
                    return Ok(());
                }
                let dom = self.dom.as_mut().unwrap();
                if matches!(
                    forms::input(dom.document.node(node)),
                    Some(Input::Text | Input::Password | Input::Textarea)
                ) || forms::is_html(dom.document.node(node), "input")
                    && matches!(
                        forms::input_type(dom.document.node(node).attribute("type")),
                        "range" | "color"
                    )
                {
                    let text = normalize_newlines(&text);
                    if dom.forms.value(&dom.document, node) != text {
                        dom.forms.text_ranges.remove(&node);
                        if dom.forms.caret.is_some_and(|(id, _, _)| id == node) {
                            dom.forms.caret = None;
                        }
                    }
                    dom.forms.set_value(&dom.document, node, text);
                } else {
                    dom.document.set_attribute(node, "value".into(), Some(text));
                }
            }
            "checked"
                if forms::is_html(self.dom.as_ref().unwrap().document.node(node), "input") =>
            {
                let checked = value.truthy();
                let dom = self.dom.as_mut().unwrap();
                dom.forms.set_checked(&dom.document, node, checked);
            }
            "open"
                if {
                    let entry = self.dom.as_ref().unwrap().document.node(node);
                    forms::is_html(entry, "details") || forms::is_html(entry, "dialog")
                } =>
            {
                self.allocate()?;
                self.set_dom_attribute(node, "open".into(), value.truthy().then(String::new));
            }
            "innerHTML"
                if element
                    || matches!(
                        self.dom.as_ref().unwrap().document.node(node).kind,
                        NodeKind::Fragment
                    ) =>
            {
                let html = self.as_string(value)?.to_string_lossy();
                self.set_inner_html(node, &html)?;
            }
            "outerHTML" if element => {
                let html = self.as_string(value)?.to_string_lossy();
                self.set_outer_html(node, &html)?;
            }
            "data" | "nodeValue"
                if matches!(
                    self.dom.as_ref().unwrap().document.node(node).kind,
                    NodeKind::Text(_)
                        | NodeKind::Comment(_)
                        | NodeKind::ProcessingInstruction { .. }
                ) =>
            {
                let text = if value == Value::Null {
                    String::new()
                } else {
                    self.as_string(value)?.to_string_lossy()
                };
                self.allocate()?;
                self.dom.as_mut().unwrap().document.replace_text(node, text);
            }
            "nodeValue" => {}
            "innerText"
                if self.dom.as_ref().unwrap().document.node(node).namespace()
                    == Some(Namespace::Html) =>
            {
                let text = if value == Value::Null {
                    String::new()
                } else {
                    self.as_string(value)?.to_string_lossy()
                };
                self.charge(1 + text.len() / 16)?;
                self.allocate()?;
                for _ in text.matches(['\r', '\n']) {
                    self.allocate()?;
                    self.allocate()?;
                }
                self.dom
                    .as_mut()
                    .unwrap()
                    .document
                    .replace_inner_text(node, text);
            }
            "textContent"
                if !matches!(
                    self.dom.as_ref().unwrap().document.node(node).kind,
                    NodeKind::Document | NodeKind::Doctype { .. }
                ) =>
            {
                let text = if value.nullish() {
                    String::new()
                } else {
                    self.as_string(value)?.to_string_lossy()
                };
                self.allocate()?;
                self.dom.as_mut().unwrap().document.replace_text(node, text);
            }
            "dir"
                if matches!(
                    self.dom.as_ref().unwrap().document.node(node).kind,
                    NodeKind::Document
                ) =>
            {
                let text = self.as_string(value)?.to_string_lossy();
                let doc = &self.dom.as_ref().unwrap().document;
                if let Some(root) = doc
                    .document_element(node)
                    .filter(|&id| forms::is_html(doc.node(id), "html"))
                {
                    self.allocate()?;
                    self.set_dom_attribute(root, name, Some(text));
                }
            }
            "dir"
                if element
                    && self.dom.as_ref().unwrap().document.node(node).namespace()
                        == Some(Namespace::Html) =>
            {
                let text = self.as_string(value)?.to_string_lossy();
                self.allocate()?;
                self.set_dom_attribute(node, name, Some(text));
            }
            "id" | "className" if element => {
                let attribute = if name == "id" { "id" } else { "class" };
                let text = self.as_string(value)?.to_string_lossy();
                self.allocate()?;
                self.dom.as_mut().unwrap().document.set_attribute(
                    node,
                    attribute.to_string(),
                    Some(text),
                );
            }
            "parentNode" | "parentElement" | "firstChild" | "lastChild" | "previousSibling"
            | "nextSibling" | "children" | "childNodes" | "ownerDocument" | "isConnected"
            | "nodeName" | "tagName" | "nodeType" => {}
            "documentElement" | "head" | "body" | "doctype" | "readyState" | "textContent"
            | "cookie" | "implementation"
                if matches!(
                    self.dom.as_ref().unwrap().document.node(node).kind,
                    NodeKind::Document
                ) => {}
            _ => {
                let key = super::PropertyKey::from(key);
                if !self.objects[id.0].properties.contains_key(&key) {
                    self.allocate()?;
                }
                self.objects[id.0].properties.insert(key, value);
            }
        }
        Ok(())
    }

    pub(super) fn node_id(&self, value: &Value) -> RuntimeResult<NodeId> {
        if let Value::Object(id) = value
            && let ObjectKind::DomNode(node) = self.objects[id.0].kind
        {
            Ok(node)
        } else {
            Err(Error::new(ErrorKind::Type, "DOM node receiver required").into())
        }
    }

    pub(super) fn document_referrer(&self, receiver: Value) -> RuntimeResult<Value> {
        let node = self.node_id(&receiver)?;
        if !matches!(
            self.dom.as_ref().unwrap().document.node(node).kind,
            NodeKind::Document
        ) {
            return Err(Error::new(ErrorKind::Type, "Document receiver required").into());
        }
        // Hayate's document requests currently omit the Referer header.
        Ok(Value::String("".into()))
    }

    pub(super) fn document_images(&mut self, receiver: Value) -> RuntimeResult<Value> {
        let node = self.node_id(&receiver)?;
        let dom = self.dom.as_ref().unwrap();
        if !matches!(dom.document.node(node).kind, NodeKind::Document) {
            return Err(Error::new(ErrorKind::Type, "Document receiver required").into());
        }
        if let Some(&id) = dom.image_collections.get(&node) {
            return Ok(Value::Object(id));
        }
        let id = self.new_dom_collection(Collection::Images(node))?;
        self.dom
            .as_mut()
            .unwrap()
            .image_collections
            .insert(node, id);
        Ok(Value::Object(id))
    }

    pub(super) fn node_first_child(&mut self, receiver: Value) -> RuntimeResult<Value> {
        let node = self.node_id(&receiver)?;
        let child = self
            .dom
            .as_ref()
            .unwrap()
            .document
            .dom_children(node)
            .first()
            .copied();
        self.dom_value(child)
    }

    pub(super) fn dom_call(
        &mut self,
        method: DomMethod,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let arg = |index| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        if matches!(method, DomMethod::OptionConstructor) {
            return self.construct_option(arguments);
        }
        if matches!(method, DomMethod::LiveCursor) {
            return self.live_cursor_native(arguments);
        }
        if matches!(method, DomMethod::GetTitle | DomMethod::SetTitle) {
            let node = self.node_id(&receiver)?;
            let document = &self.dom.as_ref().unwrap().document;
            if !matches!(document.node(node).kind, NodeKind::Document) {
                return Err(Error::new(ErrorKind::Type, "Document receiver required").into());
            }
            if matches!(method, DomMethod::GetTitle) {
                return Ok(Value::String(document.title(node).as_str().into()));
            }
            let title = self.as_string(arg(0))?.to_string_lossy();
            self.set_document_title(node, title)?;
            return Ok(Value::Undefined);
        }
        if matches!(method, DomMethod::CompareDocumentPosition) {
            return self.compare_document_position(&receiver, &arg(0));
        }
        if matches!(method, DomMethod::IsEqualNode) {
            return self.is_equal_node(&receiver, arguments.first());
        }
        if matches!(
            method,
            DomMethod::LookupPrefix | DomMethod::LookupNamespaceUri | DomMethod::IsDefaultNamespace
        ) {
            return self.lookup_namespace(receiver, method, arguments.first().cloned());
        }
        if matches!(
            method,
            DomMethod::CreateHtmlDocument | DomMethod::HasFeature
        ) {
            if !matches!(receiver, Value::Object(id) if matches!(self.objects[id.0].kind, ObjectKind::DomImplementation(_)))
            {
                return Err(
                    Error::new(ErrorKind::Type, "DOMImplementation receiver required").into(),
                );
            }
            if method == DomMethod::HasFeature {
                return Ok(Value::Boolean(true));
            }
            let title = (arg(0) != Value::Undefined)
                .then(|| self.as_string(arg(0)).map(|title| title.to_string_lossy()))
                .transpose()?;
            return self.create_html_document(title);
        }
        if matches!(
            method,
            DomMethod::CreateDocument | DomMethod::CreateDocumentType
        ) {
            let owner = match receiver {
                Value::Object(id) => match self.objects[id.0].kind {
                    ObjectKind::DomImplementation(owner) => Some(owner),
                    _ => None,
                },
                _ => None,
            }
            .ok_or_else(|| Error::new(ErrorKind::Type, "DOMImplementation receiver required"))?;
            if matches!(method, DomMethod::CreateDocument) {
                return self.create_xml_document(arguments);
            }
            if arguments.len() < 3 {
                return Err(Error::new(
                    ErrorKind::Type,
                    "three document type arguments are required",
                )
                .into());
            }
            let name = self.as_string(arg(0))?.to_string_lossy();
            let public_id = self.as_string(arg(1))?.to_string_lossy();
            let system_id = self.as_string(arg(2))?.to_string_lossy();
            if !valid_doctype_name(&name) {
                let error = self.dom_exception(
                    "InvalidCharacterError".into(),
                    "invalid document type name".into(),
                )?;
                return Err(Fault::Throw(error));
            }
            let created = self.create_dom_node(
                NodeKind::Doctype {
                    name,
                    public_id: (!public_id.is_empty()).then_some(public_id),
                    system_id: (!system_id.is_empty()).then_some(system_id),
                },
                owner,
            )?;
            return self.dom_value(Some(created));
        }
        if matches!(
            method,
            DomMethod::CollectionItem | DomMethod::CollectionNamedItem
        ) {
            let Value::Object(id) = receiver else {
                return Err(Error::new(ErrorKind::Type, "DOM collection receiver required").into());
            };
            if !matches!(self.objects[id.0].kind, ObjectKind::DomCollection(_)) {
                return Err(Error::new(ErrorKind::Type, "DOM collection receiver required").into());
            }
            if id.is_html_dda() {
                return self.all_item(
                    id,
                    arguments.first().cloned(),
                    matches!(method, DomMethod::CollectionNamedItem),
                );
            }
            if arguments.is_empty() {
                return Err(Error::new(ErrorKind::Type, "an index or name is required").into());
            }
            if matches!(method, DomMethod::CollectionItem) {
                let index = super::to_u32(self.as_number(arg(0))?) as usize;
                let (node, _) = self.dom_collection_lookup(id, Some(index))?;
                return self.dom_value(node);
            }
            let name = self.as_string(arg(0))?.to_string_lossy();
            if name.is_empty() {
                return Ok(Value::Null);
            }
            if let ObjectKind::DomCollection(Collection::FormControls(form)) =
                self.objects[id.0].kind
            {
                let v = self.form_named(form, &name)?;
                return Ok(if v == Value::Undefined {
                    Value::Null
                } else {
                    v
                });
            }
            let node = self.collection_names(id)?.get(&name).copied();
            return self.dom_value(node);
        }
        let node = self.node_id(&receiver)?;
        if !method.applies_to(self.dom.as_ref().unwrap().document.node(node)) {
            return Err(Error::new(
                ErrorKind::Type,
                "this DOM method does not apply to the receiver",
            )
            .into());
        }
        match method {
            DomMethod::ShowDialog | DomMethod::ShowDialogModal => {
                let modal = matches!(method, DomMethod::ShowDialogModal);
                self.show_dialog(node, modal)?;
                Ok(Value::Undefined)
            }
            DomMethod::CloseDialog => {
                self.close_dialog(node, arguments.first().cloned())?;
                Ok(Value::Undefined)
            }
            DomMethod::AttachShadow => {
                let options = arg(0);
                let mode = self.read_property(&options, &"mode".into())?;
                let serializable = self
                    .read_property(&options, &"serializable".into())?
                    .truthy();
                let assignment = self.read_property(&options, &"slotAssignment".into())?;
                let manual = if assignment == Value::Undefined {
                    false
                } else {
                    match self.as_string(assignment)?.to_string_lossy().as_str() {
                        "manual" => true,
                        "named" => false,
                        _ => {
                            return Err(Error::new(
                                ErrorKind::Type,
                                "invalid slot assignment mode",
                            )
                            .into());
                        }
                    }
                };
                let open = match mode {
                    Value::String(mode) if super::is_ascii(mode.units(), "open") => true,
                    Value::String(mode) if super::is_ascii(mode.units(), "closed") => false,
                    _ => return Err(Error::new(ErrorKind::Type, "invalid shadow root mode").into()),
                };
                let dom = self.dom.as_ref().unwrap();
                let entry = dom.document.node(node);
                let valid_host = entry.namespace() == Some(Namespace::Html)
                    && entry.name().is_some_and(|tag| {
                        tag.contains('-')
                            || matches!(
                                tag,
                                "article"
                                    | "aside"
                                    | "blockquote"
                                    | "body"
                                    | "div"
                                    | "footer"
                                    | "h1"
                                    | "h2"
                                    | "h3"
                                    | "h4"
                                    | "h5"
                                    | "h6"
                                    | "header"
                                    | "main"
                                    | "nav"
                                    | "p"
                                    | "section"
                                    | "span"
                            )
                    });
                if let Some(shadow) = dom.shadows.get(&node).copied()
                    && shadow.declarative
                    && shadow.open == open
                {
                    self.dom_insert(shadow.root, None, InsertPosition::ReplaceAll)?;
                    self.dom
                        .as_mut()
                        .unwrap()
                        .shadows
                        .get_mut(&node)
                        .unwrap()
                        .declarative = false;
                    return self.dom_value(Some(shadow.root));
                }
                if !valid_host || dom.shadows.contains_key(&node) {
                    return Err(Fault::Throw(self.dom_exception(
                        "NotSupportedError".into(),
                        "this element cannot attach another shadow root".into(),
                    )?));
                }
                let owner = dom.document.owner_document(node).unwrap_or(Document::ROOT);
                let root = self.create_dom_node(NodeKind::Fragment, owner)?;
                let dom = self.dom.as_mut().unwrap();
                dom.shadows.insert(
                    node,
                    ShadowRoot {
                        root,
                        open,
                        serializable,
                        declarative: false,
                    },
                );
                dom.shadow_hosts.insert(root, node);
                dom.document
                    .register_custom_element_shadow_root(node, root, manual);
                self.dom_value(Some(root))
            }
            DomMethod::GetRootNode => {
                let options = arg(0);
                let composed = !options.nullish()
                    && self.read_property(&options, &"composed".into())?.truthy();
                let root = self.dom.as_ref().unwrap().tree_root(node, composed);
                self.dom_value(Some(root))
            }
            DomMethod::OpenDocument
            | DomMethod::CloseDocument
            | DomMethod::Write
            | DomMethod::Writeln => {
                let dom = self.dom.as_ref().unwrap();
                if dom.xml_documents.contains(&node)
                    || (node == Document::ROOT && !dom.document.is_html())
                {
                    return Err(Fault::Throw(self.dom_exception(
                        "InvalidStateError".into(),
                        "document.write is unavailable in XML".into(),
                    )?));
                }
                // The active parser's insertion point belongs only to the
                // top document. Script-created documents keep separate streams.
                let parsing = node == Document::ROOT && dom.write_buffer.is_some();
                if matches!(method, DomMethod::OpenDocument) {
                    if !parsing {
                        self.open_html_stream(node)?;
                    }
                    return Ok(receiver);
                }
                if matches!(method, DomMethod::CloseDocument) {
                    if !parsing {
                        self.close_html_stream(node)?;
                    }
                    return Ok(Value::Undefined);
                }
                let mut text = String::new();
                for value in arguments {
                    let part = self.as_string(value)?.to_string_lossy();
                    let bytes = self
                        .dom
                        .as_ref()
                        .unwrap()
                        .written_bytes
                        .saturating_add(text.len())
                        .saturating_add(part.len());
                    if bytes > self.limits.value_units() {
                        return Err(Error::new(
                            ErrorKind::Limit,
                            "document.write exceeds the byte limit",
                        )
                        .into());
                    }
                    text.push_str(&part);
                }
                if matches!(method, DomMethod::Writeln) {
                    text.push('\n');
                }
                self.charge(1 + text.len() / 8)?;
                let dom = self.dom.as_mut().unwrap();
                dom.written_bytes += text.len();
                if node == Document::ROOT
                    && let Some(buffer) = &mut dom.write_buffer
                {
                    buffer.push_str(&text);
                } else {
                    self.write_html_stream(node, &text)?;
                }
                Ok(Value::Undefined)
            }
            DomMethod::GetElementsByTagName | DomMethod::GetElementsByName => {
                let value = self.as_string(arg(0))?.to_string_lossy();
                let filter = if matches!(method, DomMethod::GetElementsByName) {
                    Collection::Name(node, value)
                } else {
                    Collection::Tag(node, value)
                };
                let collection = self.new_dom_collection(filter)?;
                Ok(Value::Object(collection))
            }
            DomMethod::GetElementsByClassName => {
                if arguments.is_empty() {
                    return Err(Error::new(ErrorKind::Type, "class names are required").into());
                }
                let input = self.as_string(arg(0))?.to_string_lossy();
                let mut names = input
                    .split(dom_space)
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                names.sort_unstable();
                names.dedup();
                let id = self.new_dom_collection(Collection::Class {
                    root: node,
                    names,
                    cache: None,
                })?;
                Ok(Value::Object(id))
            }
            DomMethod::Remove => {
                let document = &mut self.dom.as_mut().unwrap().document;
                if let Some(parent) = document.node(node).parent {
                    document.remove_child(parent, node);
                }
                Ok(Value::Undefined)
            }
            DomMethod::HasChildNodes => Ok(Value::Boolean(
                !self
                    .dom
                    .as_ref()
                    .unwrap()
                    .document
                    .dom_children(node)
                    .is_empty(),
            )),
            DomMethod::IsSameNode => {
                let other = match arg(0) {
                    Value::Object(id) => match self.objects[id.0].kind {
                        ObjectKind::DomNode(other) => Some(other),
                        _ => None,
                    },
                    _ => None,
                };
                Ok(Value::Boolean(other == Some(node)))
            }
            DomMethod::Normalize => {
                self.normalize_node(node);
                Ok(Value::Undefined)
            }
            DomMethod::SplitText => {
                if arguments.is_empty() {
                    return Err(Error::new(ErrorKind::Type, "splitText requires an offset").into());
                }
                self.split_text_node(node, arg(0))
            }
            DomMethod::SubstringData
            | DomMethod::AppendData
            | DomMethod::InsertData
            | DomMethod::DeleteData
            | DomMethod::ReplaceData => {
                let required = match method {
                    DomMethod::AppendData => 1,
                    DomMethod::SubstringData | DomMethod::InsertData | DomMethod::DeleteData => 2,
                    _ => 3,
                };
                if arguments.len() < required {
                    return Err(Error::new(
                        ErrorKind::Type,
                        format!("{} requires {required} arguments", method.name()),
                    )
                    .into());
                }
                let current = match &self.dom.as_ref().unwrap().document.node(node).kind {
                    NodeKind::Text(text)
                    | NodeKind::Comment(text)
                    | NodeKind::ProcessingInstruction { data: text, .. } => text.clone(),
                    _ => String::new(),
                };
                let length = current.encode_utf16().count();
                let characters: Vec<u16> = current.encode_utf16().collect();
                let offset = if matches!(method, DomMethod::AppendData) {
                    0
                } else {
                    self.character_data_offset(arg(0), length)?
                };
                let count = if matches!(method, DomMethod::SubstringData | DomMethod::DeleteData)
                    || (matches!(method, DomMethod::ReplaceData) && !arguments.is_empty())
                {
                    if arg(1) == Value::Undefined {
                        length
                    } else {
                        super::to_u32(self.as_number(arg(1))?) as usize
                    }
                } else {
                    0
                };
                match method {
                    DomMethod::SubstringData => {
                        let end = offset.saturating_add(count).min(length);
                        Ok(Value::String(
                            String::from_utf16_lossy(&characters[offset..end])
                                .as_str()
                                .into(),
                        ))
                    }
                    DomMethod::AppendData => {
                        let data = self.as_string(arg(0))?.to_string_lossy();
                        self.allocate()?;
                        self.dom
                            .as_mut()
                            .unwrap()
                            .document
                            .replace_character_data(node, length, 0, &data);
                        Ok(Value::Undefined)
                    }
                    DomMethod::InsertData => {
                        let data = self.as_string(arg(1))?.to_string_lossy();
                        self.allocate()?;
                        self.dom
                            .as_mut()
                            .unwrap()
                            .document
                            .replace_character_data(node, offset, 0, &data);
                        Ok(Value::Undefined)
                    }
                    DomMethod::DeleteData | DomMethod::ReplaceData => {
                        let data = if matches!(method, DomMethod::ReplaceData) {
                            self.as_string(arg(2))?.to_string_lossy()
                        } else {
                            String::new()
                        };
                        self.allocate()?;
                        self.dom
                            .as_mut()
                            .unwrap()
                            .document
                            .replace_character_data(node, offset, count, &data);
                        Ok(Value::Undefined)
                    }
                    _ => unreachable!(),
                }
            }
            DomMethod::GetElementsByTagNameNs => {
                if arguments.len() < 2 {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "namespace and local name are required",
                    )
                    .into());
                }
                let namespace = self.dom_namespace(arg(0))?.unwrap_or_default();
                let local = self.as_string(arg(1))?.to_string_lossy();
                let namespace = match namespace.as_str() {
                    "*" => None,
                    _ => Some(namespace),
                };
                let collection = self.new_dom_collection(Collection::TagNs {
                    root: node,
                    namespace,
                    local,
                })?;
                Ok(Value::Object(collection))
            }
            DomMethod::CreateDocument
            | DomMethod::CreateDocumentType
            | DomMethod::HasFeature
            | DomMethod::IsDefaultNamespace
            | DomMethod::LookupPrefix
            | DomMethod::LookupNamespaceUri => {
                unreachable!("dispatched before the node is resolved")
            }
            DomMethod::CreateProcessingInstruction => self.create_instruction(node, arguments),
            DomMethod::AdoptNode => {
                let Value::Object(id) = arg(0) else {
                    return Err(Error::new(ErrorKind::Type, "adoptNode requires a node").into());
                };
                let ObjectKind::DomNode(target) = self.objects[id.0].kind else {
                    return Err(Error::new(ErrorKind::Type, "adoptNode requires a node").into());
                };
                if matches!(
                    self.dom.as_ref().unwrap().document.node(target).kind,
                    NodeKind::Document
                ) {
                    let error = self.dom_exception(
                        "NotSupportedError".into(),
                        "the document cannot be adopted".into(),
                    )?;
                    return Err(Fault::Throw(error));
                }
                let document = &mut self.dom.as_mut().unwrap().document;
                if let Some(parent) = document.dom_parent(target) {
                    document.remove_child(parent, target);
                }
                document.set_owner_document(target, node);
                self.dom_value(Some(target))
            }
            DomMethod::GetElementById
            | DomMethod::QuerySelector
            | DomMethod::QuerySelectorAll
            | DomMethod::Matches
            | DomMethod::Closest => {
                if arguments.is_empty() {
                    return Err(Error::new(ErrorKind::Type, "a selector or ID is required").into());
                }
                let value = self.as_string(arg(0))?.to_string_lossy();
                self.charge(1 + self.dom.as_ref().unwrap().document.node_count())?;
                let dom = self.dom.as_ref().unwrap();
                let doc = &dom.document;
                if matches!(method, DomMethod::GetElementById) {
                    let matched = if value.is_empty() {
                        None
                    } else {
                        doc.find_id(node, &value, true)
                    };
                    return self.dom_value(matched);
                }
                let Some(mut selectors) = compile_selectors(&value) else {
                    let error = self.dom_exception(
                        "SyntaxError".into(),
                        format!("'{value}' is not a valid selector").as_str().into(),
                    )?;
                    return Err(Fault::Throw(error));
                };
                if matches!(method, DomMethod::QuerySelector)
                    && !doc.quirks_mode
                    && let [selector] = &selectors[..]
                    && let Some(id) = selector.simple_id()
                {
                    return self.dom_value(doc.find_id(node, id, false));
                }
                for selector in &mut selectors {
                    selector.scope_to(node);
                }
                let matches_element = |id| {
                    selectors
                        .iter()
                        .any(|selector| selector.matches_with_forms(doc, id, Some(&dom.forms)))
                };
                if matches!(method, DomMethod::Matches) {
                    return Ok(Value::Boolean(matches_element(node)));
                }
                if matches!(method, DomMethod::Closest) {
                    let closest = std::iter::successors(Some(node), |&id| doc.dom_parent(id))
                        .find(|&id| matches_element(id));
                    return self.dom_value(closest);
                }
                let mut matches = doc
                    .walk(node)
                    .skip(1)
                    .filter_map(|(id, _)| matches_element(id).then_some(id));
                if matches!(method, DomMethod::QuerySelector) {
                    let first = matches.next();
                    drop(matches);
                    self.dom_value(first)
                } else {
                    let nodes = matches.collect();
                    Ok(Value::Object(
                        self.new_dom_collection(Collection::Static(nodes))?,
                    ))
                }
            }
            DomMethod::CreateAttribute | DomMethod::CreateAttributeNs => {
                self.create_attribute(node, arguments, method == DomMethod::CreateAttributeNs)
            }
            DomMethod::CreateCdataSection => {
                if arguments.is_empty() {
                    return Err(Error::new(ErrorKind::Type, "CDATA data is required").into());
                }
                let data = self.as_string(arg(0))?.to_string_lossy();
                let dom = self.dom.as_ref().unwrap();
                if !(dom.xml_documents.contains(&node)
                    || node == Document::ROOT && !dom.document.is_html())
                {
                    return Err(Fault::Throw(self.dom_exception(
                        "NotSupportedError".into(),
                        "HTML documents do not support CDATA".into(),
                    )?));
                }
                if data.contains("]]>") {
                    return Err(Fault::Throw(self.dom_exception(
                        "InvalidCharacterError".into(),
                        "CDATA contains the closing delimiter".into(),
                    )?));
                }
                let section = self.create_dom_node(NodeKind::Text(data), node)?;
                self.dom.as_mut().unwrap().cdata_sections.insert(section);
                self.dom_value(Some(section))
            }
            DomMethod::CreateElement | DomMethod::CreateElementNs => {
                self.create_element(node, arguments, method == DomMethod::CreateElementNs)
            }
            DomMethod::CreateDocumentFragment => self.create_dom_value(NodeKind::Fragment, node),
            DomMethod::CreateTextNode | DomMethod::CreateComment => {
                if arguments.is_empty() {
                    return Err(Error::new(ErrorKind::Type, "text is required").into());
                }
                let value = self.as_string(arg(0))?.to_string_lossy();
                let kind = if method == DomMethod::CreateTextNode {
                    NodeKind::Text(value)
                } else {
                    NodeKind::Comment(value)
                };
                self.create_dom_value(kind, node)
            }
            DomMethod::CloneNode => {
                let deep = arg(0).truthy();
                let document = &self.dom.as_ref().unwrap().document;
                let count = if deep {
                    let mut pending = vec![node];
                    let mut count = 0;
                    while let Some(id) = pending.pop() {
                        count += 1;
                        pending.extend_from_slice(&document.node(id).children);
                    }
                    count
                } else {
                    1 + usize::from(document.template_content(node).is_some())
                };
                self.charge(count)?;
                for _ in 0..count {
                    self.allocate()?;
                }
                let dom = self.dom.as_mut().unwrap();
                let clone = dom.document.clone_dom(node, deep, &mut dom.forms);
                if dom.xml_documents.contains(&node) {
                    dom.xml_documents.insert(clone);
                }
                if let Some(mime) = dom.document_mimes.get(&node).cloned() {
                    dom.document_mimes.insert(clone, mime);
                }
                if !dom.cdata_sections.is_empty() {
                    for ((source, _), (copy, _)) in
                        dom.document.walk(node).zip(dom.document.walk(clone))
                    {
                        if dom.cdata_sections.contains(&source) {
                            dom.cdata_sections.insert(copy);
                        }
                    }
                }
                self.upgrade_custom_element_subtree(clone, None)?;
                self.dom_value(Some(clone))
            }
            DomMethod::Contains => {
                if arguments.is_empty() {
                    return Err(
                        Error::new(ErrorKind::Type, "contains requires a node or null").into(),
                    );
                }
                let value = arg(0);
                if value.nullish() {
                    return Ok(Value::Boolean(false));
                }
                let child = self.node_id(&value)?;
                let doc = &self.dom.as_ref().unwrap().document;
                Ok(Value::Boolean(
                    std::iter::successors(Some(child), |&id| doc.dom_parent(id))
                        .any(|id| id == node),
                ))
            }
            DomMethod::GetAttribute
            | DomMethod::HasAttribute
            | DomMethod::SetAttribute
            | DomMethod::RemoveAttribute => {
                if arguments.len() < 1 + usize::from(method == DomMethod::SetAttribute) {
                    return Err(Error::new(ErrorKind::Type, "missing attribute argument").into());
                }
                let mut name = self.as_string(arg(0))?.to_string_lossy();
                if self.dom.as_ref().unwrap().html_attribute_names(node) {
                    name.make_ascii_lowercase();
                }
                match method {
                    DomMethod::GetAttribute | DomMethod::HasAttribute => {
                        let value = self
                            .dom
                            .as_ref()
                            .unwrap()
                            .document
                            .node(node)
                            .qualified_attribute(&name)
                            .map(|a| a.value.as_str());
                        if matches!(method, DomMethod::HasAttribute) {
                            Ok(Value::Boolean(value.is_some()))
                        } else {
                            Ok(value.map_or(Value::Null, |value| Value::String(value.into())))
                        }
                    }
                    _ => {
                        let value = if matches!(method, DomMethod::SetAttribute) {
                            let text = self.as_string(arg(1))?.to_string_lossy();
                            if !valid_attribute_name(&name) {
                                return Err(Fault::Throw(self.dom_exception(
                                    "InvalidCharacterError".into(),
                                    "invalid attribute name".into(),
                                )?));
                            }
                            self.allocate()?;
                            Some(text)
                        } else {
                            None
                        };
                        let document = &mut self.dom.as_mut().unwrap().document;
                        if let Some(attribute) = document
                            .node(node)
                            .qualified_attribute(&name)
                            .filter(|a| a.namespace.is_some())
                            .cloned()
                        {
                            if let Some(value) = value {
                                document.set_attribute_ns(node, Attribute { value, ..attribute });
                            } else {
                                document.remove_attribute_ns(
                                    node,
                                    attribute.namespace.as_ref(),
                                    attribute.local_name(),
                                );
                            }
                        } else {
                            self.set_dom_attribute(node, name, value);
                        }
                        Ok(Value::Undefined)
                    }
                }
            }
            DomMethod::GetAttributeNs
            | DomMethod::HasAttributeNs
            | DomMethod::SetAttributeNs
            | DomMethod::RemoveAttributeNs => {
                let minimum = if matches!(method, DomMethod::SetAttributeNs) {
                    3
                } else {
                    2
                };
                if arguments.len() < minimum {
                    return Err(Error::new(
                        ErrorKind::Type,
                        format!("{} requires {minimum} arguments", method.name()),
                    )
                    .into());
                }
                let namespace = if arg(0).nullish() {
                    None
                } else {
                    let uri = self.as_string(arg(0))?.to_string_lossy();
                    (!uri.is_empty()).then(|| AttributeNamespace::from_uri(&uri))
                };
                let name = self.as_string(arg(1))?.to_string_lossy();
                match method {
                    DomMethod::SetAttributeNs => {
                        let value = self.as_string(arg(2))?.to_string_lossy();
                        if let Err(error) = validate_attribute_namespace(namespace.as_ref(), &name)
                        {
                            return Err(Fault::Throw(
                                self.dom_exception(error.into(), name.as_str().into())?,
                            ));
                        }
                        self.allocate()?;
                        if namespace.is_none()
                            && matches!(name.as_str(), "type" | "referrerpolicy" | "crossorigin")
                        {
                            self.set_dom_attribute(node, name, Some(value));
                        } else {
                            let reflected = namespace.is_none();
                            self.dom.as_mut().unwrap().document.set_attribute_ns(
                                node,
                                Attribute {
                                    name: name.clone(),
                                    value,
                                    namespace,
                                },
                            );
                            if reflected {
                                self.content_attribute_changed(node, &name);
                            }
                        }
                        Ok(Value::Undefined)
                    }
                    DomMethod::RemoveAttributeNs => {
                        if namespace.is_none()
                            && matches!(name.as_str(), "type" | "referrerpolicy" | "crossorigin")
                        {
                            self.set_dom_attribute(node, name, None);
                        } else {
                            self.dom.as_mut().unwrap().document.remove_attribute_ns(
                                node,
                                namespace.as_ref(),
                                &name,
                            );
                            if namespace.is_none() {
                                self.content_attribute_changed(node, &name);
                            }
                        }
                        Ok(Value::Undefined)
                    }
                    _ => {
                        let value = self
                            .dom
                            .as_ref()
                            .unwrap()
                            .document
                            .node(node)
                            .attribute_ns(namespace.as_ref(), &name);
                        if matches!(method, DomMethod::HasAttributeNs) {
                            Ok(Value::Boolean(value.is_some()))
                        } else {
                            Ok(value.map_or(Value::Null, |value| Value::String(value.into())))
                        }
                    }
                }
            }
            DomMethod::HasAttributes => {
                let document = &self.dom.as_ref().unwrap().document;
                let NodeKind::Element { attributes, .. } = &document.node(node).kind else {
                    return Ok(Value::Boolean(false));
                };
                Ok(Value::Boolean(!attributes.is_empty()))
            }
            DomMethod::GetClientRects => {
                let rects = self.client_rects(node)?;
                self.rect_list(rects)
            }
            DomMethod::ScrollIntoViewIfNeeded | DomMethod::ScrollIntoView => {
                self.scroll_element_into_view(
                    node,
                    arg(0),
                    method == DomMethod::ScrollIntoViewIfNeeded,
                )?;
                Ok(Value::Undefined)
            }
            DomMethod::CheckVisibility => self.check_visibility(node, arg(0)).map(Value::Boolean),
            DomMethod::GetAttributeNames => {
                let names = {
                    let document = &self.dom.as_ref().unwrap().document;
                    let entry = document.node(node);
                    let NodeKind::Element { attributes, .. } = &entry.kind else {
                        return Ok(Value::Undefined);
                    };
                    attributes
                        .iter()
                        .map(|attribute| attribute.name.clone())
                        .collect::<Vec<_>>()
                };
                self.charge(1 + names.len() / 8)?;
                let array = self.object(ObjectKind::Array(names.len() as u32))?;
                for (index, name) in names.iter().enumerate() {
                    let key = index.to_string().as_str().into();
                    self.objects[array.0]
                        .properties
                        .insert(key, Value::String(name.as_str().into()));
                }
                Ok(Value::Object(array))
            }
            DomMethod::GetAttributeNode | DomMethod::GetAttributeNodeNs => {
                self.get_attribute_node(node, arguments, method == DomMethod::GetAttributeNodeNs)
            }
            DomMethod::SetAttributeNode | DomMethod::SetAttributeNodeNs => {
                let Value::Object(id) = arg(0) else {
                    return Err(Error::new(ErrorKind::Type, "an Attr node is required").into());
                };
                let ObjectKind::DomAttribute(handle) = &self.objects[id.0].kind else {
                    return Err(Error::new(ErrorKind::Type, "an Attr node is required").into());
                };
                if let Some(owner) = handle.owner() {
                    if owner == node {
                        return Ok(Value::Object(id));
                    }
                    return Err(Fault::Throw(self.dom_exception(
                        "InUseAttributeError".into(),
                        "the attribute already belongs to an element".into(),
                    )?));
                }
                let mut attribute = handle.attribute.clone();
                attribute.value = handle.value(&self.dom.as_ref().unwrap().document);
                let state = handle.state.clone();
                let dom = self.dom.as_mut().unwrap();
                let replaced =
                    dom.document
                        .attach_attribute(node, attribute, &state, |doc, attribute| {
                            if attribute.namespace.is_none()
                                && attribute.name == "type"
                                && forms::is_html(doc.node(node), "input")
                            {
                                dom.forms.set_input_type(doc, node, Some(attribute.value));
                            } else {
                                doc.set_attribute_ns(node, attribute);
                            }
                        });
                self.run_custom_element_reactions()?;
                match replaced {
                    Some((attribute, state)) => self.attribute_node(attribute, state),
                    None => Ok(Value::Null),
                }
            }
            DomMethod::RemoveAttributeNode => {
                let attribute = arg(0);
                let Value::Object(id) = attribute else {
                    return Err(Error::new(ErrorKind::Type, "an Attr node is required").into());
                };
                let ObjectKind::DomAttribute(handle) = &self.objects[id.0].kind else {
                    return Err(Error::new(ErrorKind::Type, "an Attr node is required").into());
                };
                if handle.owner() != Some(node) {
                    return Err(Fault::Throw(self.dom_exception(
                        "NotFoundError".into(),
                        "the attribute is not present on the element".into(),
                    )?));
                }
                let key = handle.attribute.clone();
                if key.namespace.is_none()
                    && key.name == "type"
                    && forms::is_html(self.dom.as_ref().unwrap().document.node(node), "input")
                {
                    self.set_dom_attribute(node, key.name, None);
                } else {
                    self.dom.as_mut().unwrap().document.remove_attribute_ns(
                        node,
                        key.namespace.as_ref(),
                        key.local_name(),
                    );
                }
                Ok(attribute)
            }
            DomMethod::ToggleAttribute => {
                if arguments.is_empty() {
                    return Err(Error::new(ErrorKind::Type, "attribute name is required").into());
                }
                let mut name = self.as_string(arg(0))?.to_string_lossy();
                if self.dom.as_ref().unwrap().html_attribute_names(node) {
                    name.make_ascii_lowercase();
                }
                if !valid_attribute_name(&name) {
                    let error = self.dom_exception(
                        "InvalidCharacterError".into(),
                        "invalid attribute name".into(),
                    )?;
                    return Err(Fault::Throw(error));
                }
                let attribute = self
                    .dom
                    .as_ref()
                    .unwrap()
                    .document
                    .node(node)
                    .qualified_attribute(&name);
                let present = attribute.is_some();
                let force = arguments
                    .get(1)
                    .filter(|v| **v != Value::Undefined)
                    .map(Value::truthy);
                let keep = force.unwrap_or(!present);
                if keep != present {
                    let namespaced = attribute.filter(|a| a.namespace.is_some()).cloned();
                    self.allocate()?;
                    if let Some(attr) = namespaced {
                        self.dom.as_mut().unwrap().document.remove_attribute_ns(
                            node,
                            attr.namespace.as_ref(),
                            attr.local_name(),
                        );
                    } else {
                        self.set_dom_attribute(node, name, keep.then(String::new));
                    }
                }
                Ok(Value::Boolean(keep))
            }
            DomMethod::InsertAdjacentHtml => {
                let position = self.as_string(arg(0))?.to_string_lossy();
                let html = self.as_string(arg(1))?.to_string_lossy();
                self.insert_adjacent_html(node, &position, &html)?;
                Ok(Value::Undefined)
            }
            DomMethod::InsertAdjacentText => {
                let position = self.as_string(arg(0))?.to_string_lossy();
                let text = self.as_string(arg(1))?.to_string_lossy();
                self.charge(1 + text.len())?;
                self.insert_adjacent_text(node, &position, text)?;
                Ok(Value::Undefined)
            }
            DomMethod::InsertAdjacentElement => {
                let position = self.as_string(arg(0))?.to_string_lossy();
                let value = arg(1);
                self.insert_adjacent_element(node, &position, &value)
            }
            DomMethod::MoveBefore => {
                if arguments.len() < 2 {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "moveBefore requires a node and a reference node or null",
                    )
                    .into());
                }
                let child = self.node_id(&arg(0))?;
                let reference = arg(1);
                let reference = if reference.nullish() {
                    None
                } else {
                    Some(self.node_id(&reference)?)
                };
                let dom = self.dom.as_ref().unwrap();
                let document = &dom.document;
                if dom.tree_root(node, true) != dom.tree_root(child, true) {
                    return self
                        .dom_tree_result(Err(TreeError::Hierarchy))
                        .map(|()| Value::Undefined);
                }
                if !matches!(
                    document.node(child).kind,
                    NodeKind::Element { .. }
                        | NodeKind::Text(_)
                        | NodeKind::Comment(_)
                        | NodeKind::ProcessingInstruction { .. }
                ) {
                    return self
                        .dom_tree_result(Err(TreeError::Hierarchy))
                        .map(|()| Value::Undefined);
                }
                self.dom_insert(node, Some(child), InsertPosition::Move(reference))?;
                Ok(Value::Undefined)
            }
            DomMethod::AppendChild
            | DomMethod::InsertBefore
            | DomMethod::ReplaceChild
            | DomMethod::RemoveChild => {
                let value = arg(0);
                let child = self.node_id(&value)?;
                if matches!(method, DomMethod::RemoveChild) {
                    let result = if self
                        .dom
                        .as_mut()
                        .unwrap()
                        .document
                        .remove_child(node, child)
                    {
                        Ok(())
                    } else {
                        Err(TreeError::NotFound)
                    };
                    self.dom_tree_result(result)?;
                    return Ok(value);
                }
                let position = match method {
                    DomMethod::InsertBefore => {
                        if arguments.len() < 2 {
                            return Err(Error::new(
                                ErrorKind::Type,
                                "insertBefore requires a reference node or null",
                            )
                            .into());
                        }
                        let reference = arg(1);
                        InsertPosition::Before(if reference.nullish() {
                            None
                        } else {
                            Some(self.node_id(&reference)?)
                        })
                    }
                    DomMethod::ReplaceChild => InsertPosition::Replace(self.node_id(&arg(1))?),
                    _ => InsertPosition::Before(None),
                };
                self.dom_insert(node, Some(child), position)?;
                Ok(if matches!(method, DomMethod::ReplaceChild) {
                    arg(1)
                } else {
                    value
                })
            }
            DomMethod::Append
            | DomMethod::Prepend
            | DomMethod::ReplaceChildren
            | DomMethod::Before
            | DomMethod::After
            | DomMethod::ReplaceWith => {
                self.dom_insert_variadic(method, node, arguments)?;
                Ok(Value::Undefined)
            }
            DomMethod::Node
            | DomMethod::Element
            | DomMethod::HtmlElement
            | DomMethod::Document
            | DomMethod::DocumentFragment
            | DomMethod::CreateHtmlDocument
            | DomMethod::GetTitle
            | DomMethod::SetTitle
            | DomMethod::CollectionItem
            | DomMethod::CollectionNamedItem
            | DomMethod::IsEqualNode
            | DomMethod::CompareDocumentPosition => unreachable!(),
            DomMethod::Click => {
                self.click_element(node)?;
                Ok(Value::Undefined)
            }
            DomMethod::GetBoundingClientRect => {
                let rect = self.client_rect(node)?;
                self.layout_rect_value(rect, false)
            }
            DomMethod::Scroll | DomMethod::ScrollTo | DomMethod::ScrollBy => {
                let current = self.element_scroll_position(node)?;
                let next = self.scroll_arguments(
                    current,
                    !matches!(method, DomMethod::ScrollBy),
                    &arguments,
                )?;
                self.move_element_scroll(node, next)?;
                Ok(Value::Undefined)
            }
            DomMethod::Animate => {
                return self.animation_native(animation::Method::Animate, receiver, arguments);
            }
            DomMethod::GetAnimations => {
                return self.animation_native(
                    animation::Method::GetAnimations,
                    receiver,
                    arguments,
                );
            }
            DomMethod::ElementFromPoint | DomMethod::ElementsFromPoint => {
                if arguments.len() < 2
                    || matches!(
                        self.dom.as_ref().unwrap().document.node(node).kind,
                        NodeKind::Fragment
                    ) && self.shadow_host_of(node).is_none()
                {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "a document or shadow root and two coordinates are required",
                    )
                    .into());
                }
                let x = self.as_number(arg(0))?;
                let y = self.as_number(arg(1))?;
                let all = method == DomMethod::ElementsFromPoint;
                let hits = self.elements_at_point(node, x, y, all)?;
                if !all {
                    return self.dom_value(hits.first().copied());
                }
                let values = hits
                    .into_iter()
                    .map(|id| self.dom_wrapper(id).map(Value::Object))
                    .collect::<RuntimeResult<Vec<_>>>()?;
                self.array_values(values.into_iter())
            }
            DomMethod::CheckValidity | DomMethod::ReportValidity => self
                .validate_control(node, matches!(method, DomMethod::ReportValidity))
                .map(Value::Boolean),
            DomMethod::SetCustomValidity => {
                let message = self.as_string(arg(0))?.to_string_lossy();
                let dom = self.dom.as_mut().unwrap();
                if message.is_empty() {
                    dom.forms.custom_validity.remove(&node);
                } else {
                    dom.forms.custom_validity.insert(node, message);
                }
                dom.forms.revision += 1;
                Ok(Value::Undefined)
            }
            DomMethod::StepUp | DomMethod::StepDown => {
                let count = if arg(0) == Value::Undefined {
                    1
                } else {
                    super::to_u32(self.as_number(arg(0))?) as i32
                };
                let delta = if matches!(method, DomMethod::StepDown) {
                    -f64::from(count)
                } else {
                    f64::from(count)
                };
                let dom = self.dom.as_mut().unwrap();
                let entry = dom.document.node(node);
                let current = dom.forms.value(&dom.document, node);
                match forms::stepped_value(entry, &current, delta) {
                    Err(()) => {
                        return Err(Fault::Throw(self.dom_exception(
                            "InvalidStateError".into(),
                            "Input cannot step".into(),
                        )?));
                    }
                    Ok(None) => {}
                    Ok(Some(next)) => {
                        let kind = forms::input_type(entry.attribute("type"));
                        let text = if matches!(kind, "number" | "range") {
                            Some(super::number_text(next))
                        } else {
                            forms::temporal_string(kind, next)
                        };
                        if let Some(text) = text {
                            dom.forms.set_value(&dom.document, node, text);
                        }
                    }
                }
                Ok(Value::Undefined)
            }
            DomMethod::ResetForm => {
                self.reset_form(node)?;
                Ok(Value::Undefined)
            }
            DomMethod::Submit | DomMethod::RequestSubmit => {
                let doc = &self.dom.as_ref().unwrap().document;
                if !forms::is_html(doc.node(node), "form") {
                    return Err(
                        Error::new(ErrorKind::Type, "HTMLFormElement receiver required").into(),
                    );
                }
                let request = matches!(method, DomMethod::RequestSubmit);
                let value = arg(0);
                let submitter = if request && !value.nullish() {
                    let target = self.node_id(&value)?;
                    if !forms::is_submitter(doc, target)
                        && !forms::is_image_submitter(doc.node(target))
                    {
                        return Err(Error::new(ErrorKind::Type, "Submit button required").into());
                    }
                    if forms::owner(doc, target) != Some(node) {
                        let exception = self.dom_exception(
                            "NotFoundError".into(),
                            "Submit button does not belong to this form".into(),
                        )?;
                        return Err(Fault::Throw(exception));
                    }
                    Some(target)
                } else {
                    None
                };
                if forms::ancestors(doc, node).any(|ancestor| ancestor == Document::ROOT)
                    && (!request || self.request_form_submission(node, submitter)?)
                {
                    self.queue_form_submission(node, submitter)?;
                }
                Ok(Value::Undefined)
            }
            DomMethod::SetSelectionRange => {
                if arguments.len() < 2 {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "setSelectionRange requires two offsets",
                    )
                    .into());
                }
                self.require_text_selection(node)?;
                let start = super::to_u32(self.as_number(arg(0))?) as usize;
                let end = super::to_u32(self.as_number(arg(1))?) as usize;
                let direction = selection_direction(&self.as_string(arg(2))?.to_string_lossy());
                self.dom
                    .as_mut()
                    .unwrap()
                    .set_text_range(node, start, end, direction);
                Ok(Value::Undefined)
            }
            DomMethod::SelectText => {
                let dom = self.dom.as_mut().unwrap();
                if forms::supports_selection(dom.document.node(node)) {
                    dom.set_text_range(node, 0, usize::MAX, "none");
                    self.focus_control(node)?;
                }
                Ok(Value::Undefined)
            }
            DomMethod::Focus => {
                if forms::focusable(&self.dom.as_ref().unwrap().document, node) {
                    self.update_focus(Some(node))?;
                }
                Ok(Value::Undefined)
            }
            DomMethod::Blur => {
                if self.dom.as_ref().unwrap().forms.focus == Some(node) {
                    self.update_focus(None)?;
                }
                Ok(Value::Undefined)
            }
            DomMethod::CreateEvent => {
                if arguments.is_empty() {
                    return Err(
                        Error::new(ErrorKind::Type, "createEvent requires an interface").into(),
                    );
                }
                self.create_legacy_event(arg(0))
            }
            DomMethod::SerializeHtml => {
                let node = self.node_id(&arg(0))?;
                let document = &self.dom.as_ref().unwrap().document;
                Ok(Value::String(
                    serialize_html(document, node, true).as_str().into(),
                ))
            }
            DomMethod::XmlSerializer => {
                Err(Error::new(ErrorKind::Type, "Illegal constructor").into())
            }
            DomMethod::Text
            | DomMethod::Comment
            | DomMethod::LiveCursor
            | DomMethod::OptionConstructor => {
                Err(Error::new(ErrorKind::Type, "Illegal constructor").into())
            }
        }
    }

    pub(super) fn construct_dom(&mut self, method: DomMethod) -> RuntimeResult<Value> {
        if matches!(method, DomMethod::XmlSerializer) {
            let id = self.object(ObjectKind::Ordinary)?;
            if let Some(prototype) = self.xml_serializer_prototype {
                self.objects[id.0].prototype = Some(prototype);
            }
            return Ok(Value::Object(id));
        }
        let kind = match method {
            DomMethod::Document => return self.create_xml_document(vec![Value::Null, Value::Null]),
            DomMethod::DocumentFragment => NodeKind::Fragment,
            _ => return Err(Error::new(ErrorKind::Type, "Illegal constructor").into()),
        };
        self.create_dom_value(kind, Document::ROOT)
    }

    pub(super) fn construct_option(&mut self, arguments: Vec<Value>) -> RuntimeResult<Value> {
        let mut arguments = arguments.into_iter();
        let text = arguments
            .next()
            .filter(|value| *value != Value::Undefined)
            .map(|value| self.as_string(value))
            .transpose()?;
        let value = arguments
            .next()
            .filter(|value| *value != Value::Undefined)
            .map(|value| self.as_string(value))
            .transpose()?;
        let default_selected = arguments.next().is_some_and(|value| value.truthy());
        let selected = arguments.next().is_some_and(|value| value.truthy());
        let mut attributes = Vec::new();
        if let Some(value) = value {
            self.charge(value.units().len())?;
            attributes.push(crate::html::Attribute {
                name: "value".into(),
                value: value.to_string_lossy(),
                namespace: None,
            });
        }
        if default_selected {
            attributes.push(crate::html::Attribute {
                name: "selected".into(),
                value: String::new(),
                namespace: None,
            });
        }
        let node = self.create_dom_node(
            NodeKind::Element {
                name: "option".into(),
                namespace: Namespace::Html,
                attributes,
            },
            Document::ROOT,
        )?;
        if let Some(text) = text.filter(|text| !text.units().is_empty()) {
            self.charge(text.units().len())?;
            let child =
                self.create_dom_node(NodeKind::Text(text.to_string_lossy()), Document::ROOT)?;
            self.dom_insert(node, Some(child), InsertPosition::Before(None))?;
        }
        if selected != default_selected {
            self.dom
                .as_mut()
                .unwrap()
                .document
                .set_option_selected(node, selected, false);
        }
        self.dom_value(Some(node))
    }

    pub(super) fn construct_character_data(
        &mut self,
        method: DomMethod,
        constructor: ObjectId,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let data = match arguments.into_iter().next() {
            None | Some(Value::Undefined) => String::new(),
            Some(value) => {
                let text = self.as_string(value)?;
                self.charge(1 + text.units().len())?;
                text.to_string_lossy()
            }
        };
        let kind = match method {
            DomMethod::Text => NodeKind::Text(data),
            DomMethod::Comment => NodeKind::Comment(data),
            _ => return Err(Error::new(ErrorKind::Type, "Illegal constructor").into()),
        };
        let Value::Object(wrapper) = self.create_dom_value(kind, Document::ROOT)? else {
            unreachable!();
        };
        let prototype = self.read_property(&Value::Object(constructor), &"prototype".into())?;
        if let Value::Object(prototype) = prototype {
            self.objects[wrapper.0].prototype = Some(prototype);
        }
        Ok(Value::Object(wrapper))
    }

    fn show_dialog(&mut self, node: NodeId, modal: bool) -> RuntimeResult<()> {
        let dom = self.dom.as_ref().unwrap();
        let open = dom.document.node(node).attribute("open").is_some();
        let was_modal = dom.forms.modal_dialogs.iter().any(|entry| entry.0 == node);
        if (open && was_modal != modal) || (modal && dom.tree_root(node, true) != Document::ROOT) {
            let error = self.dom_exception(
                "InvalidStateError".into(),
                "the dialog cannot be opened in this mode".into(),
            )?;
            return Err(Fault::Throw(error));
        }
        if open {
            return Ok(());
        }
        let id = self.dom_wrapper(node)?;
        if !self.fire_event(
            id,
            "beforetoggle",
            false,
            None,
            &interactions::toggle_fields(true),
            true,
        ) {
            return Ok(());
        }
        self.queue_toggle(node, true);
        let dom = self.dom.as_mut().unwrap();
        dom.document
            .set_attribute(node, "open".into(), Some(String::new()));
        if modal {
            dom.forms.modal_dialogs.retain(|entry| entry.0 != node);
            dom.forms.modal_dialogs.push((node, dom.forms.focus));
        }
        let focus = dom
            .document
            .walk(node)
            .skip(1)
            .filter(|(id, _)| forms::focusable(&dom.document, *id))
            .min_by_key(|(_, entry)| entry.attribute("autofocus").is_none())
            .map(|(id, _)| id)
            .unwrap_or(node);
        self.update_focus(Some(focus))
    }

    fn close_dialog(&mut self, node: NodeId, return_value: Option<Value>) -> RuntimeResult<()> {
        let dom = self.dom.as_mut().unwrap();
        if dom.document.node(node).attribute("open").is_none() {
            return Ok(());
        }
        let id = self.dom_wrapper(node)?;
        self.fire_event(
            id,
            "beforetoggle",
            false,
            None,
            &interactions::toggle_fields(false),
            true,
        );
        self.queue_toggle(node, false);
        let dom = self.dom.as_mut().unwrap();
        dom.document.set_attribute(node, "open".into(), None);
        let modal = dom
            .forms
            .modal_dialogs
            .iter()
            .position(|entry| entry.0 == node)
            .map(|index| dom.forms.modal_dialogs.remove(index));
        let target = self.dom_wrapper(node)?;
        if let Some(value) = return_value.filter(|value| *value != Value::Undefined) {
            let value = self.as_string(value)?;
            self.set_property(target, "returnValue".into(), Value::String(value))?;
        }
        if let Some((_, focus)) = modal {
            self.update_focus(focus)?;
        }
        let callback = self.object(ObjectKind::Native(Native::DialogCloseEvent(target)))?;
        self.timer_native(
            super::timers::Method::Timeout,
            Value::Undefined,
            vec![Value::Object(callback)],
        )?;
        Ok(())
    }

    fn validate_form_controls(
        &mut self,
        form: NodeId,
        submitter: Option<NodeId>,
    ) -> RuntimeResult<bool> {
        let doc = &self.dom.as_ref().unwrap().document;
        if doc.node(form).attribute("novalidate").is_some()
            || submitter.is_some_and(|id| doc.node(id).attribute("formnovalidate").is_some())
        {
            return Ok(true);
        }
        let controls: Vec<_> = forms::listed_controls(doc, form)
            .filter(|&n| forms::will_validate(doc, n))
            .collect();
        let doc = &mut self.dom.as_mut().unwrap().document;
        for id in controls {
            doc.update_element_state(id, |s| s.submitted = true);
        }
        self.validate_control(form, true)
    }

    fn request_form_submission(
        &mut self,
        form: NodeId,
        submitter: Option<NodeId>,
    ) -> RuntimeResult<bool> {
        if !self
            .dom
            .as_mut()
            .unwrap()
            .firing_form_submission_events
            .insert(form)
        {
            return Ok(false);
        }
        let result = (|| {
            if !self.validate_form_controls(form, submitter)? {
                return Ok(false);
            }
            let wrapper = self.dom_wrapper(form)?;
            let submitter = submitter.map(|id| self.dom_wrapper(id)).transpose()?;
            Ok(self.dispatch_event(wrapper, "submit", true, submitter))
        })();
        self.dom
            .as_mut()
            .unwrap()
            .firing_form_submission_events
            .remove(&form);
        result
    }

    fn queue_form_submission(
        &mut self,
        form: NodeId,
        submitter: Option<NodeId>,
    ) -> RuntimeResult<()> {
        let dom = self.dom.as_mut().unwrap();
        if !forms::ancestors(&dom.document, form).any(|ancestor| ancestor == Document::ROOT) {
            return Ok(());
        }
        if forms::dialog_submission(&dom.document, form, submitter) {
            return self.finish_dialog_submission(form, submitter);
        }
        let encoding = encoding_rs::Encoding::for_label(dom.character_set.as_bytes())
            .unwrap_or(encoding_rs::UTF_8);
        let submission = submission::prepare(
            &dom.document,
            &dom.forms,
            &dom.location,
            encoding,
            form,
            submitter,
        );
        match submission.transpose() {
            Some(Ok(PreparedSubmission::Frame(id, form))) => {
                if let Err(error) = self.windows.queue_submission(id, form) {
                    dom.pending_form_submission = Some(Err(error));
                }
            }
            Some(submission) => {
                dom.navigation = None;
                dom.pending_form_submission = Some(submission);
            }
            None => {}
        }
        Ok(())
    }

    pub(super) fn activate_image_button(
        &mut self,
        node: NodeId,
        point: Option<[f64; 2]>,
    ) -> RuntimeResult<()> {
        let doc = &self.dom.as_ref().unwrap().document;
        if !forms::is_image_submitter(doc.node(node)) || forms::disabled(doc, node) {
            return Ok(());
        }
        let Some(form) = forms::owner(doc, node) else {
            return Ok(());
        };
        let offset = if let Some([x, y]) = point {
            let rect = self.client_rect(node)?;
            let [left, top] = self.cached_node_geometry(node).client_origin;
            [
                (x - rect.x - left).round() as u32,
                (y - rect.y - top).round() as u32,
            ]
        } else {
            [0, 0]
        };
        self.dom
            .as_mut()
            .unwrap()
            .forms
            .image_clicks
            .insert(node, offset);
        if self.request_form_submission(form, Some(node))?
            && forms::dialog_submission(&self.dom.as_ref().unwrap().document, form, Some(node))
        {
            self.finish_dialog_submission(form, Some(node))?;
        }
        Ok(())
    }

    fn activate_dialog_submitter(&mut self, node: NodeId, allowed: bool) -> RuntimeResult<()> {
        let doc = &self.dom.as_ref().unwrap().document;
        if allowed
            && forms::is_submitter(doc, node)
            && let Some(form) = forms::owner(doc, node)
            && forms::dialog_submission(doc, form, Some(node))
        {
            if self.request_form_submission(form, Some(node))? {
                self.finish_dialog_submission(form, Some(node))?;
            }
        }
        Ok(())
    }

    fn finish_dialog_submission(
        &mut self,
        form: NodeId,
        submitter: Option<NodeId>,
    ) -> RuntimeResult<()> {
        let doc = &self.dom.as_ref().unwrap().document;
        let dialog =
            forms::ancestors(doc, form).find(|&node| forms::is_html(doc.node(node), "dialog"));
        if let Some(dialog) = dialog {
            let value = submitter
                .map(|node| Value::String(doc.node(node).attribute("value").unwrap_or("").into()));
            self.close_dialog(dialog, value)?;
        }
        Ok(())
    }

    pub(super) fn create_empty_frame_document(&mut self) -> RuntimeResult<ObjectId> {
        let node = self.build_html_document(None, false)?;
        self.dom_wrapper(node)
    }

    fn create_html_document(&mut self, title: Option<String>) -> RuntimeResult<Value> {
        let node = self.build_html_document(title, true)?;
        self.dom_value(Some(node))
    }

    /// `DOMImplementation.createDocument(namespace, qualifiedName, doctype)`.
    fn create_xml_document(&mut self, arguments: Vec<Value>) -> RuntimeResult<Value> {
        let mut args = arguments.into_iter();
        if args.len() < 2 {
            return Err(
                Error::new(ErrorKind::Type, "namespace and qualified name are required").into(),
            );
        }
        let namespace = self.dom_namespace(args.next().unwrap())?;
        let qualified = match args.next().unwrap() {
            Value::Null => String::new(),
            value => self.as_string(value)?.to_string_lossy(),
        };
        let doctype = match args.next() {
            None | Some(Value::Null | Value::Undefined) => None,
            Some(value) => {
                let id = self.node_id(&value)?;
                if !matches!(
                    self.dom.as_ref().unwrap().document.node(id).kind,
                    NodeKind::Doctype { .. }
                ) {
                    return Err(Error::new(ErrorKind::Type, "expected a DocumentType").into());
                }
                Some(id)
            }
        };
        // Finish validation before detaching the caller's doctype.
        let name = if qualified.is_empty() {
            None
        } else {
            Some(self.element_name(namespace.as_deref(), &qualified)?)
        };
        let kind = Namespace::from_uri(namespace.as_deref().unwrap_or_default());
        let mime = match kind {
            Namespace::Html => "application/xhtml+xml",
            Namespace::Svg => "image/svg+xml",
            _ => "application/xml",
        };
        let document = self.create_dom_node(NodeKind::Document, Document::ROOT)?;
        let dom = self.dom.as_mut().unwrap();
        dom.xml_documents.insert(document);
        dom.document_mimes.insert(document, mime.to_owned());
        if let Some(doctype) = doctype {
            let result =
                dom.document
                    .insert_dom(document, Some(doctype), InsertPosition::Before(None));
            self.dom_tree_result(result)?;
        }
        if let Some((prefix, local)) = name {
            let root = self.create_dom_node(
                NodeKind::Element {
                    namespace: kind,
                    name: local.into(),
                    attributes: Vec::new(),
                },
                document,
            )?;
            let dom = self.dom.as_mut().unwrap();
            dom.document
                .set_node_namespace(root, namespace.as_deref(), prefix);
            let result =
                dom.document
                    .insert_dom(document, Some(root), InsertPosition::Before(None));
            self.dom_tree_result(result)?;
        }
        self.dom_value(Some(document))
    }

    fn set_document_title(&mut self, root: NodeId, title: String) -> RuntimeResult<()> {
        let document = &self.dom.as_ref().unwrap().document;
        let Some(element) = document.document_element(root) else {
            return Ok(());
        };
        let svg = document.node(element).namespace() == Some(Namespace::Svg)
            && document.node(element).name() == Some("svg");
        if !svg && document.node(element).namespace() != Some(Namespace::Html) {
            return Ok(());
        }
        let node = if let Some(node) = document.title_element(root) {
            node
        } else {
            let (parent, before, namespace) = if svg {
                (
                    element,
                    document.dom_children(element).first().copied(),
                    Namespace::Svg,
                )
            } else {
                let Some(head) = document
                    .dom_children(element)
                    .iter()
                    .copied()
                    .find(|&id| forms::is_html(document.node(id), "head"))
                else {
                    return Ok(());
                };
                (head, None, Namespace::Html)
            };
            let node = self.create_dom_node(
                NodeKind::Element {
                    namespace,
                    name: "title".into(),
                    attributes: Vec::new(),
                },
                root,
            )?;
            let result = self.dom.as_mut().unwrap().document.insert_dom(
                parent,
                Some(node),
                InsertPosition::Before(before),
            );
            self.dom_tree_result(result)?;
            node
        };
        self.allocate()?;
        self.dom
            .as_mut()
            .unwrap()
            .document
            .replace_text(node, title);
        Ok(())
    }

    fn build_html_document(
        &mut self,
        title: Option<String>,
        doctype: bool,
    ) -> RuntimeResult<NodeId> {
        let document = self.create_dom_node(NodeKind::Document, Document::ROOT)?;
        let kind = |name: &str| NodeKind::Element {
            namespace: Namespace::Html,
            name: name.to_owned(),
            attributes: Vec::new(),
        };
        let mut children = Vec::new();
        if doctype {
            let doctype = self.create_dom_node(
                NodeKind::Doctype {
                    name: "html".to_owned(),
                    public_id: None,
                    system_id: None,
                },
                document,
            )?;
            children.push((document, doctype));
        }
        let html = self.create_dom_node(kind("html"), document)?;
        let head = self.create_dom_node(kind("head"), document)?;
        let body = self.create_dom_node(kind("body"), document)?;
        children.extend([(document, html), (html, head), (html, body)]);
        if let Some(title) = title {
            let element = self.create_dom_node(kind("title"), document)?;
            children.push((head, element));
            if !title.is_empty() {
                let text = self.create_dom_node(NodeKind::Text(title), document)?;
                children.push((element, text));
            }
        }
        for (parent, child) in children {
            let result = self.dom.as_mut().unwrap().document.insert_dom(
                parent,
                Some(child),
                InsertPosition::Before(None),
            );
            self.dom_tree_result(result)?;
        }
        Ok(document)
    }

    fn create_dom_value(&mut self, kind: NodeKind, owner: NodeId) -> RuntimeResult<Value> {
        let script = matches!(&kind, NodeKind::Element { namespace: Namespace::Html, name, .. } if name == "script");
        let link = matches!(&kind, NodeKind::Element { namespace: Namespace::Html, name, .. } if name == "link");
        let node = self.create_dom_node(kind, owner)?;
        if script {
            self.dom.as_mut().unwrap().inserted_scripts.insert(node);
        }
        if link {
            self.dom
                .as_mut()
                .unwrap()
                .inserted_stylesheets
                .insert(node, None);
        }
        self.dom_value(Some(node))
    }

    pub(super) fn create_dom_node(
        &mut self,
        kind: NodeKind,
        owner: NodeId,
    ) -> RuntimeResult<NodeId> {
        self.allocate()?;
        if matches!(&kind, NodeKind::Element { namespace: Namespace::Html, name, .. } if name == "template")
        {
            self.allocate()?;
        }
        Ok(self
            .dom
            .as_mut()
            .unwrap()
            .document
            .create_dom_node(kind, owner))
    }

    fn dom_tree_result(&mut self, result: Result<(), TreeError>) -> RuntimeResult<()> {
        if self.trace_enabled && result.is_err() {
            eprintln!(
                "KAZE_DOM_TREE_ERROR {:?}",
                self.stack.iter().rev().take(12).collect::<Vec<_>>()
            );
        }
        let (name, message) = match result {
            Ok(()) => return Ok(()),
            Err(TreeError::NotFound) => (
                "NotFoundError",
                "the reference node is not a child of this node",
            ),
            Err(TreeError::Hierarchy) => (
                "HierarchyRequestError",
                "the requested insertion would create an invalid node tree",
            ),
        };
        Err(Fault::Throw(
            self.dom_exception(name.into(), message.into())?,
        ))
    }

    pub(super) fn location_native(
        &mut self,
        method: LocationMethod,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if !matches!(receiver, Value::Object(id) if matches!(self.objects[id.0].kind, ObjectKind::Location))
        {
            return Err(Error::new(ErrorKind::Type, "Location receiver required").into());
        }
        if matches!(method, LocationMethod::ToString) {
            return Ok(Value::String(
                self.dom.as_ref().unwrap().location.as_str().into(),
            ));
        }
        if !matches!(method, LocationMethod::Reload) {
            self.navigate_location(arguments.into_iter().next().unwrap_or(Value::Undefined))?;
        }
        Ok(Value::Undefined)
    }

    /// Whether only the fragment differs, so the change stays in this document.
    pub(super) fn same_document(current: &url::Url, target: &url::Url) -> bool {
        if !matches!(current.scheme(), "http" | "https")
            && !(current.scheme() == "about" && current.path() == "blank")
        {
            return false;
        }
        let mut current = current.clone();
        let mut target = target.clone();
        current.set_fragment(None);
        target.set_fragment(None);
        current == target
    }

    /// Fragment-only changes update the document URL in place and report a
    /// `hashchange` instead of starting a new document navigation.
    pub(super) fn navigate_fragment(&mut self, url: url::Url) -> RuntimeResult<()> {
        let old = self.dom.as_ref().unwrap().location.clone();
        self.set_document_location(&url);
        self.dom
            .as_mut()
            .unwrap()
            .document
            .set_fragment_target(url.fragment());
        self.record_fragment_entry(url.clone());
        self.dispatch_event_with(
            ObjectId::GLOBAL,
            "hashchange",
            false,
            None,
            &[
                ("oldURL", Value::String(old.as_str().into())),
                ("newURL", Value::String(url.as_str().into())),
            ],
        );
        Ok(())
    }

    pub(super) fn navigate_location(&mut self, value: Value) -> RuntimeResult<()> {
        let url = self.as_string(value)?.to_string_lossy();
        self.queue_location_navigation(url);
        Ok(())
    }

    pub(super) fn queue_location_navigation(&mut self, url: String) {
        if !self.fire_event(ObjectId::GLOBAL, "beforeunload", false, None, &[], true) {
            return;
        }
        let dom = self.dom.as_mut().unwrap();
        dom.pending_form_submission = None;
        dom.navigation = Some(url);
    }

    fn set_inner_html(&mut self, node: NodeId, html: &str) -> RuntimeResult<()> {
        self.replace_html(node, html, false)
    }

    fn replace_html(&mut self, node: NodeId, html: &str, sanitize: bool) -> RuntimeResult<()> {
        let (namespace, name, target) = {
            let document = &self.dom.as_ref().unwrap().document;
            let entry = document.node(node);
            (
                entry.namespace().unwrap_or(Namespace::Html),
                entry.name().unwrap_or("div").to_string(),
                document.template_content(node).unwrap_or(node),
            )
        };
        let fragment = parse_fragment(
            html,
            FragmentContext {
                namespace,
                name: &name,
            },
        );
        let owner = self
            .dom
            .as_ref()
            .unwrap()
            .document
            .owner_document(node)
            .unwrap_or(Document::ROOT);
        let mut fragment = fragment;
        if sanitize {
            interactions::sanitize_fragment(&mut fragment);
        }
        let mut imported = Vec::new();
        for child in fragment.node(Document::ROOT).children.clone() {
            imported.push(self.import_node(&fragment, child, owner)?);
        }
        let insertion = self.dom_fragment_for_nodes(owner, &imported)?;
        self.dom_insert(target, insertion, InsertPosition::ReplaceAll)?;
        if target == node {
            self.upgrade_detached_custom_element_fragment(target, owner, &imported)?;
        }
        Ok(())
    }

    fn set_outer_html(&mut self, node: NodeId, html: &str) -> RuntimeResult<()> {
        let (parent, namespace, name) = {
            let document = &self.dom.as_ref().unwrap().document;
            let Some(parent) = document.dom_parent(node) else {
                return Ok(());
            };
            let entry = document.node(node);
            (
                parent,
                entry.namespace().unwrap_or(Namespace::Html),
                entry.name().unwrap_or("div").to_string(),
            )
        };
        let fragment = parse_fragment(
            html,
            FragmentContext {
                namespace,
                name: &name,
            },
        );
        let owner = self
            .dom
            .as_ref()
            .unwrap()
            .document
            .owner_document(node)
            .unwrap_or(Document::ROOT);
        let mut imported = Vec::new();
        for child in fragment.node(Document::ROOT).children.clone() {
            imported.push(self.import_node(&fragment, child, owner)?);
        }
        let insertion = self.dom_fragment_for_nodes(owner, &imported)?;
        self.dom_insert(parent, insertion, InsertPosition::Replace(node))?;
        self.upgrade_detached_custom_element_fragment(parent, owner, &imported)
    }

    fn adjacent_position(
        &self,
        node: NodeId,
        position: &str,
    ) -> RuntimeResult<Option<(NodeId, Option<NodeId>)>> {
        let document = &self.dom.as_ref().unwrap().document;
        let resolved = match position.to_ascii_lowercase().as_str() {
            "beforebegin" => document.dom_parent(node).map(|parent| (parent, Some(node))),
            "afterbegin" => Some((node, document.dom_children(node).first().copied())),
            "beforeend" => Some((node, None)),
            "afterend" => document.dom_parent(node).map(|parent| {
                let children = document.dom_children(parent);
                let index = children
                    .iter()
                    .position(|&id| id == node)
                    .unwrap_or(children.len());
                (parent, children.get(index + 1).copied())
            }),
            _ => {
                return Err(Error::new(ErrorKind::Type, "invalid insertion position").into());
            }
        };
        Ok(resolved)
    }

    fn insert_adjacent_text(
        &mut self,
        node: NodeId,
        position: &str,
        text: String,
    ) -> RuntimeResult<()> {
        let Some((target, reference)) = self.adjacent_position(node, position)? else {
            return Ok(());
        };
        let owner = self
            .dom
            .as_ref()
            .unwrap()
            .document
            .owner_document(node)
            .unwrap_or(Document::ROOT);
        let created = self.create_dom_node(NodeKind::Text(text), owner)?;
        self.dom_insert(target, Some(created), InsertPosition::Before(reference))
    }

    fn insert_adjacent_element(
        &mut self,
        node: NodeId,
        position: &str,
        value: &Value,
    ) -> RuntimeResult<Value> {
        let Value::Object(id) = value else {
            return Ok(Value::Null);
        };
        let inserted = match &self.objects[id.0].kind {
            ObjectKind::DomNode(inserted) => *inserted,
            _ => return Ok(Value::Null),
        };
        let element = matches!(
            self.dom.as_ref().unwrap().document.node(inserted).kind,
            NodeKind::Element { .. }
        );
        if !element {
            return Ok(Value::Null);
        }
        let Some((target, reference)) = self.adjacent_position(node, position)? else {
            return Ok(Value::Null);
        };
        self.dom_insert(target, Some(inserted), InsertPosition::Before(reference))?;
        Ok(Value::Object(*id))
    }

    fn is_element_node(document: &Document, node: NodeId) -> bool {
        matches!(document.node(node).kind, NodeKind::Element { .. })
    }

    fn insert_adjacent_html(
        &mut self,
        node: NodeId,
        position: &str,
        html: &str,
    ) -> RuntimeResult<()> {
        let Some((target, reference)) = self.adjacent_position(node, position)? else {
            return Ok(());
        };
        let (namespace, name) = {
            let document = &self.dom.as_ref().unwrap().document;
            let entry = document.node(node);
            (
                entry.namespace().unwrap_or(Namespace::Html),
                entry.name().unwrap_or("div").to_string(),
            )
        };
        let fragment = parse_fragment(
            html,
            FragmentContext {
                namespace,
                name: &name,
            },
        );
        let owner = self
            .dom
            .as_ref()
            .unwrap()
            .document
            .owner_document(node)
            .unwrap_or(Document::ROOT);
        let mut imported = Vec::new();
        for child in fragment.node(Document::ROOT).children.clone() {
            imported.push(self.import_node(&fragment, child, owner)?);
        }
        let insertion = self.dom_fragment_for_nodes(owner, &imported)?;
        self.dom_insert(target, insertion, InsertPosition::Before(reference))?;
        self.upgrade_detached_custom_element_fragment(target, owner, &imported)
    }

    fn import_node(
        &mut self,
        source: &Document,
        id: NodeId,
        owner: NodeId,
    ) -> RuntimeResult<NodeId> {
        let node = self.create_dom_node(source.node(id).kind.clone(), owner)?;
        let target = self
            .dom
            .as_ref()
            .unwrap()
            .document
            .template_content(node)
            .unwrap_or(node);
        let content = source.template_content(id).unwrap_or(id);
        for &child in source.dom_children(content) {
            let imported = self.import_node(source, child, owner)?;
            self.dom_insert(target, Some(imported), InsertPosition::Before(None))?;
        }
        Ok(node)
    }

    fn dom_fragment_for_nodes(
        &mut self,
        owner: NodeId,
        nodes: &[NodeId],
    ) -> RuntimeResult<Option<NodeId>> {
        match nodes {
            [] => Ok(None),
            [node] => Ok(Some(*node)),
            _ => {
                let fragment = self.create_dom_node(NodeKind::Fragment, owner)?;
                for &node in nodes {
                    self.dom_insert(fragment, Some(node), InsertPosition::Before(None))?;
                }
                Ok(Some(fragment))
            }
        }
    }

    fn dom_insert(
        &mut self,
        parent: NodeId,
        node: Option<NodeId>,
        position: InsertPosition,
    ) -> RuntimeResult<()> {
        let dom = self.dom.as_ref().unwrap();
        let document = &dom.document;
        if let Some(node) = node {
            let includes = |descendant| {
                std::iter::successors(Some(parent), |&id| dom.tree_parent(id, true))
                    .any(|id| id == descendant)
            };
            if dom.shadow_hosts.contains_key(&node)
                || includes(node)
                || matches!(document.node(node).kind, NodeKind::Fragment)
                    && document.dom_children(node).iter().copied().any(includes)
            {
                return self.dom_tree_result(Err(TreeError::Hierarchy));
            }
        }
        // A fragment is emptied by insert_dom. Snapshot candidates first,
        // then run post-connection steps after every sibling is in the tree.
        let scripts = if let Some(root) = node
            && !dom.inserted_scripts.is_empty()
            && dom.tree_root(parent, false) == Document::ROOT
        {
            document
                .walk(root)
                .filter_map(|(id, _)| dom.inserted_scripts.contains(&id).then_some(id))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let moving = node.map_or(0, |id| document.dom_children(id).len());
        self.charge(1 + (document.dom_children(parent).len() + moving) / 8)?;
        let result = self
            .dom
            .as_mut()
            .unwrap()
            .document
            .insert_dom(parent, node, position);
        self.dom_tree_result(result)?;
        for script in scripts {
            self.dom.as_mut().unwrap().schedule_external_script(script);
            self.run_connected_inline_script(script)?;
        }
        Ok(())
    }

    fn run_connected_inline_script(&mut self, script: NodeId) -> RuntimeResult<()> {
        let dom = self.dom.as_mut().unwrap();
        let node = dom.document.node(script);
        // Earlier scripts can remove, move or change a later candidate.
        if !dom.inserted_scripts.contains(&script)
            || dom.tree_root(script, false) != Document::ROOT
            || node.attribute("src").is_some()
            || node.attribute("nomodule").is_some()
            || !classic_javascript(node.attribute("type"))
        {
            return Ok(());
        }
        let source = dom.document.text_content(script);
        if source.is_empty() {
            return Ok(());
        }
        dom.inserted_scripts.remove(&script);
        if !self
            .script_policy
            .allows_inline(&source, node.attribute("nonce"), false)
        {
            return Ok(());
        }
        // Nested scripts share the caller's watchdog and microtask checkpoint.
        let previous = dom.current_script.replace(script);
        let result = self.execute_parsed(&source, || super::parser::parse_once(&source));
        self.dom.as_mut().unwrap().current_script = previous;
        if let Err(error) = self.report_page_result(result, None) {
            if error.kind == ErrorKind::Limit {
                return Err(error.into());
            }
            self.dom.as_mut().unwrap().errors.push(error);
        }
        Ok(())
    }

    fn dom_insert_variadic(
        &mut self,
        method: DomMethod,
        target: NodeId,
        arguments: Vec<Value>,
    ) -> RuntimeResult<()> {
        let sibling = matches!(
            method,
            DomMethod::Before | DomMethod::After | DomMethod::ReplaceWith
        );
        let document = &self.dom.as_ref().unwrap().document;
        let parent = if sibling {
            let Some(parent) = document.dom_parent(target) else {
                return Ok(());
            };
            parent
        } else {
            target
        };
        let owner = document.owner_document(parent).unwrap_or(parent);
        // Determine the reference sibling before conversions or moves can alter the tree.
        let reference = if sibling {
            let moving = arguments
                .iter()
                .filter_map(|value| self.node_id(value).ok())
                .collect::<HashSet<_>>();
            let children = document.dom_children(parent);
            let index = children.iter().position(|&id| id == target).unwrap();
            if matches!(method, DomMethod::Before) {
                children[..index]
                    .iter()
                    .rev()
                    .find(|id| !moving.contains(id))
                    .copied()
            } else {
                children[index + 1..]
                    .iter()
                    .find(|id| !moving.contains(id))
                    .copied()
            }
        } else {
            None
        };
        // Perform all value conversions before moving any node into the temporary fragment.
        let mut nodes = Vec::with_capacity(arguments.len());
        for value in arguments {
            let node = if let Ok(node) = self.node_id(&value) {
                node
            } else {
                let text = self.as_string(value)?.to_string_lossy();
                self.create_dom_node(NodeKind::Text(text), owner)?
            };
            nodes.push(node);
        }
        let node = self.dom_fragment_for_nodes(owner, &nodes)?;
        let document = &self.dom.as_ref().unwrap().document;
        let children = document.dom_children(parent);
        let position = match method {
            DomMethod::Prepend => InsertPosition::Before(children.first().copied()),
            DomMethod::Before => InsertPosition::Before(match reference {
                None => children.first().copied(),
                Some(previous) => children
                    .iter()
                    .position(|&id| id == previous)
                    .and_then(|index| children.get(index + 1))
                    .copied(),
            }),
            DomMethod::ReplaceChildren => InsertPosition::ReplaceAll,
            DomMethod::ReplaceWith if document.dom_parent(target) == Some(parent) => {
                InsertPosition::Replace(target)
            }
            _ => InsertPosition::Before(reference),
        };
        self.dom_insert(parent, node, position)
    }

    fn dispatch_listeners(&mut self, target: ObjectId, name: &str, bubble: bool) -> bool {
        self.dispatch_event(target, name, bubble, None)
    }

    pub(super) fn dispatch_storage(
        &mut self,
        area: ObjectId,
        change: &crate::browser::storage::Change,
    ) -> bool {
        let window = ObjectId::GLOBAL;
        if !self.has_event_subscription(window, "storage") {
            return false;
        }
        let text = |value: &Option<Vec<u16>>| {
            value.as_ref().map_or(Value::Null, |units| {
                Value::String(JsString::from_units(units.clone()))
            })
        };
        self.reset_budget();
        self.dispatch_event_with(
            window,
            "storage",
            false,
            None,
            &[
                ("key", text(&change.key)),
                ("oldValue", text(&change.old_value)),
                ("newValue", text(&change.new_value)),
                ("url", Value::String(change.source.as_ref().into())),
                ("storageArea", Value::Object(area)),
            ],
        );
        true
    }

    fn dispatch_event(
        &mut self,
        target: ObjectId,
        name: &str,
        bubble: bool,
        submitter: Option<ObjectId>,
    ) -> bool {
        self.dispatch_event_with(target, name, bubble, submitter, &[])
    }
}

fn dom_space(ch: char) -> bool {
    matches!(ch, '\u{0009}' | '\u{000A}' | '\u{000C}' | '\u{000D}' | ' ')
}

/// The "normalize newlines" step shared by form controls and the File API.
pub(super) fn normalize_newlines(value: &str) -> String {
    if !value.contains('\r') {
        return value.to_owned();
    }
    let mut output = String::with_capacity(value.len());
    let mut characters = value.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\r' {
            if characters.peek() == Some(&'\n') {
                characters.next();
            }
            output.push('\n');
        } else {
            output.push(character);
        }
    }
    output
}

fn serialize_html(document: &Document, node: NodeId, outer: bool) -> String {
    let mut output = String::new();
    if outer {
        serialize_node(document, node, &mut output, None);
    } else {
        serialize_children(document, node, &mut output, None);
    }
    output
}

fn serialize_children(
    document: &Document,
    node: NodeId,
    output: &mut String,
    roots: Option<&HashMap<NodeId, ShadowRoot>>,
) {
    if let Some(root) = roots.and_then(|roots| roots.get(&node)) {
        output.push_str(if root.open {
            "<template shadowrootmode=\"open\""
        } else {
            "<template shadowrootmode=\"closed\""
        });
        if root.serializable {
            output.push_str(" shadowrootserializable=\"\"");
        }
        output.push('>');
        serialize_children(document, root.root, output, roots);
        output.push_str("</template>");
    }
    let raw = is_raw_text(document, node);
    for child in &document.node(node).children {
        if raw && let NodeKind::Text(text) = &document.node(*child).kind {
            output.push_str(text);
        } else {
            serialize_node(document, *child, output, roots);
        }
    }
}

fn is_raw_text(document: &Document, node: NodeId) -> bool {
    matches!(
        &document.node(node).kind,
        NodeKind::Element {
            namespace: Namespace::Html,
            name,
            ..
        } if matches!(
            name.as_str(),
            "script" | "style" | "xmp" | "iframe" | "noembed" | "noframes" | "plaintext"
        )
    )
}

fn serialize_node(
    document: &Document,
    node: NodeId,
    output: &mut String,
    roots: Option<&HashMap<NodeId, ShadowRoot>>,
) {
    let entry = document.node(node);
    match &entry.kind {
        NodeKind::Element {
            namespace,
            name,
            attributes,
        } => {
            let qualified = document.qualified_name(node, name);
            output.push('<');
            output.push_str(&qualified);
            for attribute in attributes {
                output.push(' ');
                output.push_str(&attribute.name);
                output.push_str("=\"");
                escape_attribute(&attribute.value, output);
                output.push('"');
            }
            output.push('>');
            if *namespace == Namespace::Html && is_void(name) {
                return;
            }
            serialize_children(document, node, output, roots);
            output.push_str("</");
            output.push_str(&qualified);
            output.push('>');
        }
        NodeKind::Text(text) => escape_text(text, output),
        NodeKind::Comment(text) => {
            output.push_str("<!--");
            output.push_str(text);
            output.push_str("-->");
        }
        NodeKind::ProcessingInstruction { target, data } => {
            output.push_str("<?");
            output.push_str(target);
            output.push(' ');
            output.push_str(data);
            output.push_str("?>");
        }
        NodeKind::Doctype { name, .. } => {
            output.push_str("<!DOCTYPE ");
            output.push_str(name);
            output.push('>');
        }
        NodeKind::Document | NodeKind::Fragment => {
            serialize_children(document, node, output, roots)
        }
    }
}

fn is_void(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "source"
            | "track"
            | "wbr"
    )
}

fn escape_text(text: &str, output: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            _ => output.push(ch),
        }
    }
}

fn escape_attribute(text: &str, output: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => output.push_str("&amp;"),
            '"' => output.push_str("&quot;"),
            _ => output.push(ch),
        }
    }
}

pub(super) fn dataset_key_supported(name: &str) -> bool {
    !name
        .as_bytes()
        .windows(2)
        .any(|p| p[0] == b'-' && p[1].is_ascii_lowercase())
}

pub(super) fn dataset_attribute(name: &str) -> String {
    let mut attribute = String::from("data-");
    for ch in name.chars() {
        if ch.is_ascii_uppercase() {
            attribute.push('-');
            attribute.push(ch.to_ascii_lowercase());
        } else {
            attribute.push(ch);
        }
    }
    attribute
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn label_activates_a_non_rendered_checkbox_without_focusing_it() {
        let mut page = ScriptPage::parse(
            "<label for=c id=l>Menu</label><div style='display:none'><input type=checkbox id=c></div>",
            Limits::default(),
        );
        let label = page.document().element_by_id("l").unwrap();
        assert!(page.click(label).unwrap());
        assert_eq!(
            page.evaluate(
                "const c = document.querySelector('#c'); c.checked && document.activeElement !== c"
            )
            .unwrap(),
            Value::Boolean(true)
        );
    }

    #[test]
    fn page_scripts_can_switch_stylesheets_and_select_a_search_field() {
        let mut page = ScriptPage::parse(
            "<link rel=stylesheet id=dark href=dark.css><input type=search value=rust id=q>",
            Limits::default(),
        );
        assert_eq!(
            page.evaluate(
                r#"
            const sheet = document.querySelector('#dark'), q = document.querySelector('#q');
            sheet.disabled = true;
            const disabled = sheet.hasAttribute('disabled');
            sheet.disabled = false;
            q.select();
            disabled && !sheet.hasAttribute('disabled') && document.activeElement === q &&
                q.selectionStart === 0 && q.selectionEnd === 4
        "#
            )
            .unwrap(),
            Value::Boolean(true)
        );
    }

    #[test]
    fn pointer_click_targets_text_owner_and_forwards_only_click_from_label() {
        let mut page = ScriptPage::parse(
            "<label for=c><span id=s>Menu</span></label><input type=checkbox id=c>",
            Limits::default(),
        );
        page.evaluate(r#"
            const log = [];
            const box = document.querySelector('#c');
            for (const type of ['pointerdown','mousedown','pointerup','mouseup','click','input','change']) {
                document.addEventListener(type, e => {
                    log.push(e.target.id + ':' + type + (type === 'input' || type === 'change' ?
                        '' : ':' + e.buttons));
                    if (type === 'click' && (!(e instanceof PointerEvent) ||
                        e.clientX !== 42 || e.clientY !== 17 || !e.isTrusted ||
                        (e.target === box && !box.checked))) log.push('bad click');
                });
            }
        "#).unwrap();
        let span = page.document().element_by_id("s").unwrap();
        let text = page.document().walk(span).last().unwrap().0;
        assert_ne!(text, span);
        assert!(
            page.pointer_click(
                text,
                PointerClick {
                    viewport_point: Some([42., 17.]),
                    ..Default::default()
                }
            )
            .unwrap()
        );
        assert_eq!(page.evaluate("log.join(',')").unwrap(), Value::String(
            "s:pointerdown:1,s:mousedown:1,s:pointerup:0,s:mouseup:0,s:click:0,c:click:0,c:input,c:change".into()));
        assert_eq!(
            page.evaluate("document.activeElement === box && box.checked")
                .unwrap(),
            Value::Boolean(true)
        );
        assert!(page.errors().is_empty(), "{:?}", page.errors());
    }

    #[test]
    fn cancelled_mouse_down_keeps_focus_and_cancelled_click_restores_radio_group() {
        let mut page = ScriptPage::parse(
            "<input id=a type=radio name=g checked><input id=b type=radio name=g>",
            Limits::default(),
        );
        page.evaluate(r#"
            const a = document.querySelector('#a'), b = document.querySelector('#b');
            a.focus();
            let seen = false, changes = 0;
            b.addEventListener('mousedown', e => e.preventDefault());
            b.addEventListener('click', e => { seen = b.checked && !a.checked; e.preventDefault() });
            b.addEventListener('change', () => changes++);
        "#).unwrap();
        let b = page.document().element_by_id("b").unwrap();
        assert!(
            !page
                .pointer_click(
                    b,
                    PointerClick {
                        viewport_point: Some([12., 10.]),
                        ..Default::default()
                    }
                )
                .unwrap()
        );
        assert_eq!(
            page.evaluate(
                "seen && a.checked && !b.checked && !changes && document.activeElement === a"
            )
            .unwrap(),
            Value::Boolean(true)
        );
    }

    #[test]
    fn eager_frame_load_tasks_precede_window_load_and_lazy_frames_do_not_delay_it() {
        struct Loader;
        impl ParserResources for Loader {
            fn manages_frames(&self) -> bool {
                true
            }
            fn styles(&mut self, _: &Document) -> Resources {
                Resources::default()
            }
        }
        let page = |loading: &str| {
            ScriptPage::parse_with_loader(
                &format!(
                    r#"
                <iframe id="child" loading="{loading}" src="child.xml"></iframe>
                <script>
                  const events = [];
                  document.addEventListener("DOMContentLoaded", () => events.push("ready"));
                  document.getElementById("child").addEventListener("load", () => events.push("child"));
                  window.addEventListener("load", () => events.push("parent"));
                </script>
            "#
                ),
                Limits::default(),
                None,
                None,
                Viewport::default(),
                Loader,
            )
        };
        let mut eager = page("eager");
        let node = eager.document().element_by_id("child").unwrap();
        let state = "document.readyState + ':' + events.join()";
        assert_eq!(
            eager.evaluate(state).unwrap(),
            Value::String("interactive:ready".into())
        );
        eager.queue_frame_load(node);
        eager.frames_ready();
        eager.run_inserted_scripts(Loader);
        assert_eq!(
            eager.evaluate(state).unwrap(),
            Value::String("interactive:ready".into())
        );
        assert!(eager.poll_timer());
        assert!(eager.needs_script_resources());
        eager.run_inserted_scripts(Loader);
        eager.run_inserted_scripts(Loader);
        assert_eq!(
            eager.evaluate(state).unwrap(),
            Value::String("complete:ready,child,parent".into())
        );
        assert_eq!(
            page("lazy").evaluate(state).unwrap(),
            Value::String("complete:ready,parent".into())
        );
    }

    #[test]
    fn large_deferred_scripts_keep_execution_order_and_report_the_right_source() {
        struct Loader;
        impl ParserResources for Loader {
            fn styles(&mut self, _: &Document) -> Resources {
                Resources::default()
            }
            fn script(
                &mut self,
                _: &Document,
                src: &str,
                _: &ScriptPolicy,
                _: &ScriptAttributes,
            ) -> Option<(String, url::Url)> {
                let body = match src {
                    "first.js" => {
                        "order.push(document.currentScript.id); Promise.resolve().then(()=>order.push('job'));"
                    }
                    "broken.js" => "let = ;",
                    "last.js" => "order.push(document.currentScript.id);",
                    _ => return None,
                };
                Some((
                    format!("{}{}", " ".repeat(40 * 1024), body),
                    url::Url::parse("https://example.org/").unwrap(),
                ))
            }
        }
        let mut page = ScriptPage::parse_with_loader(
            "<script defer id=first src=first.js></script><script defer src=broken.js></script><script>var order=['inline']</script><script defer id=last src=last.js></script>",
            Limits::default(),
            None,
            None,
            Viewport::default(),
            Loader,
        );
        assert_eq!(page.errors().len(), 1, "{:?}", page.errors());
        let error = &page.errors()[0];
        assert_eq!(error.kind, ErrorKind::Syntax);
        assert!(error.message.contains("broken.js"));
        assert!(error.offset.unwrap() >= 40 * 1024);
        assert_eq!(
            page.evaluate("order.join(',')").unwrap(),
            Value::String("inline,first,job,last".into())
        );
    }

    #[test]
    fn forms_validity_is_live_and_invalid_events_block_native_submission() {
        let mut page = ScriptPage::parse(
            r#"<form id=f><input id=e type=email required><button id=b formnovalidate>Send</button></form>"#,
            Limits::default(),
        );
        assert_eq!(page.evaluate(r#"
            const f = document.getElementById('f'), e = document.getElementById('e');
            const validity = e.validity;
            let invalid = 0, bubbled = 0;
            e.addEventListener('invalid', event => { invalid++; event.preventDefault(); });
            f.addEventListener('invalid', () => { bubbled++; });
            const missing = validity.valueMissing && !e.checkValidity();
            e.value = 'a@example.test';
            const accepted = validity.valid && f.checkValidity();
            e.setCustomValidity('Please choose another address');
            const custom = validity.customError && !e.reportValidity() && e.validationMessage === 'Please choose another address';
            e.setCustomValidity(''); e.value = 'invalid';
            missing && accepted && custom && validity.typeMismatch && invalid === 2 && bubbled === 0 && e.validity === validity;
        "#).unwrap(), Value::Boolean(true));
        let form = page.document().element_by_id("f").unwrap();
        let button = page.document().element_by_id("b").unwrap();
        assert!(!page.validate_form(form, None).unwrap());
        assert!(
            page.take_validation_message().is_none(),
            "preventDefault suppresses the validation UI"
        );
        assert!(page.validate_form(form, Some(button)).unwrap());
        page.evaluate("f.noValidate = true").unwrap();
        assert!(page.validate_form(form, None).unwrap());
        let mut dialog = ScriptPage::parse(
            r#"<dialog open><form method=dialog><input required><button id=close>Close</button></form></dialog>"#,
            Limits::default(),
        );
        assert_eq!(dialog.evaluate(r#"
            const dialog = document.querySelector('dialog'), button = document.querySelector('#close');
            button.click();
            const blocked = dialog.open;
            button.formNoValidate = true;
            button.click();
            blocked && !dialog.open;
        "#).unwrap(), Value::Boolean(true));
    }

    #[test]
    fn forms_multiple_selection_and_form_data_use_current_successful_controls() {
        let mut page = ScriptPage::parse(
            r#"<form id=f><select id=s name=choice multiple><option value=a selected>A<option value=b>B<option value=c disabled selected>C</select><input id=t name=text value=old><input name=hidden disabled value=no></form><input form=f name=outside value=yes>"#,
            Limits::default(),
        );
        assert_eq!(
            page.evaluate(
                r#"
            const s = document.getElementById('s'), f = document.getElementById('f');
            const chosen = s.selectedOptions;
            s.options[0].selected = false; s.options[1].selected = true;
            document.getElementById('t').value = 'edited';
            const data = new FormData(f);
            s.multiple && chosen.length === 2 && chosen[0].value === 'b' &&
                data.getAll('choice').join(',') === 'b' && data.get('text') === 'edited' &&
                data.get('outside') === 'yes' && !data.has('hidden') &&
                Array.from(data.keys()).join(',') === 'choice,text,outside';
        "#
            )
            .unwrap(),
            Value::Boolean(true)
        );
    }

    #[test]
    fn forms_selected_files_expose_live_file_lists_and_safe_fake_paths() {
        let mut page = ScriptPage::parse(
            r#"<form id=f><input id=upload type=file name=upload multiple required></form>"#,
            Limits::default(),
        );
        page.evaluate("const upload = document.getElementById('upload'); const files = upload.files; let events = []; upload.addEventListener('input', () => events.push('input')); upload.addEventListener('change', () => events.push('change'));").unwrap();
        let upload = page.document().element_by_id("upload").unwrap();
        page.select_files(
            upload,
            vec![forms::SelectedFile {
                name: "sample.bin".into(),
                mime: "application/octet-stream".into(),
                modified: 123,
                bytes: vec![0, 255, 42].into(),
            }],
        )
        .unwrap();
        assert_eq!(page.evaluate(r#"
            const data = new FormData(document.getElementById('f'));
            const saved = files[0];
            let blocked = false;
            try { upload.value = '/etc/passwd'; } catch (error) { blocked = error.name === 'InvalidStateError'; }
            files === upload.files && files.length === 1 && saved instanceof File &&
                files.item(0) === saved && files.item(2) === null && Array.from(files)[0] === saved &&
                upload.value === 'C:\\fakepath\\sample.bin' && saved.size === 3 && saved.lastModified === 123 &&
                data.get('upload') instanceof File && data.get('upload').name === 'sample.bin' &&
                upload.validity.valid && blocked && events.join(',') === 'input,change';
        "#).unwrap(), Value::Boolean(true));
        page.collect_garbage();
        assert_eq!(page.evaluate("upload.value = ''; files.length === 0 && upload.validity.valueMissing && saved.size === 3").unwrap(), Value::Boolean(true));
    }

    #[test]
    fn hyperlink_accessors_resolve_relative_addresses() {
        let mut page = ScriptPage::parse(
            "<base href='https://example.test/a/'><a href='b?q=1#top'></a>",
            Limits::default(),
        );
        let result = page
            .evaluate(
                r#"
            const link = document.querySelector('a');
            const old = [link.pathname, link.search, link.hash, link.origin, link.protocol];
            link.pathname = '/updated';
            link.search = '?q=2';
            const area = document.createElement('area');
            area.href = link.href;
            old.join('|') === '/a/b|?q=1|#top|https://example.test|https:' &&
                area.pathname === '/updated' &&
                link.getAttribute('href') === 'https://example.test/updated?q=2#top' &&
                document.createElement('a').pathname === ''
        "#,
            )
            .unwrap();
        assert_eq!(result, Value::Boolean(true));
    }

    #[test]
    fn tree_accessors_and_named_attributes_work_when_copied() {
        let mut page = ScriptPage::parse("<main><div class='x'></div></main>", Limits::default());
        let result = page.evaluate(r#"
            const child = document.querySelector('div'), main = child.parentNode;
            for (const name of ['parentNode','childNodes','lastChild','previousSibling','nextSibling']) {
                Object.defineProperty(Node.prototype,'saved_' + name,Object.getOwnPropertyDescriptor(Node.prototype,name));
            }
            const fragment = document.createDocumentFragment();
            const extended = Object.create(DocumentFragment.prototype);
            extended.appendChild = function(node) {
                return this === node ? this : Node.prototype.appendChild.call(this, node);
            };
            Object.setPrototypeOf(fragment, extended);
            if (fragment.appendChild(fragment) !== fragment) throw new Error('prototype ignored');
            if (![child, main, document, document.createTextNode('x'), fragment]
                .every(node => 'nodeType' in node && typeof node.nodeType === 'number')) {
                throw new Error('DOM node type is missing');
            }
            const attributes = child.attributes;
            const original = attributes.getNamedItem('CLASS');
            child.className = 'y';
            main.saved_lastChild === child && child.saved_parentNode === main &&
                main.saved_childNodes[0] === child && child.saved_previousSibling === null &&
                original === attributes.item(0) && original.value === 'y' &&
                attributes.getNamedItemNS(null,'class') === original && attributes.getNamedItem('absent') === null
        "#).unwrap();
        assert_eq!(result, Value::Boolean(true));
    }

    #[test]
    fn node_first_child_getter_supports_template_prototype_overrides() {
        let mut page = ScriptPage::parse(
            r#"<template id="template"><span>child</span></template>"#,
            Limits::default(),
        );
        assert_eq!(page.evaluate(r#"
            const template = document.getElementById('template');
            const original = Object.getOwnPropertyDescriptor(Node.prototype, 'firstChild');
            const nativeIsCorrect = original.configurable && original.enumerable &&
                original.set === undefined && original.get.call(template) === null &&
                original.get.call(template.content).tagName === 'SPAN';
            let rejectsInvalidReceiver = false;
            try { original.get.call({}); }
            catch (error) { rejectsInvalidReceiver = error.name === 'TypeError'; }
            Object.defineProperty(HTMLTemplateElement.prototype, 'firstChild', {
                configurable: true,
                get() {
                    return this.dataset.reactAriaHidden ? this.content.firstChild : original.get.call(this);
                }
            });
            const initiallyEmpty = template.firstChild === null;
            template.dataset.reactAriaHidden = 'true';
            nativeIsCorrect && rejectsInvalidReceiver && initiallyEmpty &&
                template.firstChild === template.content.firstChild;
        "#).unwrap(), Value::Boolean(true));
    }

    #[test]
    fn browser_input_tasks_do_not_inherit_an_expired_watchdog() {
        let mut page = ScriptPage::parse(
            r#"
            <form id="form"><input id="input"><button id="button" type="button">Go</button></form>
            <script>
            const events = [];
            for (const [id, event] of [['input','input'], ['form','submit'], ['button','click']]) {
                document.getElementById(id).addEventListener(event, () => {
                    let total = 0;
                    for (let i = 0; i < 1000; i++) total += i;
                    events.push(event + ':' + total);
                });
            }
            </script>
        "#,
            Limits {
                wall_clock: Some(Duration::from_secs(1)),
                ..Limits::default()
            },
        );
        let input = page.document().element_by_id("input").unwrap();
        let form = page.document().element_by_id("form").unwrap();
        let button = page.document().element_by_id("button").unwrap();

        page.realm.deadline = Some(Instant::now());
        page.edit_control(input, "value".into()).unwrap();
        page.realm.deadline = Some(Instant::now());
        assert!(page.submit(form, None).unwrap());
        page.realm.deadline = Some(Instant::now());
        assert!(page.click(button).unwrap());

        assert!(page.errors().is_empty(), "{:?}", page.errors());
        assert_eq!(
            page.evaluate("events.join(',')").unwrap(),
            Value::String("input:499500,submit:499500,click:499500".into()),
        );
    }
}
