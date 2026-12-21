//! The initial about:blank document shares its creator's JS heap but has
//! a viewport of its own. A WindowProxy must stop exposing these properties
//! as soon as a different document or a sandbox takes over.
use super::super::PropertyKey;
use super::{Document, NodeId, ObjectId, ObjectKind, Realm, RuntimeResult, Value};
use crate::css::Viewport;
use std::sync::Arc;

#[derive(Clone, Copy)]
pub(super) struct View {
    pub(super) proxy: ObjectId,
    pub(super) visual: Option<ObjectId>,
    viewport: Viewport,
}

impl Realm {
    fn is_blank_frame(&self, node: NodeId) -> bool {
        let Some(dom) = self.dom.as_ref() else {
            return false;
        };
        let Some(child) = self.windows.children.get(&node) else {
            return false;
        };
        let element = dom.document.node(node);
        !child.endpoint.lock().unwrap().active
            && dom.tree_root(node, true) == Document::ROOT
            && element.attribute("sandbox").is_none()
            && match element.attribute("srcdoc") {
                Some(markup) => markup.is_empty(),
                None => element.attribute("src").is_none_or(|url| {
                    url.trim().is_empty() || url.trim().eq_ignore_ascii_case("about:blank")
                }),
            }
    }

    pub(in crate::js::runtime) fn blank_window_node(&self, proxy: ObjectId) -> Option<NodeId> {
        let endpoint = self.windows.references.get(&proxy)?.upgrade()?;
        let node =
            self.windows.children.iter().find_map(|(&node, child)| {
                Arc::ptr_eq(&endpoint, &child.endpoint).then_some(node)
            })?;
        self.is_blank_frame(node).then_some(node)
    }

    pub(in crate::js::runtime) fn blank_visual_node(&self, visual: ObjectId) -> Option<NodeId> {
        self.windows.children.iter().find_map(|(&node, child)| {
            (child.view?.visual == Some(visual) && self.is_blank_frame(node)).then_some(node)
        })
    }

    pub(in crate::js::runtime) fn blank_viewport(
        &mut self,
        node: NodeId,
    ) -> RuntimeResult<Viewport> {
        if !self.is_blank_frame(node) {
            return Ok(Viewport {
                width: 0.,
                height: 0.,
            });
        }
        let rect = self.node_geometry(node)?.content;
        Ok(Viewport {
            width: rect.width,
            height: rect.height,
        })
    }

    pub(in crate::js::runtime) fn observe_blank_view(
        &mut self,
        node: NodeId,
        proxy: ObjectId,
    ) -> RuntimeResult<()> {
        if self.windows.children[&node].view.is_none() {
            let viewport = self.blank_viewport(node)?;
            self.windows.children.get_mut(&node).unwrap().view = Some(View {
                proxy,
                viewport,
                visual: None,
            });
        }
        Ok(())
    }

    pub(in crate::js::runtime) fn blank_visual_viewport(
        &mut self,
        node: NodeId,
        proxy: ObjectId,
    ) -> RuntimeResult<Value> {
        self.observe_blank_view(node, proxy)?;
        if let Some(visual) = self.windows.children[&node].view.unwrap().visual {
            return Ok(Value::Object(visual));
        }
        let visual = self.object(ObjectKind::EventTarget)?;
        let main = self.dom.as_ref().unwrap().visual_target;
        self.objects[visual.0].prototype = self.objects[main.0].prototype;
        self.windows
            .children
            .get_mut(&node)
            .unwrap()
            .view
            .as_mut()
            .unwrap()
            .visual = Some(visual);
        Ok(Value::Object(visual))
    }

