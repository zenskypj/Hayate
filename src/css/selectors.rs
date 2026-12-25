mod namespaces;
use crate::hash::HashSet;
use namespaces::Filter as NamespaceFilter;
pub(crate) use namespaces::{Namespaces, declaration as namespace_declaration};
use std::sync::Arc;

use super::{
    Component, Token,
    invalidation::{Condition, Dependencies, Reach},
};
use crate::html::{
    AttributeNamespace, Document, Namespace, Node, NodeId, NodeKind,
    forms::{self, FormState, Input},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Specificity(pub u32, pub u32, pub u32);

impl Specificity {
    fn add(self, other: Self) -> Self {
        Self(
            self.0.saturating_add(other.0),
            self.1.saturating_add(other.1),
            self.2.saturating_add(other.2),
        )
    }
}

#[derive(Clone, Debug)]
pub struct Selector {
    boundary_selector: Option<Box<(PseudoElement, Selector)>>,
    compounds: Vec<Vec<Simple>>,
    combinators: Vec<Combinator>,
    pub specificity: Specificity,
    relational: bool,
    pub(super) pseudo: Option<PseudoElement>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PseudoElement {
    Before,
    After,
    Placeholder,
    Marker,
    Backdrop,
    FileSelectorButton,
    FirstLine,
    FirstLetter,
    Slotted,
    Part,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Subject<'a> {
    Id(&'a str),
    Class(&'a str),
    Tag(&'a str),
    Attribute(&'a str),
}

#[derive(Clone, Copy, Debug)]
enum Combinator {
    Descendant,
    Child,
    NextSibling,
    LaterSibling,
}

#[derive(Clone, Debug)]
enum Simple {
    Universal,
    Namespace(NamespaceFilter),
    Tag(String),
    Id(String),
    Class(String),
    ClassPrefix(String),
    Heading(u16),
    Attribute(Attribute),
    Lang(Vec<String>),
    Dir(String),
    Root,
    Target,
    Scope(Option<NodeId>),
    Nesting,
    Parent(Arc<[Selector]>),
    Host,
    /// `:host()`, or `:host-context()` if the flag is set.
    HostLike(Vec<Selector>, bool),
    /// `:defined`. Built-in elements are always defined; undefined custom
    /// elements share the same markup, so this matches them as well.
    Defined,
    Link,
    Visited,
    Hover,
    Empty,
    Checked,
    Indeterminate,
    DefaultControl,
    InRange(bool),
    FocusVisible,
    Open,
    Modal,
    Disabled(bool),
    Required(bool),
    Valid(bool),
    UserValid(bool),
    PopoverOpen,
    Playing(bool),
    Fullscreen,
    State(String),
    Focus,
    FocusWithin,
    ReadWrite(bool),
    PlaceholderShown,
    Active,
    FirstChild,
    LastChild,
    OnlyChild,
    FirstOfType,
    LastOfType,
    OnlyOfType,
    Nth(Nth),
    Any(Vec<Selector>, bool),
    Not(Vec<Selector>),
    Has(Vec<(Combinator, Selector)>),
    HasSlotted(Vec<Selector>),
    InScope(Arc<Scoped>),
}

/// The prelude of `@scope`.
#[derive(Debug, Default)]
pub(super) struct Scoping {
    roots: Vec<Selector>,
    limits: Vec<Selector>,
}

/// A selector inside of `@scope`.
#[derive(Debug)]
struct Scoped {
    scope: Arc<Scoping>,
    selector: Selector,
    specificity: Specificity,
}

#[derive(Clone, Debug)]
struct Nth {
    step: i64,
    offset: i64,
    reverse: bool,
    of_type: bool,
    filter: Option<Vec<Selector>>,
}

#[derive(Clone, Debug)]
struct Attribute {
    namespace: NamespaceFilter,
    name: Box<str>,
    comparison: Option<(AttributeOperator, Box<str>)>,
    ignore_case: Option<bool>,
}

#[derive(Clone, Copy, Debug)]
enum AttributeOperator {
    Equal,
    Includes,
    Dash,
    Prefix,
    Suffix,
    Substring,
}

fn space(value: &Component) -> bool {
    matches!(value, Component::Token(Token::Whitespace))
}

pub(super) fn trim(values: &[Component]) -> &[Component] {
    let start = values
        .iter()
        .position(|value| !space(value))
        .unwrap_or(values.len());
    let end = values
        .iter()
        .rposition(|value| !space(value))
        .map_or(start, |index| index + 1);
    &values[start..end]
}

#[derive(Default, Clone, Copy)]
struct Context<'a> {
    namespaces: Option<&'a Namespaces>,
    strict: bool,
    in_has: bool,
    compound_only: bool,
    part: bool,
    logical: bool,
}

pub fn parse_selector_list(prelude: &[Component]) -> Option<Vec<Selector>> {
    stylesheet_selectors(prelude, None)
}

pub(super) fn stylesheet_selectors(
    prelude: &[Component],
    namespaces: Option<&Namespaces>,
) -> Option<Vec<Selector>> {
    parse_list(
        prelude,
        false,
        0,
        Context {
            namespaces,
            ..Context::default()
        },
    )
}

// A reference to the complete parent list has :is() specificity. Sharing
// the parsed list avoids multiplying it for every occurrence of '&'.
pub(super) fn nested_selectors(
    prelude: &[Component],
    parent: &Arc<[Selector]>,
    namespaces: Option<&Namespaces>,
) -> Option<Vec<Selector>> {
    fn contains_nesting(parts: &[Component]) -> bool {
        parts.iter().any(|part| match part {
            Component::Token(Token::Delim('&')) => true,
            Component::Function { arguments, .. } => contains_nesting(arguments),
            _ => false,
        })
    }
    let filtered;
    let parent = if parent.iter().any(|s| s.pseudo.is_some()) {
        filtered = parent
            .iter()
            .filter(|s| s.pseudo.is_none())
            .cloned()
            .collect::<Arc<[_]>>();
        &filtered
    } else {
        parent
    };
    prelude
        .split(|item| matches!(item, Component::Token(Token::Comma)))
        .map(|item| {
            let item = trim(item);
            let leading = explicit_combinator(item.first()?);
            let mut selector = parse_selector(
                if leading.is_some() {
                    trim(&item[1..])
                } else {
                    item
                },
                0,
                Context {
                    namespaces,
                    ..Context::default()
                },
            )?;
            if leading.is_some() || !contains_nesting(item) {
                selector.compounds.insert(0, vec![Simple::Nesting]);
                selector
                    .combinators
                    .insert(0, leading.unwrap_or(Combinator::Descendant));
            }
            selector.bind_context(None, Some(parent));
            Some(selector)
        })
        .collect()
}

impl Selector {
    pub(crate) fn scope_to(&mut self, node: NodeId) {
        self.bind_context((node != Document::ROOT).then_some(node), None);
    }

    fn bind_context(&mut self, scope: Option<NodeId>, parent: Option<&Arc<[Selector]>>) {
        let mut specificity = Specificity(0, 0, u32::from(self.pseudo.is_some()));
        for simple in self.compounds.iter_mut().flatten() {
            match simple {
                Simple::Scope(root) => *root = scope,
                Simple::Nesting => {
                    *simple = match parent {
                        Some(parent) => Simple::Parent(Arc::clone(parent)),
                        None => Simple::Scope(scope),
                    };
                }
                Simple::Any(list, _)
                | Simple::HasSlotted(list)
                | Simple::Not(list)
                | Simple::HostLike(list, _)
                | Simple::Nth(Nth {
                    filter: Some(list), ..
                }) => {
                    for sub in list {
                        sub.bind_context(scope, parent);
                    }
                }
                Simple::Has(list) => {
                    // :has() cannot itself occur inside a relative selector
                    // of :has(), even through an implicit nesting reference.
                    let allowed = parent.map(|p| {
                        if p.iter().any(|s| s.relational) {
                            p.iter()
                                .filter(|s| !s.relational)
                                .cloned()
                                .collect::<Arc<[_]>>()
                        } else {
                            Arc::clone(p)
                        }
                    });
                    let parent = allowed.as_ref();
                    for (_, sub) in list {
                        sub.bind_context(scope, parent);
                    }
                }
                _ => {}
            }
            specificity = specificity.add(simple.specificity());
        }
        self.specificity = specificity;
        self.relational = self.compounds.iter().flatten().any(Simple::relational);
    }
}

impl Scoping {
    /// Parses `(roots) to (limits)`. `outer` is the scope around this one and
    /// `parent` holds the selectors of a style rule around it.
    pub(super) fn parse(
        prelude: &[Component],
        outer: Option<&Arc<Self>>,
        parent: Option<&Arc<[Selector]>>,
        namespaces: Option<&Namespaces>,
    ) -> Option<Arc<Self>> {
        let parts = prelude
            .iter()
            .filter(|part| !space(part))
            .collect::<Vec<_>>();
        let block = |part: &Component| match part {
            Component::Block { open: '(', values } => Some(values.clone()),
            _ => None,
        };
        let is_to = |part: &Component| matches!(part, Component::Token(Token::Ident(word)) if word.eq_ignore_ascii_case("to"));
        let (roots, limits) = match parts.as_slice() {
            [roots] => (block(roots)?, None),
            [roots, to, limits] if is_to(to) => (block(roots)?, Some(block(limits)?)),
            _ => return None,
        };
        let mut roots = parse_list(
            &roots,
            true,
            0,
            Context {
                namespaces,
                ..Context::default()
            },
        )?;
        for root in &mut roots {
            root.bind_context(None, parent);
        }
        if let Some(outer) = outer {
            roots = roots
                .into_iter()
                .map(|root| outer.contain(root, false))
                .collect();
        }
        let limits = limits.map_or(Some(Vec::new()), |limits| {
            limits
                .split(|part| matches!(part, Component::Token(Token::Comma)))
                .filter(|item| !trim(item).is_empty())
                .map(|item| Some(scope_relative(item, namespaces)?.0))
                .collect()
        })?;
        Some(Arc::new(Self { roots, limits }))
    }

    pub(super) fn selectors(
        self: &Arc<Self>,
        prelude: &[Component],
        namespaces: Option<&Namespaces>,
    ) -> Option<Vec<Selector>> {
        prelude
            .split(|item| matches!(item, Component::Token(Token::Comma)))
            .map(|item| {
                let (selector, implicit) = scope_relative(item, namespaces)?;
                Some(self.contain(selector, implicit))
            })
            .collect()
    }

    fn contain(self: &Arc<Self>, selector: Selector, implicit: bool) -> Selector {
        if selector.boundary_selector.is_some() {
            return selector;
        }
        let mut specificity = selector.specificity;
        if implicit {
            // Only an explicit `:scope` counts.
            specificity.1 -= 1;
        }
        Selector {
            pseudo: selector.pseudo,
            boundary_selector: None,
            combinators: Vec::new(),
            relational: selector.relational
                || self
                    .roots
                    .iter()
                    .chain(&self.limits)
                    .any(|part| part.relational),
            specificity,
            compounds: vec![vec![Simple::InScope(Arc::new(Scoped {
                scope: Arc::clone(self),
                specificity: Specificity(
                    specificity.0,
                    specificity.1,
                    specificity.2 - u32::from(selector.pseudo.is_some()),
                ),
                selector: Selector {
                    pseudo: None,
                    ..selector
                },
            }))]],
        }
    }

    /// Scoping roots around an element, the closest first, with their distance.
    fn around<'a>(
        &'a self,
        document: &'a Document,
        node: NodeId,
        forms: Option<&'a FormState>,
    ) -> impl Iterator<Item = (u32, NodeId)> + 'a {
        let mut path = Vec::new();
        std::iter::once(node)
            .chain(ancestors(document, node))
            .take_while(|&id| document.node(id).name().is_some())
            .enumerate()
            .filter_map(move |(distance, root)| {
                let matched = self
                    .roots
                    .iter()
                    .any(|selector| selector.matches_with_forms(document, root, forms));
                let open = matched
                    && !self.limits.iter().any(|limit| {
                        let mut limit = limit.clone();
                        limit.scope_to(root);
                        path.iter()
                            .any(|&id| limit.matches_with_forms(document, id, forms))
                    });
                path.push(root);
                open.then_some((distance as u32, root))
            })
    }
}

/// Selectors inside of a scope select descendants of its root, unless they
/// mention it. The flag tells whether this added the root.
fn scope_relative(item: &[Component], namespaces: Option<&Namespaces>) -> Option<(Selector, bool)> {
    fn mentions(selector: &Selector) -> bool {
        selector
            .compounds
            .iter()
            .flatten()
            .any(|simple| match simple {
                Simple::Scope(_) | Simple::Nesting => true,
                Simple::Any(list, _)
                | Simple::HasSlotted(list)
                | Simple::Not(list)
                | Simple::Nth(Nth {
                    filter: Some(list), ..
                }) => list.iter().any(mentions),
                Simple::Has(list) => list.iter().any(|(_, selector)| mentions(selector)),
                _ => false,
            })
    }
    let item = trim(item);
    let leading = explicit_combinator(item.first()?);
    let source = if leading.is_some() {
        trim(&item[1..])
    } else {
        item
    };
    let mut selector = parse_selector(
        source,
        0,
        Context {
            namespaces,
            ..Context::default()
        },
    )?;
    let implicit =
        selector.boundary_selector.is_none() && (leading.is_some() || !mentions(&selector));
    if implicit {
        selector.compounds.insert(0, vec![Simple::Scope(None)]);
        selector
            .combinators
            .insert(0, leading.unwrap_or(Combinator::Descendant));
        selector.specificity = selector.specificity.add(Specificity(0, 1, 0));
    }
    Some((selector, implicit))
}

impl Scoped {
    fn distance(
        &self,
        document: &Document,
        node: NodeId,
        forms: Option<&FormState>,
    ) -> Option<u32> {
        self.scope
            .around(document, node, forms)
            .find(|&(_, root)| {
                let mut selector = self.selector.clone();
                selector.scope_to(root);
                selector.matches_with_forms(document, node, forms)
            })
            .map(|(distance, _)| distance)
    }
}

pub(super) fn supports_selector(prelude: &[Component]) -> bool {
    parse_selector(
        trim(prelude),
        0,
        Context {
            strict: true,
            ..Context::default()
        },
    )
    .is_some()
}

fn parse_list(
    prelude: &[Component],
    forgiving: bool,
    depth: u8,
    ctx: Context<'_>,
) -> Option<Vec<Selector>> {
    if depth > 32 {
        return None;
    }
    let mut selectors = Vec::new();
    for item in prelude.split(|value| matches!(value, Component::Token(Token::Comma))) {
        if let Some(selector) = parse_selector(trim(item), depth, ctx) {
            selectors.push(selector);
        } else if !forgiving {
            return None;
        }
    }
    Some(selectors)
}

fn parse_selector(source: &[Component], depth: u8, ctx: Context<'_>) -> Option<Selector> {
    let mut pseudo = None;
    let mut subject = Vec::new();
    let mut source = source;
    if let [prefix @ .., Component::Token(Token::Colon), last] = source {
        pseudo = match last {
            Component::Token(Token::Ident(name)) => match name.to_ascii_lowercase().as_str() {
                "first-line" => Some(PseudoElement::FirstLine),
                "first-letter" => Some(PseudoElement::FirstLetter),
                "before" => Some(PseudoElement::Before),
                "after" => Some(PseudoElement::After),
                "marker" | "-webkit-details-marker"
                    if matches!(prefix.last(), Some(Component::Token(Token::Colon))) =>
                {
                    Some(PseudoElement::Marker)
                }
                "placeholder" if matches!(prefix.last(), Some(Component::Token(Token::Colon))) => {
                    Some(PseudoElement::Placeholder)
                }
                "backdrop" if matches!(prefix.last(), Some(Component::Token(Token::Colon))) => {
                    Some(PseudoElement::Backdrop)
                }
                "file-selector-button" | "-webkit-file-upload-button"
                    if matches!(prefix.last(), Some(Component::Token(Token::Colon))) =>
                {
                    Some(PseudoElement::FileSelectorButton)
                }
                _ => None,
            },
            _ => None,
        };
        if pseudo.is_some() {
            if depth != 0 {
                return None;
            }
            source = match prefix {
                [prefix @ .., Component::Token(Token::Colon)] => prefix,
                prefix => prefix,
            };
            if source
                .last()
                .is_none_or(|last| space(last) || explicit_combinator(last).is_some())
            {
                subject.extend_from_slice(source);
                subject.push(Component::Token(Token::Delim('*')));
                source = &subject;
            }
        }
    }
    if depth == 0
        && let Some(i) = source.windows(3).position(|window| {
            matches!(window, [
        Component::Token(Token::Colon), Component::Token(Token::Colon),
        Component::Function { name, .. }
    ] if name.eq_ignore_ascii_case("part") || name.eq_ignore_ascii_case("slotted"))
        })
    {
        return shadow_selector(&source[..i], &source[i + 2], &source[i + 3..], pseudo, ctx);
    }
    let mut compounds = Vec::new();
    let mut combinators = Vec::new();
    let mut specificity = Specificity(0, 0, u32::from(pseudo.is_some()));
    loop {
        let (compound, remaining) = parse_compound(source, depth, ctx)?;
        for simple in &compound {
            specificity = specificity.add(simple.specificity());
        }
        compounds.push(compound);
        let next = trim(remaining);
        if next.is_empty() {
            break;
        }
        if ctx.compound_only {
            return None;
        }
        let explicit = explicit_combinator(&next[0]);
        if let Some(combinator) = explicit {
            combinators.push(combinator);
            source = trim(&next[1..]);
        } else if next.len() != remaining.len() {
            combinators.push(Combinator::Descendant);
            source = next;
        } else {
            return None;
        }
    }
    Some(Selector {
        boundary_selector: None,
        relational: compounds.iter().flatten().any(Simple::relational),
        compounds,
        combinators,
        specificity,
        pseudo,
    })
}

// Match the host/slot and the exposed element in separate tree scopes.
// A trailing pseudo-element (e.g. ::part(icon)::before) is the actual
// style target and must not turn the rule into a style for the element.
fn shadow_selector(
    prefix: &[Component],
    function: &Component,
    tail: &[Component],
    target: Option<PseudoElement>,
    ctx: Context<'_>,
) -> Option<Selector> {
    let Component::Function { name, arguments } = function else {
        return None;
    };
    let mut implicit;
    let prefix = if prefix
        .last()
        .is_none_or(|c| space(c) || explicit_combinator(c).is_some())
    {
        implicit = prefix.to_vec();
        implicit.push(Component::Token(Token::Delim('*')));
        &implicit
    } else {
        prefix
    };
    let boundary = parse_selector(prefix, 1, ctx)?;
    let mut specificity =
        boundary
            .specificity
            .add(Specificity(0, 0, 1 + u32::from(target.is_some())));
    let mut compound = Vec::new();
    let kind = if name.eq_ignore_ascii_case("part") {
        for arg in trim(arguments).iter().filter(|c| !space(c)) {
            let Component::Token(Token::Ident(part)) = arg else {
                return None;
            };
            compound.push(Simple::Attribute(Attribute {
                name: "part".into(),
                namespace: NamespaceFilter::None,
                comparison: Some((AttributeOperator::Includes, part.as_str().into())),
                ignore_case: Some(false),
            }));
        }
        if compound.is_empty() {
            return None;
        }
        if !tail.is_empty() {
            let (states, rest) = parse_compound(
                tail,
                1,
                Context {
                    part: true,
                    compound_only: true,
                    ..ctx
                },
            )?;
            if !rest.is_empty() {
                return None;
            }
            for simple in states {
                specificity = specificity.add(simple.specificity());
                compound.push(simple);
            }
        }
        PseudoElement::Part
    } else {
        if matches!(
            target,
            Some(PseudoElement::FirstLine | PseudoElement::FirstLetter | PseudoElement::Backdrop)
        ) {
            return None;
        }
        let (filter, rest) = parse_compound(
            trim(arguments),
            1,
            Context {
                compound_only: true,
                ..ctx
            },
        )?;
        if !rest.is_empty() {
            return None;
        }
        for simple in filter {
            specificity = specificity.add(simple.specificity());
            compound.push(simple);
        }
        // No pseudo-class applies to ::slotted() itself. A forgiving
        // logical selector is still valid, with no matching arguments.
        for pair in tail.chunks(2) {
            if ctx.strict
                || !matches!(pair, [Component::Token(Token::Colon), Component::Function { name, .. }] if name.eq_ignore_ascii_case("is") || name.eq_ignore_ascii_case("where"))
            {
                return None;
            }
            compound.push(Simple::Any(Vec::new(), true));
        }
        PseudoElement::Slotted
    };
    Some(Selector {
        specificity,
        relational: true,
        boundary_selector: Some(Box::new((kind, boundary))),
        pseudo: Some(target.unwrap_or(kind)),
        compounds: vec![compound],
        combinators: Vec::new(),
    })
}

fn explicit_combinator(token: &Component) -> Option<Combinator> {
    match token {
        Component::Token(Token::Delim('>')) => Some(Combinator::Child),
        Component::Token(Token::Delim('+')) => Some(Combinator::NextSibling),
        Component::Token(Token::Delim('~')) => Some(Combinator::LaterSibling),
        _ => None,
    }
}

fn relative_selectors(
    arguments: &[Component],
    depth: u8,
    ctx: Context<'_>,
) -> Option<Vec<(Combinator, Selector)>> {
    if depth > 32 {
        return None;
    }
    let ctx = Context {
        in_has: true,
        compound_only: false,
        ..ctx
    };
    arguments
        .split(|value| matches!(value, Component::Token(Token::Comma)))
        .map(|item| {
            let item = trim(item);
            let (leading, source) = match explicit_combinator(item.first()?) {
                Some(leading) => (leading, trim(&item[1..])),
                None => (Combinator::Descendant, item),
            };
            Some((leading, parse_selector(source, depth, ctx)?))
        })
        .collect()
}

fn parse_compound<'a>(
    mut source: &'a [Component],
    depth: u8,
    ctx: Context<'_>,
) -> Option<(Vec<Simple>, &'a [Component])> {
    let mut compound = Vec::new();
    let (namespace, rest) = match source {
        [
            Component::Token(Token::Delim('*')),
            Component::Token(Token::Delim('|')),
            rest @ ..,
        ] => (Some(NamespaceFilter::Any), rest),
        [
            Component::Token(Token::Ident(prefix)),
            Component::Token(Token::Delim('|')),
            rest @ ..,
        ] => (Some(ctx.namespaces?.resolve(prefix)?), rest),
        [Component::Token(Token::Delim('|')), rest @ ..] => (Some(NamespaceFilter::None), rest),
        _ => (None, source),
    };
    let tag = match rest.first()? {
        Component::Token(Token::Ident(tag)) => Some(Simple::Tag(tag.clone())),
        Component::Token(Token::Delim('*')) => Some(Simple::Universal),
        _ if namespace.is_some() => return None,
        _ => None,
    };
    if let Some(tag) = tag {
        compound.push(tag);
        source = &rest[1..];
    }
    while let Some((first, tail)) = source.split_first() {
        let (simple, consumed) = match first {
            Component::Token(Token::Delim('&')) => (Simple::Nesting, 1),
            Component::Token(Token::Hash { value, id: true }) => (Simple::Id(value.clone()), 1),
            Component::Token(Token::Delim('.')) => {
                let Component::Token(Token::Ident(name)) = tail.first()? else {
                    return None;
                };
                if name.ends_with('-')
                    && matches!(tail.get(1), Some(Component::Token(Token::Delim('*'))))
                {
                    (Simple::ClassPrefix(name.clone()), 3)
                } else {
                    (Simple::Class(name.clone()), 2)
                }
            }
            Component::Block { open: '[', values } => (
                Simple::Attribute(parse_attribute(values, ctx.namespaces)?),
                1,
            ),
            Component::Token(Token::Colon) => (parse_pseudo(tail.first()?, depth, ctx)?, 2),
            _ => break,
        };
        compound.push(simple);
        source = &source[consumed..];
    }
    if compound.is_empty() {
        return None;
    }
    if ctx.part {
        if !compound.iter().all(Simple::allowed_after_part) {
            return None;
        }
        return Some((compound, source));
    }
    let explicit = matches!(compound.first(), Some(Simple::Tag(_) | Simple::Universal));
    if let Some(ns) = namespace.or_else(|| {
        // An implicit universal selector in the subject of :is() or :not()
        // is not restricted by the default namespace.
        if !explicit && ctx.logical && trim(source).is_empty() {
            return None;
        }
        ctx.namespaces?.resolve("")
    }) && !matches!(ns, NamespaceFilter::Any)
    {
        compound.push(Simple::Namespace(ns));
    }
    Some((compound, source))
}

fn parse_pseudo(value: &Component, depth: u8, ctx: Context<'_>) -> Option<Simple> {
    match value {
        Component::Token(Token::Ident(name)) => match name.to_ascii_lowercase().as_str() {
            "has-slotted" => Some(Simple::HasSlotted(Vec::new())),
            "heading" => Some(Simple::Heading(ALL_HEADINGS)),
            "root" => Some(Simple::Root),
            "target" => Some(Simple::Target),
            "scope" => Some(Simple::Scope(None)),
            "host" => Some(Simple::Host),
            "defined" => Some(Simple::Defined),
            "link" | "any-link" => Some(Simple::Link),
            "visited" => Some(Simple::Visited),
            "hover" => Some(Simple::Hover),
            "empty" => Some(Simple::Empty),
            "checked" => Some(Simple::Checked),
            "indeterminate" => Some(Simple::Indeterminate),
            "default" => Some(Simple::DefaultControl),
            "in-range" => Some(Simple::InRange(true)),
            "out-of-range" => Some(Simple::InRange(false)),
            "focus-visible" => Some(Simple::FocusVisible),
            "open" => Some(Simple::Open),
            "playing" => Some(Simple::Playing(true)),
            "paused" => Some(Simple::Playing(false)),
            "popover-open" => Some(Simple::PopoverOpen),
            "fullscreen" => Some(Simple::Fullscreen),
            "modal" => Some(Simple::Modal),
            "disabled" => Some(Simple::Disabled(true)),
            "enabled" => Some(Simple::Disabled(false)),
            "required" => Some(Simple::Required(true)),
            "optional" => Some(Simple::Required(false)),
            "user-valid" => Some(Simple::UserValid(true)),
            "user-invalid" => Some(Simple::UserValid(false)),
            "valid" => Some(Simple::Valid(true)),
            "invalid" => Some(Simple::Valid(false)),
            "focus" => Some(Simple::Focus),
            "focus-within" => Some(Simple::FocusWithin),
            "read-write" => Some(Simple::ReadWrite(true)),
            "read-only" => Some(Simple::ReadWrite(false)),
            "placeholder-shown" => Some(Simple::PlaceholderShown),
            "active" => Some(Simple::Active),
            "first-child" => Some(Simple::FirstChild),
            "last-child" => Some(Simple::LastChild),
            "only-child" => Some(Simple::OnlyChild),
            "first-of-type" => Some(Simple::FirstOfType),
            "last-of-type" => Some(Simple::LastOfType),
            "only-of-type" => Some(Simple::OnlyOfType),
            _ => None,
        },
        Component::Function { name, arguments } => match name.to_ascii_lowercase().as_str() {
            "heading" => {
                let mut levels = 0;
                for arg in arguments.split(|item| matches!(item, Component::Token(Token::Comma))) {
                    let [Component::Token(Token::Number(level))] = trim(arg) else {
                        return None;
                    };
                    if !level.integer {
                        return None;
                    }
                    if (1.0..=9.0).contains(&level.value) {
                        levels |= 1 << level.value as u32;
                    }
                }
                Some(Simple::Heading(levels))
            }
            "state" => match trim(arguments) {
                [Component::Token(Token::Ident(name))] => Some(Simple::State(name.clone())),
                _ => None,
            },
            "dir" => match trim(arguments) {
                [Component::Token(Token::Ident(value))] => {
                    Some(Simple::Dir(value.to_ascii_lowercase()))
                }
                _ => None,
            },
            "lang" => arguments
                .split(|value| matches!(value, Component::Token(Token::Comma)))
                .map(|range| match trim(range) {
                    [Component::Token(Token::Ident(value) | Token::String(value))] => {
                        Some(value.clone())
                    }
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()
                .map(Simple::Lang),
            "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
                let name = name.to_ascii_lowercase();
                let of_type = name.ends_with("-of-type");
                let reverse = name.starts_with("nth-last-");
                let (formula, filter) = match arguments.iter().position(|value| {
                    matches!(value, Component::Token(Token::Ident(word)) if word.eq_ignore_ascii_case("of"))
                }) {
                    Some(index) if !of_type => (
                        &arguments[..index],
                        Some(parse_list(&arguments[index + 1..], false, depth + 1, ctx)?),
                    ),
                    Some(_) => return None,
                    None => (arguments.as_slice(), None),
                };
                let (step, offset) = parse_nth_formula(formula)?;
                Some(Simple::Nth(Nth {
                    step,
                    offset,
                    reverse,
                    of_type,
                    filter,
                }))
            }
            "host" | "host-context" => {
                let list = parse_list(
                    arguments,
                    false,
                    depth + 1,
                    Context {
                        compound_only: true,
                        ..ctx
                    },
                )?;
                let [selector] = list.as_slice() else {
                    return None;
                };
                (selector.compounds.len() == 1 && selector.pseudo.is_none()).then(|| {
                    Simple::HostLike(list.clone(), name.eq_ignore_ascii_case("host-context"))
                })
            }
            "is" | "where" => Some(Simple::Any(
                parse_list(
                    arguments,
                    !ctx.strict,
                    depth + 1,
                    Context {
                        logical: true,
                        ..ctx
                    },
                )?,
                name.eq_ignore_ascii_case("where"),
            )),
            "not" => Some(Simple::Not(parse_list(
                arguments,
                false,
                depth + 1,
                Context {
                    logical: true,
                    ..ctx
                },
            )?)),
            "has-slotted" => {
                let filters = parse_list(arguments, false, depth + 1, ctx)?;
                if filters.iter().any(|selector| {
                    selector.combinators.iter().any(|combinator| {
                        matches!(combinator, Combinator::Child | Combinator::Descendant)
                    })
                }) {
                    return None;
                }
                Some(Simple::HasSlotted(filters))
            }
            "has" if !ctx.in_has => {
                Some(Simple::Has(relative_selectors(arguments, depth + 1, ctx)?))
            }
            _ => None,
        },
        _ => None,
    }
}

pub(super) fn parse_nth_formula(values: &[Component]) -> Option<(i64, i64)> {
    let (first, rest) = trim(values).split_first()?;
    // CSS integer coefficients are clamped after applying a separate sign.
    // Saturating float-to-integer casts also cover long runs of digits.
    let number = |n: &super::Number| n.integer.then_some(n.value as i64);
    let bounded = |n: i64| n.clamp(i32::MIN.into(), i32::MAX.into());
    let (step, name, rest) = match first {
        Component::Token(Token::Number(value)) if rest.is_empty() => {
            return Some((0, bounded(number(value)?)));
        }
        Component::Token(Token::Ident(name))
            if name.eq_ignore_ascii_case("odd") && rest.is_empty() =>
        {
            return Some((2, 1));
        }
        Component::Token(Token::Ident(name))
            if name.eq_ignore_ascii_case("even") && rest.is_empty() =>
        {
            return Some((2, 0));
        }
        Component::Token(Token::Dimension(value, name)) => (number(value)?, name.as_str(), rest),
        Component::Token(Token::Ident(name)) => match name.strip_prefix('-') {
            Some(name) => (-1, name, rest),
            None => (1, name.as_str(), rest),
        },
        Component::Token(Token::Delim('+')) => {
            let (Component::Token(Token::Ident(name)), rest) = rest.split_first()? else {
                return None;
            };
            (1, name.as_str(), rest)
        }
        _ => return None,
    };
    let suffix = name.strip_prefix(['n', 'N'])?;
    let rest = trim(rest);
    let unsigned = |value: &super::Number| {
        if value.spelling.starts_with(['+', '-']) {
            return None;
        }
        number(value)
    };
    let offset = match (suffix, rest) {
        ("", []) => 0,
        ("", [Component::Token(Token::Number(value))])
            if value.spelling.starts_with(['+', '-']) =>
        {
            number(value)?
        }
        (
            "",
            [
                Component::Token(Token::Delim(sign @ ('+' | '-'))),
                rest @ ..,
            ],
        ) => {
            let [Component::Token(Token::Number(value))] = trim(rest) else {
                return None;
            };
            let value = unsigned(value)?;
            if *sign == '-' { -value } else { value }
        }
        ("-", [Component::Token(Token::Number(value))]) => -unsigned(value)?,
        (suffix, [])
            if suffix.strip_prefix('-').is_some_and(|digits| {
                !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
            }) =>
        {
            suffix.parse::<i32>().unwrap_or(i32::MIN) as i64
        }
        _ => return None,
    };
    Some((bounded(step), bounded(offset)))
}

fn parse_attribute(values: &[Component], namespaces: Option<&Namespaces>) -> Option<Attribute> {
    let (namespace, values) = match trim(values) {
        [
            Component::Token(Token::Delim('*')),
            Component::Token(Token::Delim('|')),
            rest @ ..,
        ] => (NamespaceFilter::Any, rest),
        [
            Component::Token(Token::Ident(prefix)),
            Component::Token(Token::Delim('|')),
            rest @ ..,
        ] if !matches!(rest.first(), Some(Component::Token(Token::Delim('=')))) => {
            (namespaces?.resolve(prefix)?, rest)
        }
        [Component::Token(Token::Delim('|')), rest @ ..] => (NamespaceFilter::None, rest),
        rest => (NamespaceFilter::None, rest),
    };
    let (first, rest) = values.split_first()?;
    let Component::Token(Token::Ident(name)) = first else {
        return None;
    };
    let rest = trim(rest);
    if rest.is_empty() {
        return Some(Attribute {
            namespace,
            name: name.as_str().into(),
            comparison: None,
            ignore_case: None,
        });
    }
    let (operator, count) = match rest {
        [Component::Token(Token::Delim('=')), ..] => (AttributeOperator::Equal, 1),
        [
            Component::Token(Token::Delim(ch)),
            Component::Token(Token::Delim('=')),
            ..,
        ] => (
            match ch {
                '~' => AttributeOperator::Includes,
                '|' => AttributeOperator::Dash,
                '^' => AttributeOperator::Prefix,
                '$' => AttributeOperator::Suffix,
                '*' => AttributeOperator::Substring,
                _ => return None,
            },
            2,
        ),
        _ => return None,
    };
    let (first, rest) = trim(&rest[count..]).split_first()?;
    let Component::Token(Token::Ident(expected) | Token::String(expected)) = first else {
        return None;
    };
    let ignore_case = match trim(rest) {
        [] => None,
        [Component::Token(Token::Ident(flag))] if flag.eq_ignore_ascii_case("i") => Some(true),
        [Component::Token(Token::Ident(flag))] if flag.eq_ignore_ascii_case("s") => Some(false),
        _ => return None,
    };
    Some(Attribute {
        namespace,
        name: name.as_str().into(),
        comparison: Some((operator, expected.as_str().into())),
        ignore_case,
    })
}

fn element_siblings(document: &Document, node: NodeId) -> impl DoubleEndedIterator<Item = NodeId> {
    let parent = document.node(node).parent;
    parent
        .into_iter()
        .flat_map(|parent| document.node(parent).children.iter().copied())
        .chain(parent.is_none().then_some(node))
        .filter(|&sibling| document.node(sibling).name().is_some())
}

fn siblings_of_type(document: &Document, id: NodeId) -> impl DoubleEndedIterator<Item = NodeId> {
    let node = document.node(id);
    element_siblings(document, id).filter(|&sibling| {
        let sibling = document.node(sibling);
        sibling.namespace() == node.namespace() && sibling.name() == node.name()
    })
}

fn ancestors(document: &Document, node: NodeId) -> impl Iterator<Item = NodeId> {
    std::iter::successors(document.node(node).parent, |&node| {
        document.node(node).parent
    })
}

// HTML computes heading levels from the original DOM parent chain, including
// shadow hosts and the heading itself. Assigned slots do not contribute.
const ALL_HEADINGS: u16 = 0b11_1111_1110;

fn heading_matches(document: &Document, id: NodeId, levels: u16) -> bool {
    let node = document.node(id);
    let Some([b'h', digit @ b'1'..=b'6']) = node.name().map(str::as_bytes) else {
        return false;
    };
    if node.namespace() != Some(Namespace::Html) {
        return false;
    }
    if levels == ALL_HEADINGS {
        return true;
    }
    let mut level = u32::from(*digit - b'0');
    let mut current = Some(id);
    while let Some(parent) = current {
        let entry = document.node(parent);
        if entry.namespace() == Some(Namespace::Html) {
            if let Some(offset) = entry
                .attribute("headingoffset")
                .and_then(crate::html::numbers::non_negative_integer)
            {
                level = level.saturating_add(offset).min(9);
            }
            if level == 9 || entry.attribute("headingreset").is_some() {
                break;
            }
        }
        current = if matches!(entry.kind, NodeKind::Fragment) {
            document.containing_shadow_host(parent)
        } else {
            document.dom_parent(parent)
        };
    }
    levels & (1 << level) != 0
}

fn strong_direction(text: &str) -> Option<bool> {
    use unicode_bidi::{BidiClass, bidi_class};
    text.chars().find_map(|ch| match bidi_class(ch) {
        BidiClass::L => Some(false),
        BidiClass::R | BidiClass::AL => Some(true),
        _ => None,
    })
}

fn valid_dir(node: &Node) -> Option<&str> {
    node.attribute("dir").filter(|dir| {
        ["rtl", "ltr", "auto"]
            .iter()
            .any(|s| dir.eq_ignore_ascii_case(s))
    })
}

fn auto_direction(document: &Document, id: NodeId, forms: Option<&FormState>) -> Option<bool> {
    let node = document.node(id);
    if node.name() == Some("textarea")
        || (node.name() == Some("input")
            && matches!(
                forms::input_type(node.attribute("type")),
                "text"
                    | "search"
                    | "url"
                    | "tel"
                    | "email"
                    | "password"
                    | "submit"
                    | "reset"
                    | "button"
                    | "hidden"
            ))
    {
        let empty = FormState::default();
        let value = forms.unwrap_or(&empty).value(document, id);
        return Some(strong_direction(&value).unwrap_or(false));
    }
    if node.name() == Some("input") {
        return Some(false);
    }
    // Skip isolated subtrees without flattening text or recursing on deep documents.
    let mut stack = vec![document.dom_children(id).iter()];
    while let Some(children) = stack.last_mut() {
        let Some(&child) = children.next() else {
            stack.pop();
            continue;
        };
        let entry = document.node(child);
        if let NodeKind::Text(text) = &entry.kind {
            if let Some(dir) = strong_direction(text) {
                return Some(dir);
            }
        } else if entry.name().is_some()
            && !matches!(entry.name(), Some("bdi" | "script" | "style" | "textarea"))
            && valid_dir(entry).is_none()
        {
            stack.push(document.dom_children(child).iter());
        }
    }
    None
}

/// HTML directionality is independent of the CSS direction property.
pub(super) fn own_direction(
    document: &Document,
    id: NodeId,
    forms: Option<&FormState>,
) -> Option<bool> {
    let node = document.node(id);
    if node.namespace() != Some(Namespace::Html) {
        return None;
    }
    match valid_dir(node) {
        Some(value) if value.eq_ignore_ascii_case("rtl") => Some(true),
        Some(value) if value.eq_ignore_ascii_case("ltr") => Some(false),
        Some(_) => Some(auto_direction(document, id, forms).unwrap_or(false)),
        None if node.name() == Some("bdi") => {
            Some(auto_direction(document, id, forms).unwrap_or(false))
        }
        None if node.name() == Some("input")
            && node
                .attribute("type")
                .is_some_and(|v| v.eq_ignore_ascii_case("tel")) =>
        {
            Some(false)
        }
        _ => None,
    }
}

fn direction_rtl(document: &Document, id: NodeId, forms: Option<&FormState>) -> bool {
    std::iter::once(id)
        .chain(ancestors(document, id))
        .find_map(|n| own_direction(document, n, forms))
        .unwrap_or(false)
}

fn declared_language(node: &Node) -> Option<&str> {
    let NodeKind::Element { attributes, .. } = &node.kind else {
        return None;
    };
    attributes
        .iter()
        .find(|attribute| {
            attribute.namespace == Some(AttributeNamespace::Xml) && attribute.name == "xml:lang"
        })
        .map(|attribute| attribute.value.as_str())
        .or_else(|| node.attribute("lang"))
}

fn language_matches(language: &str, range: &str) -> bool {
    if language.is_empty() || range.is_empty() {
        return language == range;
    }
    let mut subtags = language.split('-');
    let mut range = range.split('-');
    let primary = range.next().unwrap();
    if primary != "*" && !primary.eq_ignore_ascii_case(subtags.next().unwrap()) {
        return false;
    }
    if primary == "*" {
        subtags.next();
    }
    for part in range.filter(|&part| part != "*") {
        loop {
            match subtags.next() {
                Some(subtag) if part.eq_ignore_ascii_case(subtag) => break,
                // A singleton starts an extension or private-use sequence.
                Some(subtag) if subtag.len() > 1 => {}
                _ => return false,
            }
        }
    }
    true
}

pub(super) fn html_space(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\r' | '\n' | '\x0c')
}

// Collisions only admit extra candidates. The full selector still decides
// matches, including case sensitivity in standards and quirks modes.
pub(super) fn class_bit(class: &str) -> u64 {
    let hash = class.bytes().fold(0u32, |hash, byte| {
        hash.wrapping_mul(31)
            .wrapping_add(u32::from(byte.to_ascii_lowercase()))
    });
    1 << (hash.wrapping_mul(0x9e3779b9) >> 26)
}

fn compound_subject(compound: &[Simple]) -> Option<Subject<'_>> {
    compound
        .iter()
        .filter_map(|simple| match simple {
            Simple::Id(value) => Some((0, Subject::Id(value))),
            Simple::Class(value) => Some((1, Subject::Class(value))),
            Simple::Tag(value) => Some((3, Subject::Tag(value))),
            Simple::Attribute(attribute) => Some((2, Subject::Attribute(&attribute.name))),
            Simple::InScope(scoped) => {
                Some((0, compound_subject(scoped.selector.compounds.last()?)?))
            }
            _ => None,
        })
        .min_by_key(|(priority, _)| *priority)
        .map(|(_, subject)| subject)
}

impl Selector {
    pub(super) fn required_ancestor_classes(&self) -> u64 {
        // A sibling combinator stays at the same depth. Only compounds
        // beyond a child/descendant step can require classes on ancestors.
        // Siblings of an ancestor need not themselves be ancestors.
        let mut bits = 0;
        for (compound, step) in self.compounds.iter().zip(&self.combinators) {
            if matches!(step, Combinator::Child | Combinator::Descendant) {
                for simple in compound {
                    if let Simple::Class(class) = simple {
                        bits |= class_bit(class);
                    }
                }
            }
        }
        bits
    }

    /// Generations between the element and the root of its `@scope`.
    pub(super) fn scope_distance(
        &self,
        document: &Document,
        node: NodeId,
        forms: Option<&FormState>,
    ) -> u32 {
        self.compounds
            .iter()
            .flatten()
            .find_map(|simple| match simple {
                Simple::InScope(scoped) => scoped.distance(document, node, forms),
                _ => None,
            })
            .unwrap_or(u32::MAX)
    }

    pub(crate) fn simple_id(&self) -> Option<&str> {
        let [compound] = self.compounds.as_slice() else {
            return None;
        };
        let [Simple::Id(id)] = compound.as_slice() else {
            return None;
        };
        self.pseudo.is_none().then_some(id)
    }

    pub(super) fn subject(&self) -> Option<Subject<'_>> {
        compound_subject(self.compounds.last()?)
    }

    /// Records what this selector reads beyond the element it selects.
    pub(super) fn dependencies(&self, found: &mut Dependencies) {
        self.collect_dependencies(None, Reach::Node, found);
    }

    fn collect_dependencies(
        &self,
        outer: Option<Subject<'_>>,
        subject: Reach,
        found: &mut Dependencies,
    ) {
        let last = self.compounds.len() - 1;
        for (index, compound) in self.compounds.iter().enumerate() {
            let reach = if index == last { subject } else { Reach::Tree };
            let key = compound_subject(compound).or(if index == last { outer } else { None });
            if index > 0
                && matches!(
                    self.combinators[index - 1],
                    Combinator::NextSibling | Combinator::LaterSibling
                )
            {
                found.add(Condition::Structure, key, reach);
            }
            for simple in compound {
                simple.collect_dependencies(key, reach, found);
            }
        }
    }

    pub fn matches(&self, document: &Document, node: NodeId) -> bool {
        self.matches_with_forms(document, node, None)
    }

    pub(crate) fn matches_with_forms(
        &self,
        document: &Document,
        node: NodeId,
        forms: Option<&FormState>,
    ) -> bool {
        self.matches_target(document, node, forms, None)
    }

    pub(super) fn matches_shadow_host(
        &self,
        document: &Document,
        node: NodeId,
        forms: Option<&FormState>,
    ) -> bool {
        self.pseudo.is_none()
            && self.compounds.len() == 1
            && selects_host(&self.compounds[0])
            && matches_host(&self.compounds[0], document, node, forms)
    }

    /// Matches selectors such as `:host([open]) .panel`.
    fn matches_below_host(
        &self,
        document: &Document,
        node: NodeId,
        forms: Option<&FormState>,
    ) -> bool {
        if !document
            .containing_shadow_host(node)
            .is_some_and(|host| matches_host(&self.compounds[0], document, host, forms))
        {
            return false;
        }
        let rest = Self {
            compounds: self.compounds[1..].to_vec(),
            combinators: self.combinators[1..].to_vec(),
            specificity: self.specificity,
            pseudo: None,
            boundary_selector: None,
            relational: self.relational,
        };
        match self.combinators[0] {
            Combinator::Descendant => rest.matches_with_forms(document, node, forms),
            Combinator::Child => {
                // The first compound must stand at the top of the tree.
                let mut path = vec![node];
                path.extend(
                    ancestors(document, node).take_while(|&id| document.node(id).name().is_some()),
                );
                let mut anchored = rest;
                anchored.compounds[0].push(Simple::Root);
                let top = path.last().copied();
                anchored.matches_from(document, node, forms, top)
            }
            _ => false,
        }
    }

    /// Like `matches_with_forms`, with `:root` standing for `top` in the first
    /// compound.
    fn matches_from(
        &self,
        document: &Document,
        node: NodeId,
        forms: Option<&FormState>,
        top: Option<NodeId>,
    ) -> bool {
        let compound = |index: usize, id: NodeId| {
            document.node(id).name().is_some()
                && self.compounds[index].iter().all(|simple| match simple {
                    Simple::Root if index == 0 => {
                        document.node(id).parent == top.and_then(|top| document.node(top).parent)
                    }
                    simple => simple.matches(document, id, forms),
                })
        };
        let mut pending = vec![(self.compounds.len() - 1, node)];
        while let Some((index, id)) = pending.pop() {
            if !compound(index, id) {
                continue;
            }
            let Some(previous) = index.checked_sub(1) else {
                return true;
            };
            let siblings = document.sibling_slices(id).0;
            match self.combinators[previous] {
                Combinator::Descendant => {
                    pending.extend(ancestors(document, id).map(|id| (previous, id)));
                }
                Combinator::Child => {
                    pending.extend(document.node(id).parent.map(|id| (previous, id)));
                }
                Combinator::NextSibling => pending.extend(
                    siblings
                        .iter()
                        .rev()
                        .find(|&&id| document.node(id).name().is_some())
                        .map(|&id| (previous, id)),
                ),
                Combinator::LaterSibling => {
                    pending.extend(siblings.iter().map(|&id| (previous, id)));
                }
            }
        }
        false
    }

    pub(super) fn matches_target(
        &self,
        document: &Document,
        node: NodeId,
        forms: Option<&FormState>,
        pseudo: Option<PseudoElement>,
    ) -> bool {
        if self.pseudo != pseudo {
            return false;
        }
        if let Some((kind, selector)) = self.boundary_selector.as_deref() {
            let boundary = if *kind == PseudoElement::Part {
                document.containing_shadow_host(node)
            } else {
                document.assigned_slot(node).map(|(slot, _)| slot)
            };
            if !boundary.is_some_and(|id| selector.matches_target(document, id, forms, None)) {
                return false;
            }
        }
        let rightmost = self.compounds.len() - 1;
        if rightmost > 0 && selects_host(&self.compounds[0]) {
            return self.matches_below_host(document, node, forms);
        }
        if document.node(node).name().is_none()
            || !self.compounds[rightmost]
                .iter()
                .all(|simple| simple.matches(document, node, forms))
        {
            return false;
        }
        if rightmost == 0 {
            return true;
        }
        if rightmost == 1 {
            let matches = |id| {
                self.compounds[0]
                    .iter()
                    .all(|simple| simple.matches(document, id, forms))
            };
            let matches_element = |id| document.node(id).name().is_some() && matches(id);
            // With only one compound left, walk candidates directly and stop
            // at the first match without building the backtracking worklist.
            return match self.combinators[0] {
                Combinator::Descendant => ancestors(document, node).any(matches_element),
                Combinator::Child => document.node(node).parent.is_some_and(matches_element),
                combinator @ (Combinator::NextSibling | Combinator::LaterSibling) => {
                    let mut siblings = document
                        .sibling_slices(node)
                        .0
                        .iter()
                        .rev()
                        .copied()
                        .filter(|&id| document.node(id).name().is_some());
                    if matches!(combinator, Combinator::NextSibling) {
                        siblings.next().is_some_and(matches)
                    } else {
                        siblings.any(matches)
                    }
                }
            };
        }
        let mut pending = vec![(self.compounds.len() - 1, node)];
        let mut seen = HashSet::default();
        while let Some((index, node)) = pending.pop() {
            if !seen.insert((index, node))
                || document.node(node).name().is_none()
                || (index != rightmost
                    && !self.compounds[index]
                        .iter()
                        .all(|simple| simple.matches(document, node, forms)))
            {
                continue;
            }
            if index == 0 {
                return true;
            }
            let previous = index - 1;
            match self.combinators[previous] {
                Combinator::Descendant => {
                    pending.extend(ancestors(document, node).map(|node| (previous, node)))
                }
                Combinator::Child => {
                    pending.extend(document.node(node).parent.map(|node| (previous, node)))
                }
                Combinator::NextSibling => {
                    let sibling = document
                        .sibling_slices(node)
                        .0
                        .iter()
                        .rev()
                        .copied()
                        .find(|&id| document.node(id).name().is_some());
                    pending.extend(sibling.map(|node| (previous, node)));
                }
                Combinator::LaterSibling => pending.extend(
                    document
                        .sibling_slices(node)
                        .0
                        .iter()
                        .copied()
                        .filter(|&id| document.node(id).name().is_some())
                        .map(|node| (previous, node)),
                ),
            }
        }
        false
    }

    fn matches_relative(
        &self,
        document: &Document,
        anchor: NodeId,
        leading: Combinator,
        forms: Option<&FormState>,
    ) -> bool {
        if self.compounds.len() == 1 {
            let matches = |id| {
                self.compounds[0]
                    .iter()
                    .all(|simple| simple.matches(document, id, forms))
            };
            match leading {
                Combinator::Child => {
                    return document
                        .node(anchor)
                        .children
                        .iter()
                        .copied()
                        .any(|id| document.node(id).name().is_some() && matches(id));
                }
                Combinator::NextSibling | Combinator::LaterSibling => {
                    let mut siblings = document
                        .sibling_slices(anchor)
                        .1
                        .iter()
                        .copied()
                        .filter(|&id| document.node(id).name().is_some());
                    return if matches!(leading, Combinator::NextSibling) {
                        siblings.next().is_some_and(matches)
                    } else {
                        siblings.rev().any(matches)
                    };
                }
                Combinator::Descendant => {}
            }
        }

        fn related(
            document: &Document,
            node: NodeId,
            combinator: Combinator,
            index: usize,
            queue: &mut Vec<(NodeId, usize, bool)>,
        ) {
            match combinator {
                Combinator::Descendant | Combinator::Child => {
                    let descend = matches!(combinator, Combinator::Descendant);
                    queue.extend(
                        document
                            .node(node)
                            .children
                            .iter()
                            .rev()
                            .filter_map(|&child| {
                                document
                                    .node(child)
                                    .name()
                                    .is_some()
                                    .then_some((child, index, descend))
                            }),
                    );
                }
                Combinator::NextSibling | Combinator::LaterSibling => {
                    let mut siblings = document
                        .sibling_slices(node)
                        .1
                        .iter()
                        .copied()
                        .filter(|&id| document.node(id).name().is_some());
                    if matches!(combinator, Combinator::LaterSibling) {
                        queue.extend(siblings.map(|sibling| (sibling, index, false)));
                    } else if let Some(sibling) = siblings.next() {
                        queue.push((sibling, index, false));
                    }
                }
            }
        }
        let mut queue = Vec::new();
        let mut seen = HashSet::default();
        related(document, anchor, leading, 0, &mut queue);
        while let Some((node, index, descend)) = queue.pop() {
            if !seen.insert((node, index, descend)) {
                continue;
            }
            if descend {
                related(document, node, Combinator::Descendant, index, &mut queue);
            }
            if self.compounds[index]
                .iter()
                .all(|simple| simple.matches(document, node, forms))
            {
                let Some(combinator) = self.combinators.get(index) else {
                    return true;
                };
                related(document, node, *combinator, index + 1, &mut queue);
            }
        }
        false
    }
}

fn selects_host(compound: &[Simple]) -> bool {
    compound
        .iter()
        .any(|simple| matches!(simple, Simple::Host | Simple::HostLike(..)))
}

fn matches_host(
    compound: &[Simple],
    document: &Document,
    host: NodeId,
    forms: Option<&FormState>,
) -> bool {
    let above = |id: NodeId| {
        document
            .node(id)
            .parent
            .filter(|&id| document.node(id).name().is_some())
            .or_else(|| document.containing_shadow_host(id))
    };
    compound.iter().all(|simple| match simple {
        Simple::Host => true,
        Simple::Has(_) => document
            .shadow_root(host)
            .is_some_and(|root| simple.matches(document, root, forms)),
        Simple::HostLike(list, false) => list
            .iter()
            .any(|selector| selector.matches_with_forms(document, host, forms)),
        Simple::HostLike(list, true) => {
            std::iter::successors(Some(host), |&id| above(id)).any(|id| {
                list.iter()
                    .any(|selector| selector.matches_with_forms(document, id, forms))
            })
        }
        simple => simple.matches(document, host, forms),
    })
}

impl Simple {
    fn allowed_after_part(&self) -> bool {
        matches!(
            self,
            Self::Active
                | Self::Any(..)
                | Self::Checked
                | Self::DefaultControl
                | Self::Defined
                | Self::Dir(_)
                | Self::Disabled(_)
                | Self::Focus
                | Self::FocusVisible
                | Self::FocusWithin
                | Self::Fullscreen
                | Self::Hover
                | Self::Indeterminate
                | Self::InRange(_)
                | Self::Lang(_)
                | Self::Link
                | Self::Modal
                | Self::Not(_)
                | Self::Open
                | Self::PlaceholderShown
                | Self::Playing(_)
                | Self::PopoverOpen
                | Self::ReadWrite(_)
                | Self::Required(_)
                | Self::State(_)
                | Self::Target
                | Self::UserValid(_)
                | Self::Valid(_)
                | Self::Visited
        )
    }

    fn collect_dependencies(
        &self,
        key: Option<Subject<'_>>,
        reach: Reach,
        found: &mut Dependencies,
    ) {
        match self {
            // A change on the selected element matches it again anyway.
            Self::Id(name) if reach == Reach::Tree => {
                found.ids.insert(name.to_ascii_lowercase());
            }
            Self::Class(name) if reach == Reach::Tree => {
                found.classes.insert(name.to_ascii_lowercase());
            }
            Self::ClassPrefix(_) if reach == Reach::Tree => {
                found.attributes.insert("class".into());
            }
            Self::Attribute(attribute) if reach == Reach::Tree => {
                found.attributes.insert(attribute.name.to_ascii_lowercase());
            }
            Self::FirstChild
            | Self::LastChild
            | Self::OnlyChild
            | Self::FirstOfType
            | Self::LastOfType
            | Self::OnlyOfType
            | Self::Empty => found.add(Condition::Structure, key, reach),
            Self::Nth(nth) => {
                found.add(Condition::Structure, key, reach);
                for selector in nth.filter.iter().flatten() {
                    selector.collect_dependencies(None, Reach::Tree, found);
                }
            }
            Self::Hover
            | Self::Active
            | Self::Focus
            | Self::FocusWithin
            | Self::FocusVisible
            | Self::Modal => found.add(Condition::Interaction, key, reach),
            Self::Checked
            | Self::Indeterminate
            | Self::DefaultControl
            | Self::InRange(_)
            | Self::Disabled(_)
            | Self::Required(_)
            | Self::State(_)
            | Self::UserValid(_)
            | Self::Valid(_)
            | Self::ReadWrite(_)
            | Self::PlaceholderShown
            | Self::Playing(_)
            | Self::Dir(_) => found.add(Condition::Controls, key, reach),
            Self::Parent(list) => {
                for selector in list.iter() {
                    selector.collect_dependencies(key, reach, found);
                }
            }
            Self::Any(list, _) | Self::Not(list) => {
                for selector in list {
                    selector.collect_dependencies(key, reach, found);
                }
            }
            Self::HostLike(list, _) => {
                for selector in list {
                    selector.collect_dependencies(None, Reach::Tree, found);
                }
            }
            Self::InScope(scoped) => {
                let scope = &scoped.scope;
                for selector in scope.roots.iter().chain(&scope.limits) {
                    selector.collect_dependencies(None, Reach::Tree, found);
                }
                scoped.selector.collect_dependencies(None, reach, found);
            }
            Self::Has(_) | Self::HasSlotted(_) => found.add(Condition::Relational, key, reach),
            // Read from the element itself, its ancestors' generic
            // attributes, or document state that resets the snapshot.
            Self::Universal
            | Self::PopoverOpen
            | Self::Fullscreen
            | Self::Namespace(_)
            | Self::Tag(_)
            | Self::Id(_)
            | Self::Class(_)
            | Self::ClassPrefix(_)
            | Self::Heading(_)
            | Self::Attribute(_)
            | Self::Lang(_)
            | Self::Root
            | Self::Target
            | Self::Scope(_)
            | Self::Nesting
            | Self::Host
            | Self::Defined
            | Self::Link
            | Self::Visited
            | Self::Open => {}
        }
    }

    fn relational(&self) -> bool {
        match self {
            Self::Has(_) | Self::HasSlotted(_) => true,
            Self::InScope(scoped) => {
                let scope = &scoped.scope;
                scoped.selector.relational
                    || scope
                        .roots
                        .iter()
                        .chain(&scope.limits)
                        .any(|s| s.relational)
            }
            Self::Parent(list) => list.iter().any(|s| s.relational),
            Self::Any(list, _)
            | Self::Not(list)
            | Self::HostLike(list, _)
            | Self::Nth(Nth {
                filter: Some(list), ..
            }) => list.iter().any(|s| s.relational),
            _ => false,
        }
    }
    fn specificity(&self) -> Specificity {
        match self {
            Self::Universal | Self::Namespace(_) | Self::Nesting | Self::Any(_, true) => {
                Specificity::default()
            }
            Self::InScope(scoped) => scoped.specificity,
            Self::Id(_) => Specificity(1, 0, 0),
            Self::Tag(_) => Specificity(0, 0, 1),
            Self::Nth(nth) => Specificity(0, 1, 0).add(
                nth.filter
                    .iter()
                    .flatten()
                    .map(|selector| selector.specificity)
                    .max()
                    .unwrap_or_default(),
            ),
            Self::Any(selectors, false) | Self::Not(selectors) => selectors
                .iter()
                .map(|selector| selector.specificity)
                .max()
                .unwrap_or_default(),
            Self::Parent(selectors) => selectors
                .iter()
                .map(|selector| selector.specificity)
                .max()
                .unwrap_or_default(),
            Self::HostLike(list, _) => list
                .iter()
                .map(|selector| selector.specificity)
                .max()
                .unwrap_or_default()
                .add(Specificity(0, 1, 0)),
            Self::Has(selectors) => selectors
                .iter()
                .map(|(_, selector)| selector.specificity)
                .max()
                .unwrap_or_default(),
            _ => Specificity(0, 1, 0),
        }
    }

    fn matches(&self, document: &Document, id: NodeId, forms: Option<&FormState>) -> bool {
        let node = document.node(id);
        let html = document.is_html() && node.namespace() == Some(Namespace::Html);
        let eq = |actual: &str, expected: &str| {
            actual == expected || (document.quirks_mode && actual.eq_ignore_ascii_case(expected))
        };
        match self {
            Self::Universal => true,
            Self::InScope(scoped) => scoped.distance(document, id, forms).is_some(),
            Self::Namespace(ns) => ns.matches(document.node_namespace(id)),
            Self::Target => {
                document.target == Some(id) && ancestors(document, id).any(|p| p == Document::ROOT)
            }
            // Document-scope selectors cannot match a shadow host.
            Self::Host | Self::HostLike(..) => false,
            Self::Defined => true,
            Self::Playing(playing) => {
                (forms::is_html(node, "audio") || forms::is_html(node, "video"))
                    && document.media_state(id).playing == *playing
            }
            Self::Tag(expected) => node.name().is_some_and(|name| {
                name == expected || (html && name.eq_ignore_ascii_case(expected))
            }),
            Self::Id(expected) => node
                .attribute("id")
                .is_some_and(|value| eq(value, expected)),
            Self::Class(expected) => node.attribute("class").is_some_and(|value| {
                value
                    .split_ascii_whitespace()
                    .any(|class| eq(class, expected))
            }),
            Self::ClassPrefix(prefix) => node.attribute("class").is_some_and(|value| {
                value.split_ascii_whitespace().any(|class| {
                    class
                        .as_bytes()
                        .get(prefix.len())
                        .is_some_and(|&next| next != b'-')
                        && class.get(..prefix.len()).is_some_and(|start| {
                            if document.quirks_mode {
                                start
                                    .bytes()
                                    .map(|b| b.to_ascii_lowercase())
                                    .eq(prefix.bytes())
                            } else {
                                start == prefix
                            }
                        })
                })
            }),
            Self::Heading(levels) => heading_matches(document, id, *levels),
            Self::Attribute(attribute) => {
                let NodeKind::Element { attributes, .. } = &node.kind else {
                    return false;
                };
                attributes.iter().any(|a| {
                    attribute
                        .namespace
                        .matches(a.namespace.as_ref().map(AttributeNamespace::uri))
                        && (a.local_name() == attribute.name.as_ref()
                            || html
                                && !a.local_name().bytes().any(|b| b.is_ascii_uppercase())
                                && a.local_name().eq_ignore_ascii_case(&attribute.name))
                        && attribute.matches(
                            &a.value,
                            html && a.namespace.is_none(),
                            a.local_name(),
                        )
                })
            }
            Self::Dir(dir) => match dir.as_str() {
                "rtl" => direction_rtl(document, id, forms),
                "ltr" => !direction_rtl(document, id, forms),
                _ => false,
            },
            Self::Lang(ranges) => {
                let language = std::iter::once(id)
                    .chain(ancestors(document, id))
                    .find_map(|node| declared_language(document.node(node)))
                    .unwrap_or_default();
                ranges.iter().any(|range| language_matches(language, range))
            }
            Self::Root | Self::Scope(None) | Self::Nesting => {
                node.parent == Some(Document::ROOT) && node.name().is_some()
            }
            Self::Scope(Some(scope)) => id == *scope,
            Self::Parent(selectors) => {
                // Multiple references to the same parent (e.g. &&) can
                // otherwise produce exponentially many recursive matches.
                thread_local! {
                    static REMAINING: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
                }
                REMAINING.with(|budget| {
                    let outer = budget.get().is_none();
                    let remaining = budget.get().unwrap_or(16_384);
                    if remaining == 0 {
                        return false;
                    }
                    budget.set(Some(remaining - 1));
                    let matched = selectors
                        .iter()
                        .any(|selector| selector.matches_with_forms(document, id, forms));
                    if outer {
                        budget.set(None);
                    }
                    matched
                })
            }
            Self::Link => match (node.namespace(), node.name()) {
                (Some(Namespace::Html), Some("a" | "area")) => node.attribute("href").is_some(),
                (Some(Namespace::Svg), Some("a")) => {
                    node.attribute("href").is_some() || node.attribute("xlink:href").is_some()
                }
                _ => false,
            },
            Self::Empty => node
                .children
                .iter()
                .all(|&child| match &document.node(child).kind {
                    NodeKind::Element { .. } => false,
                    NodeKind::Text(text) => text.is_empty(),
                    _ => true,
                }),
            Self::Modal => {
                node.attribute("open").is_some()
                    && forms
                        .is_some_and(|state| state.modal_dialogs.iter().any(|entry| entry.0 == id))
            }
            Self::Open => {
                (forms::is_html(node, "details") || forms::is_html(node, "dialog"))
                    && node.attribute("open").is_some()
            }
            Self::FocusVisible => forms.is_some_and(|state| {
                state.focused(document) == Some(id)
                    && (!state.pointer_focus || forms::read_write(document, id))
            }),
            Self::Indeterminate => match forms::input(node) {
                Some(Input::Checkbox) => forms.is_some_and(|s| s.indeterminate.contains(&id)),
                Some(Input::Radio) => {
                    !forms
                        .unwrap_or(&FormState::default())
                        .radio_state(document, id)
                        .1
                }
                _ => forms::is_html(node, "progress") && node.attribute("value").is_none(),
            },
            Self::InRange(expected) => {
                forms
                    .unwrap_or(&FormState::default())
                    .in_range(document, id)
                    == Some(*expected)
            }
            Self::DefaultControl => {
                if matches!(forms::input(node), Some(Input::Checkbox | Input::Radio)) {
                    node.attribute("checked").is_some()
                } else if forms::is_html(node, "option") {
                    node.attribute("selected").is_some()
                } else if (forms::is_submitter(document, id) || forms::is_image_submitter(node))
                    && let Some(form) = forms::owner(document, id)
                {
                    let root = forms::ancestors(document, id).last().unwrap_or(id);
                    document.walk(root).find_map(|(other, entry)| {
                        ((forms::is_submitter(document, other) || forms::is_image_submitter(entry))
                            && forms::owner(document, other) == Some(form))
                        .then_some(other)
                    }) == Some(id)
                } else {
                    false
                }
            }
            Self::Checked => {
                if matches!(forms::input(node), Some(Input::Checkbox | Input::Radio)) {
                    forms.map_or_else(
                        || node.attribute("checked").is_some(),
                        |state| state.checked(document, id),
                    )
                } else if forms::is_html(node, "option") {
                    let owner = node.parent.and_then(|parent| {
                        let entry = document.node(parent);
                        if forms::is_html(entry, "optgroup") {
                            entry.parent
                        } else {
                            Some(parent)
                        }
                    });
                    if let Some(select) =
                        owner.filter(|&select| forms::is_html(document.node(select), "select"))
                    {
                        let options = forms::select_options(document, select);
                        let default_state = FormState::default();
                        forms
                            .unwrap_or(&default_state)
                            .selection(document, select, &options)
                            .contains(&id)
                    } else {
                        node.attribute("selected").is_some()
                    }
                } else {
                    false
                }
            }
            Self::Disabled(expected) => {
                if node.namespace() != Some(Namespace::Html) {
                    return false;
                }
                let disabled = match node.name() {
                    Some("button" | "input" | "select" | "textarea") => {
                        forms::disabled(document, id)
                    }
                    Some("fieldset" | "optgroup") => node.attribute("disabled").is_some(),
                    Some("option") => {
                        node.attribute("disabled").is_some()
                            || node.parent.is_some_and(|parent| {
                                let group = document.node(parent);
                                forms::is_html(group, "optgroup")
                                    && group.attribute("disabled").is_some()
                            })
                    }
                    _ => return false,
                };
                disabled == *expected
            }
            Self::PopoverOpen => node.platform.as_ref().is_some_and(|s| s.popover),
            Self::Fullscreen => node.platform.as_ref().is_some_and(|s| s.fullscreen),
            Self::State(name) => node
                .platform
                .as_ref()
                .is_some_and(|s| s.states.contains(name)),
            Self::UserValid(expected) => forms.is_some_and(|state| {
                (state.user_edited.contains(&id)
                    || node.platform.as_ref().is_some_and(|s| s.submitted))
                    && forms::will_validate(document, id)
                    && state.validity(document, id).valid() == *expected
            }),
            Self::Valid(expected) => {
                let default_state = FormState::default();
                let state = forms.unwrap_or(&default_state);
                if forms::is_html(node, "form") {
                    state.invalid_controls(document, id).is_empty() == *expected
                } else if forms::is_html(node, "fieldset") {
                    document.walk(id).all(|(child, _)| {
                        !forms::will_validate(document, child)
                            || state.validity(document, child).valid()
                    }) == *expected
                } else {
                    forms::will_validate(document, id)
                        && state.validity(document, id).valid() == *expected
                }
            }
            Self::Required(expected) => {
                if node.namespace() != Some(Namespace::Html) {
                    return false;
                }
                let supports = match node.name() {
                    Some("input") => !matches!(
                        node.attribute("type")
                            .unwrap_or_default()
                            .to_ascii_lowercase()
                            .as_str(),
                        "hidden" | "button" | "submit" | "reset" | "range" | "color" | "image"
                    ),
                    Some("select" | "textarea") => true,
                    _ => false,
                };
                supports && node.attribute("required").is_some() == *expected
            }
            Self::Focus => forms.and_then(|state| state.focused(document)) == Some(id),
            Self::FocusWithin => {
                forms
                    .and_then(|state| state.focused(document))
                    .is_some_and(|focused| {
                        focused == id || ancestors(document, focused).any(|parent| parent == id)
                    })
            }
            // Expose no browsing history to page styling.
            Self::Visited => false,
            Self::Hover => forms
                .and_then(|state| state.hovered)
                .is_some_and(|hovered| {
                    hovered == id || ancestors(document, hovered).any(|parent| parent == id)
                }),
            Self::Active => forms.and_then(|state| state.active).is_some_and(|active| {
                active == id || ancestors(document, active).any(|parent| parent == id)
            }),
            Self::ReadWrite(expected) => forms::read_write(document, id) == *expected,
            Self::PlaceholderShown => {
                forms::supports_placeholder(node)
                    && node.attribute_ns(None, "placeholder").is_some()
                    && forms.map_or_else(
                        || {
                            if node.name() == Some("textarea") {
                                document.text_content(id).is_empty()
                            } else {
                                node.attribute("value").is_none_or(str::is_empty)
                            }
                        },
                        |state| state.value(document, id).is_empty(),
                    )
            }
            Self::FirstChild => element_siblings(document, id).next().unwrap_or(id) == id,
            Self::LastChild => element_siblings(document, id).next_back().unwrap_or(id) == id,
            Self::OnlyChild => element_siblings(document, id).nth(1).is_none(),
            Self::FirstOfType => siblings_of_type(document, id).next().unwrap_or(id) == id,
            Self::LastOfType => siblings_of_type(document, id).next_back().unwrap_or(id) == id,
            Self::OnlyOfType => siblings_of_type(document, id).nth(1).is_none(),
            Self::Nth(nth) => nth.matches(document, id, forms),
            Self::Any(selectors, _) => selectors
                .iter()
                .any(|selector| selector.matches_with_forms(document, id, forms)),
            Self::Not(selectors) => selectors
                .iter()
                .all(|selector| !selector.matches_with_forms(document, id, forms)),
            Self::HasSlotted(selectors) => {
                forms::is_html(node, "slot")
                    && document.slotted_nodes(id, true, false).any(|id| {
                        selectors.is_empty()
                            || selectors
                                .iter()
                                .any(|selector| selector.matches_with_forms(document, id, forms))
                    })
            }
            Self::Has(selectors) => selectors.iter().any(|(leading, selector)| {
                selector.matches_relative(document, id, *leading, forms)
            }),
        }
    }
}

impl Nth {
    fn matches(&self, document: &Document, id: NodeId, forms: Option<&FormState>) -> bool {
        let cached = if self.filter.is_none() {
            document.sibling_position(id, self.of_type, self.reverse)
        } else {
            None
        };
        let position = cached.or_else(|| {
            if self.of_type {
                self.position(siblings_of_type(document, id), id)
            } else {
                let siblings = element_siblings(document, id).filter(|&sibling| {
                    self.filter.as_ref().is_none_or(|filter| {
                        filter
                            .iter()
                            .any(|selector| selector.matches_with_forms(document, sibling, forms))
                    })
                });
                self.position(siblings, id)
            }
        });
        position.is_some_and(|position| {
            let distance = position as i128 + 1 - i128::from(self.offset);
            let step = i128::from(self.step);
            if step == 0 {
                distance == 0
            } else {
                distance % step == 0 && distance / step >= 0
            }
        })
    }

    fn position(
        &self,
        mut siblings: impl DoubleEndedIterator<Item = NodeId>,
        id: NodeId,
    ) -> Option<usize> {
        if self.reverse {
            siblings.rev().position(|sibling| sibling == id)
        } else {
            siblings.position(|sibling| sibling == id)
        }
    }
}

impl Attribute {
    fn matches(&self, actual: &str, html: bool, local_name: &str) -> bool {
        let Some((operator, expected)) = self.comparison.as_ref() else {
            return true;
        };
        // HTML defines a set of ASCII-insensitive attribute values. Explicit
        // selector flags override that default, including on foreign elements.
        let fold = self.ignore_case.unwrap_or_else(|| {
            html && matches!(
                local_name,
                "accept"
                    | "accept-charset"
                    | "align"
                    | "alink"
                    | "axis"
                    | "bgcolor"
                    | "charset"
                    | "checked"
                    | "clear"
                    | "codetype"
                    | "color"
                    | "compact"
                    | "declare"
                    | "defer"
                    | "disabled"
                    | "dir"
                    | "enctype"
                    | "face"
                    | "frame"
                    | "hreflang"
                    | "http-equiv"
                    | "lang"
                    | "language"
                    | "link"
                    | "media"
                    | "method"
                    | "multiple"
                    | "nohref"
                    | "noresize"
                    | "noshade"
                    | "nowrap"
                    | "readonly"
                    | "rel"
                    | "rev"
                    | "rules"
                    | "scope"
                    | "scrolling"
                    | "selected"
                    | "shape"
                    | "target"
                    | "text"
                    | "type"
                    | "valign"
                    | "valuetype"
                    | "vlink"
            )
        });
        if fold {
            if matches!(operator, AttributeOperator::Equal) {
                return actual.eq_ignore_ascii_case(expected);
            }
            return attribute_matches(
                *operator,
                &actual.to_ascii_lowercase(),
                &expected.to_ascii_lowercase(),
            );
        }
        attribute_matches(*operator, actual, expected)
    }
}

fn attribute_matches(operator: AttributeOperator, actual: &str, expected: &str) -> bool {
    match operator {
        AttributeOperator::Equal => actual == expected,
        AttributeOperator::Includes => {
            !expected.is_empty() && actual.split(html_space).any(|item| item == expected)
        }
        AttributeOperator::Dash => {
            actual == expected
                || actual
                    .strip_prefix(expected)
                    .is_some_and(|rest| rest.starts_with('-'))
        }
        AttributeOperator::Prefix => !expected.is_empty() && actual.starts_with(expected),
        AttributeOperator::Suffix => !expected.is_empty() && actual.ends_with(expected),
        AttributeOperator::Substring => !expected.is_empty() && actual.contains(expected),
    }
}
