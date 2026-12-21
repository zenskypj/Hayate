use super::{Document, Namespace, NodeId, NodeKind, Realm, Value, forms};
use crate::js::runtime::{Closure, parser};

pub(super) const EVENT_HANDLERS: &[&str] = &[
    "onabort",
    "onanimationcancel",
    "onanimationend",
    "onanimationiteration",
    "onanimationstart",
    "onauxclick",
    "onbeforeinput",
    "onblur",
    "oncancel",
    "onchange",
    "onclick",
    "onclose",
    "oncompositionend",
    "oncompositionstart",
    "oncompositionupdate",
    "oncontextmenu",
    "oncopy",
    "oncut",
    "ondblclick",
    "ondrag",
    "ondragend",
    "ondragenter",
    "ondragleave",
    "ondragover",
    "ondragstart",
    "ondrop",
    "onerror",
    "onfocus",
    "onfocusin",
    "onfocusout",
    "oninput",
    "oninvalid",
    "onkeydown",
    "onkeypress",
    "onkeyup",
    "onload",
    "onloadeddata",
    "onloadedmetadata",
    "onloadstart",
    "onpause",
    "onplay",
    "onplaying",
    "onprogress",
    "onended",
    "onmousedown",
    "onmouseenter",
    "onmouseleave",
    "onmousemove",
    "onmouseout",
    "onmouseover",
    "onmouseup",
    "onpaste",
    "onpointercancel",
    "onpointerdown",
    "onpointerenter",
    "onpointerleave",
    "onpointermove",
    "onpointerout",
    "onpointerover",
    "onpointerup",
    "onreset",
    "onresize",
    "onscroll",
    "onscrollend",
    "onselect",
    "onsubmit",
    "ontoggle",
    "ontouchend",
    "ontouchmove",
    "ontouchstart",
    "ontransitionstart",
    "ontransitionrun",
    "ontransitioncancel",
    "ontransitionend",
    "onwheel",
];

impl Realm {
    // Install inline handlers only in the page's scripting realm. Inert
    // frame previews, auxiliary documents, and isolated extension worlds
    // must never run code from the host document's content attributes.
    fn allows_element_handlers(&self, node: NodeId) -> bool {
        let dom = self.dom.as_ref().unwrap();
        dom.inline_handlers_enabled
            && self.extension.is_none()
            && dom.document.owner_document(node) == Some(Document::ROOT)
            && matches!(
                dom.document.node(node).namespace(),
                Some(Namespace::Html | Namespace::Svg)
            )
    }

    pub(super) fn install_element_handlers(&mut self, node: NodeId) {
        if !self.allows_element_handlers(node) {
            return;
        }
        let entry = self.dom.as_ref().unwrap().document.node(node);
        let NodeKind::Element { attributes, .. } = &entry.kind else {
            return;
        };
        let names = attributes
            .iter()
            .filter(|a| a.namespace.is_none() && a.name.starts_with("on"))
            .map(|a| a.name.clone())
            .collect::<Vec<_>>();
        for name in names {
            self.update_element_handler(node, &name);
        }
    }

    pub(super) fn update_element_handler(&mut self, node: NodeId, name: &str) {
        if !EVENT_HANDLERS.contains(&name) || !self.allows_element_handlers(node) {
            return;
        }
        let dom = self.dom.as_ref().unwrap();
        let Some(&target) = dom.wrappers.get(&node) else {
            return;
        };
        let entry = dom.document.node(node);
        // Window's load and legacy five-argument error handlers are
        // installed by the document loader.
        if forms::is_html(entry, "body") && matches!(name, "onload" | "onerror") {
            return;
        }
        let function = entry
            .attribute(name)
            .filter(|source| {
                source.len() <= self.limits.source_bytes
                    && self.script_policy.allows_inline(source, None, true)
            })
            .and_then(|source| parser::parse_dynamic_function("event", source).ok());
        let handler = match function {
            Some(function) => self.function_object(Closure {
                function,
                scope: self.intrinsics.scope,
            }),
            None => Ok(Value::Null),
        };
        match handler {
            Ok(handler) => {
                self.objects[target.0]
                    .properties
                    .insert(name.into(), handler);
            }
            Err(fault) => {
                let error = self.public_error(fault);
                self.dom.as_mut().unwrap().errors.push(error);
            }
        }
    }
}