    pub(super) fn blank_window_property(
        &mut self,
        node: NodeId,
        proxy: ObjectId,
        key: &PropertyKey,
    ) -> Option<RuntimeResult<Value>> {
        let name = key.as_string()?.to_string_lossy();
        match name.as_str() {
            "innerWidth" | "innerHeight" => {
                return Some(self.blank_viewport(node).map(|viewport| {
                    Value::Number(
                        if name == "innerWidth" {
                            viewport.width
                        } else {
                            viewport.height
                        }
                        .trunc(),
                    )
                }));
            }
            "frameElement" => return Some(self.dom_wrapper(node).map(Value::Object)),
            "visualViewport" => return Some(self.blank_visual_viewport(node, proxy)),
            "scrollX" | "scrollY" | "pageXOffset" | "pageYOffset" => {
                return Some(Ok(Value::Number(0.)));
            }
            "addEventListener" | "removeEventListener" | "dispatchEvent" => {
                if let Err(error) = self.observe_blank_view(node, proxy) {
                    return Some(Err(error));
                }
            }
            "JSON"
            | "Math"
            | "Object"
            | "Array"
            | "String"
            | "Number"
            | "Boolean"
            | "Date"
            | "RegExp"
            | "Promise"
            | "Error"
            | "TypeError"
            | "Symbol"
            | "Map"
            | "Set"
            | "Uint8Array"
            | "ArrayBuffer"
            | "Reflect"
            | "getComputedStyle"
            | "matchMedia"
            | "VisualViewport"
            | "MediaQueryList"
            | "MediaQueryListEvent"
            | "Event"
            | "EventTarget"
            | "CSS"
            | "requestAnimationFrame"
            | "cancelAnimationFrame" => {}
            _ => return None,
        }
        Some(Ok(self.property(&Value::Object(ObjectId::GLOBAL), key)))
    }

    pub(super) fn blank_resize_pending(&self) -> bool {
        let Some(dom) = self.dom.as_ref() else {
            return false;
        };
        self.windows.observed != Some((dom.document.revision, dom.forms.revision, dom.viewport))
            && self
                .windows
                .children
                .values()
                .any(|child| child.view.is_some())
    }

    pub(super) fn poll_blank_resizes(&mut self) -> bool {
        let dom = self.dom.as_ref().unwrap();
        self.windows.observed = Some((dom.document.revision, dom.forms.revision, dom.viewport));
        let count = dom.media_lists.len();
        let mut frames = self
            .windows
            .children
            .iter()
            .filter_map(|(&node, child)| Some((node, child.view?)))
            .collect::<Vec<_>>();
        frames.sort_by_key(|(node, _)| *node);
        let mut changed = false;
        self.reset_budget();
        for (node, view) in frames {
            if !self.is_blank_frame(node) {
                continue;
            }
            let Ok(viewport) = self.blank_viewport(node) else {
                continue;
            };
            if viewport == view.viewport {
                continue;
            }
            self.windows
                .children
                .get_mut(&node)
                .unwrap()
                .view
                .as_mut()
                .unwrap()
                .viewport = viewport;
            self.dispatch_event_with(view.proxy, "resize", false, None, &[]);
            if let Some(id) = view.visual {
                self.dispatch_event_with(id, "resize", false, None, &[]);
            }
            self.dispatch_media_changes(Some(node), viewport, count);
            changed = true;
        }
        changed
    }
}

impl Realm {
    pub(in crate::js::runtime) fn blank_document_frame(&self, root: NodeId) -> Option<NodeId> {
        let wrapper = self.dom.as_ref()?.wrappers.get(&root)?;
        let proxy = self.windows.blank_documents.get(wrapper)?;
        let node = self.blank_window_node(*proxy)?;
        (self.windows.children.get(&node)?.blank_document == Some(*wrapper)).then_some(node)
    }
}

impl super::ScriptPage {
    pub(crate) fn blank_frame_layout(
        &self,
        node: NodeId,
        viewport: Viewport,
        measure: &mut impl crate::layout::TextMeasurer,
    ) -> Option<crate::layout::LayoutPage> {
        let realm = &self.realm;
        let child = realm.windows.children.get(&node)?;
        let wrapper = child.blank_document?;
        if !realm.is_blank_frame(node) {
            return None;
        }
        let ObjectKind::DomNode(root) = realm.objects[wrapper.0].kind else {
            return None;
        };
        let dom = realm.dom.as_ref()?;
        let document = dom.document.frame_tree(
            root,
            dom.document_modes.get(&root).copied().unwrap_or_default(),
        );
        Some(crate::layout::layout_document(
            &document,
            &dom.css_resources,
            &dom.forms,
            viewport,
            measure,
            false,
            true,
        ))
    }
}
