//! HTML and ARIA content attributes exposed through Web IDL accessors.
//! Store the original attribute spelling. Only the getter applies defaults
//! and keyword normalization, so selectors and mutation observers see the DOM.
use super::*;
use crate::html::numbers::non_negative_integer;

#[derive(Debug, Clone, Copy)]
enum Kind {
    Text,
    Nullable,
    Presence,
    Indeterminate,
    Keywords(&'static str, &'static str),
    CrossOrigin,
    Url,
    Action,
    Signed(i32),
    Unsigned(u32),
    TabIndex,
    Draggable,
    Translate,
    Spellcheck,
    Editable,
    IsEditable,
    Capitalize,
    Popover,
}

#[derive(Debug)]
pub(in crate::js::runtime) struct Field {
    interface: &'static str,
    name: &'static str,
    attribute: &'static str,
    kind: Kind,
}

use Kind::*;
const METHOD: Kind = Keywords("get post dialog", "get");
const ENCODING: Kind = Keywords(
    "application/x-www-form-urlencoded multipart/form-data text/plain",
    "application/x-www-form-urlencoded",
);
const REFERRER: Kind = Keywords(
    "no-referrer no-referrer-when-downgrade same-origin origin strict-origin origin-when-cross-origin strict-origin-when-cross-origin unsafe-url",
    "",
);
const PRIORITY: Kind = Keywords("high low auto", "auto");
const BUTTON_ACTION: Kind = Keywords("hide show toggle", "toggle");

macro_rules! fields {
    ($($interface:literal => { $($name:literal : $attr:literal => $kind:expr),* $(,)? }),* $(,)?) => {
        &[$($(Field { interface: $interface, name: $name, attribute: $attr, kind: $kind },)*)*]
    }
}

static FIELDS: &[Field] = fields! {
    "Element" => {
        "slot": "slot" => Text,
        "role": "role" => Nullable,
        "ariaAtomic": "aria-atomic" => Nullable,
        "ariaAutoComplete": "aria-autocomplete" => Nullable,
        "ariaBusy": "aria-busy" => Nullable,
        "ariaBrailleLabel": "aria-braillelabel" => Nullable,
        "ariaBrailleRoleDescription": "aria-brailleroledescription" => Nullable,
        "ariaChecked": "aria-checked" => Nullable,
        "ariaColCount": "aria-colcount" => Nullable,
        "ariaColIndex": "aria-colindex" => Nullable,
        "ariaColSpan": "aria-colspan" => Nullable,
        "ariaCurrent": "aria-current" => Nullable,
        "ariaDescription": "aria-description" => Nullable,
        "ariaDisabled": "aria-disabled" => Nullable,
        "ariaExpanded": "aria-expanded" => Nullable,
        "ariaHasPopup": "aria-haspopup" => Nullable,
        "ariaHidden": "aria-hidden" => Nullable,
        "ariaInvalid": "aria-invalid" => Nullable,
        "ariaKeyShortcuts": "aria-keyshortcuts" => Nullable,
        "ariaLabel": "aria-label" => Nullable,
        "ariaLevel": "aria-level" => Nullable,
        "ariaLive": "aria-live" => Nullable,
        "ariaModal": "aria-modal" => Nullable,
        "ariaMultiLine": "aria-multiline" => Nullable,
        "ariaMultiSelectable": "aria-multiselectable" => Nullable,
        "ariaOrientation": "aria-orientation" => Nullable,
        "ariaPlaceholder": "aria-placeholder" => Nullable,
        "ariaPosInSet": "aria-posinset" => Nullable,
        "ariaPressed": "aria-pressed" => Nullable,
        "ariaReadOnly": "aria-readonly" => Nullable,
        "ariaRelevant": "aria-relevant" => Nullable,
        "ariaRequired": "aria-required" => Nullable,
        "ariaRoleDescription": "aria-roledescription" => Nullable,
        "ariaRowCount": "aria-rowcount" => Nullable,
        "ariaRowIndex": "aria-rowindex" => Nullable,
        "ariaRowSpan": "aria-rowspan" => Nullable,
        "ariaSelected": "aria-selected" => Nullable,
        "ariaSetSize": "aria-setsize" => Nullable,
        "ariaSort": "aria-sort" => Nullable,
        "ariaValueMax": "aria-valuemax" => Nullable,
        "ariaValueMin": "aria-valuemin" => Nullable,
        "ariaValueNow": "aria-valuenow" => Nullable,
        "ariaValueText": "aria-valuetext" => Nullable,
        "ariaColIndexText": "aria-colindextext" => Nullable,
        "ariaRowIndexText": "aria-rowindextext" => Nullable,
    },
    "HTMLElement" => {
        "headingOffset": "headingoffset" => Unsigned(0), "headingReset": "headingreset" => Presence,
        "title": "title" => Text, "accessKey": "accesskey" => Text,
        "autofocus": "autofocus" => Presence, "inert": "inert" => Presence,
        "tabIndex": "tabindex" => TabIndex, "draggable": "draggable" => Draggable,
        "translate": "translate" => Translate, "spellcheck": "spellcheck" => Spellcheck,
        "contentEditable": "contenteditable" => Editable,
        "isContentEditable": "contenteditable" => IsEditable,
        "autocapitalize": "autocapitalize" => Capitalize,
        "inputMode": "inputmode" => Keywords("none text tel url email numeric decimal search", ""),
        "enterKeyHint": "enterkeyhint" => Keywords("enter done go next previous search send", ""),
        "popover": "popover" => Popover,
    },
    "form" => {
        "action": "action" => Action, "method": "method" => METHOD,
        "enctype": "enctype" => ENCODING, "encoding": "enctype" => ENCODING,
        "autocomplete": "autocomplete" => Keywords("off on", "on"),
    },
    "input" => {
        "indeterminate": "indeterminate" => Indeterminate,
        "defaultChecked": "checked" => Presence, "defaultValue": "value" => Text,
        "formAction": "formaction" => Action, "formTarget": "formtarget" => Text,
        "formEnctype": "formenctype" => ENCODING, "formMethod": "formmethod" => METHOD,
        "dirName": "dirname" => Text, "src": "src" => Url,
        "popoverTargetAction": "popovertargetaction" => BUTTON_ACTION,
    },
    "button" => {
        "type": "type" => Keywords("button submit reset", "submit"),
        "formAction": "formaction" => Action, "formTarget": "formtarget" => Text,
        "formEnctype": "formenctype" => ENCODING, "formMethod": "formmethod" => METHOD,
        "popoverTargetAction": "popovertargetaction" => BUTTON_ACTION,
    },
    "textarea" => {
        "rows": "rows" => Unsigned(2), "cols": "cols" => Unsigned(20),
        "dirName": "dirname" => Text, "wrap": "wrap" => Text,
    },
    "select" => { "size": "size" => Unsigned(0) },
    "optgroup" => { "label": "label" => Text },
    "a" => {
        "download": "download" => Text, "ping": "ping" => Text, "type": "type" => Text,
        "hreflang": "hreflang" => Text, "referrerPolicy": "referrerpolicy" => REFERRER,
        "shape": "shape" => Text, "coords": "coords" => Text, "charset": "charset" => Text,
        "rev": "rev" => Text,
    },
    "area" => {
        "download": "download" => Text, "ping": "ping" => Text,
        "referrerPolicy": "referrerpolicy" => REFERRER,
        "coords": "coords" => Text, "shape": "shape" => Text, "noHref": "nohref" => Presence,
    },
    "link" => {
        "type": "type" => Text, "hreflang": "hreflang" => Text, "integrity": "integrity" => Text,
        "as": "as" => Keywords("audio document embed fetch font image manifest object script style track video worker", ""),
        "imageSrcset": "imagesrcset" => Text, "imageSizes": "imagesizes" => Text,
        "crossOrigin": "crossorigin" => CrossOrigin, "fetchPriority": "fetchpriority" => PRIORITY,
        "referrerPolicy": "referrerpolicy" => REFERRER,
        "charset": "charset" => Text, "rev": "rev" => Text,
    },
    "script" => {
        "crossOrigin": "crossorigin" => CrossOrigin, "fetchPriority": "fetchpriority" => PRIORITY,
        "referrerPolicy": "referrerpolicy" => REFERRER, "integrity": "integrity" => Text,
        "charset": "charset" => Text,
    },
    "iframe" => {
        "width": "width" => Text, "height": "height" => Text, "allow": "allow" => Text,
        "allowFullscreen": "allowfullscreen" => Presence, "referrerPolicy": "referrerpolicy" => REFERRER,
        "loading": "loading" => Keywords("eager lazy", "auto"),
        "scrolling": "scrolling" => Text, "frameBorder": "frameborder" => Text,
    },
    "video" => {
        "width": "width" => Unsigned(0), "height": "height" => Unsigned(0),
        "crossOrigin": "crossorigin" => CrossOrigin, "playsInline": "playsinline" => Presence,
        "disablePictureInPicture": "disablepictureinpicture" => Presence,
    },
    "audio" => { "crossOrigin": "crossorigin" => CrossOrigin },
    "track" => {
        "kind": "kind" => Keywords("subtitles captions descriptions chapters metadata", "metadata"),
        "src": "src" => Url, "srclang": "srclang" => Text, "label": "label" => Text,
        "default": "default" => Presence,
    },
    "style" => { "type": "type" => Text },
    "meta" => { "httpEquiv": "http-equiv" => Text, "media": "media" => Text, "scheme": "scheme" => Text },
    "slot" => { "name": "name" => Text },
    "details" => { "name": "name" => Text },
    "dialog" => { "closedBy": "closedby" => Keywords("none any closerequest", "none") },
    "ol" => { "start": "start" => Signed(1), "reversed": "reversed" => Presence, "type": "type" => Text },
    "ul" => { "type": "type" => Text },
    "li" => { "value": "value" => Signed(0), "type": "type" => Text },
    "data" => { "value": "value" => Text },
    "time" => { "dateTime": "datetime" => Text },
    "ins" => { "cite": "cite" => Url, "dateTime": "datetime" => Text },
    "q" => { "cite": "cite" => Url },
    "embed" => { "src": "src" => Url, "type": "type" => Text, "width": "width" => Text, "height": "height" => Text },
    "object" => { "data": "data" => Url, "type": "type" => Text, "width": "width" => Text, "height": "height" => Text },
};

impl Field {
    fn accepts(&self, node: &crate::html::Node) -> bool {
        match self.interface {
            "Element" => node.name().is_some(),
            "HTMLElement" => {
                node.namespace() == Some(Namespace::Html)
                    || matches!(self.name, "tabIndex" | "autofocus")
                        && node.namespace() == Some(Namespace::Svg)
            }
            "ins" => forms::is_html(node, "ins") || forms::is_html(node, "del"),
            "q" => forms::is_html(node, "q") || forms::is_html(node, "blockquote"),
            tag => forms::is_html(node, tag),
        }
    }

    fn read(&self, dom: &DomState, id: NodeId) -> Value {
        let doc = &dom.document;
        let node = doc.node(id);
        let raw = node.attribute_ns(None, self.attribute);
        let text = raw.unwrap_or_default();
        let inherited = |yes: &str, no: &str| {
            std::iter::once(id)
                .chain(forms::ancestors(doc, id))
                .find_map(|n| {
                    let val = doc.node(n).attribute(self.attribute)?;
                    if val.is_empty() || val.eq_ignore_ascii_case(yes) {
                        Some(true)
                    } else if val.eq_ignore_ascii_case(no) {
                        Some(false)
                    } else {
                        None
                    }
                })
                .unwrap_or(true)
        };
        let result = match self.kind {
            Text => text,
            Nullable => return raw.map_or(Value::Null, |s| Value::String(s.into())),
            Indeterminate => return Value::Boolean(dom.forms.indeterminate.contains(&id)),
            Presence => return Value::Boolean(raw.is_some()),
            Keywords(words, default) => {
                if raw.is_none() {
                    match self.name {
                        "formMethod" | "formEnctype" => return Value::String("".into()),
                        "kind" => return Value::String("subtitles".into()),
                        _ => {}
                    }
                }
                words
                    .split_ascii_whitespace()
                    .find(|word| word.eq_ignore_ascii_case(text))
                    .unwrap_or(default)
            }
            CrossOrigin => match raw {
                None => return Value::Null,
                Some(t) if t.eq_ignore_ascii_case("use-credentials") => "use-credentials",
                _ => "anonymous",
            },
            Action if text.is_empty() => dom.location.as_str(),
            Url | Action => {
                if raw.is_some()
                    && let Ok(url) = dom.resolve_document_url(text)
                {
                    return Value::String(url.as_str().into());
                }
                text
            }
            Signed(default) => {
                return Value::Number(
                    crate::html::numbers::integer(text)
                        .unwrap_or(default)
                        .into(),
                );
            }
            Unsigned(default) => {
                return Value::Number(
                    non_negative_integer(text)
                        .filter(|n| *n <= i32::MAX as u32 && *n != 0)
                        .unwrap_or(default)
                        .into(),
                );
            }
            TabIndex => {
                let index = crate::html::numbers::integer(text).unwrap_or_else(|| {
                    if matches!(
                        node.name(),
                        Some(
                            "a" | "area"
                                | "button"
                                | "input"
                                | "select"
                                | "textarea"
                                | "iframe"
                                | "object"
                        )
                    ) || forms::details_for_summary(doc, id).is_some()
                    {
                        0
                    } else {
                        -1
                    }
                });
                return Value::Number(index.into());
            }
            Draggable => {
                return Value::Boolean(
                    text.eq_ignore_ascii_case("true")
                        || !text.eq_ignore_ascii_case("false")
                            && (forms::is_html(node, "img")
                                || forms::is_html(node, "a") && node.attribute("href").is_some()),
                );
            }
            Translate => return Value::Boolean(inherited("yes", "no")),
            Spellcheck => return Value::Boolean(inherited("true", "false")),
            IsEditable => return Value::Boolean(forms::content_editable(doc, id)),
            Editable => match raw {
                Some(t) if t.is_empty() || t.eq_ignore_ascii_case("true") => "true",
                Some(t) if t.eq_ignore_ascii_case("false") => "false",
                Some(t) if t.eq_ignore_ascii_case("plaintext-only") => "plaintext-only",
                _ => "inherit",
            },
            Capitalize => match text.to_ascii_lowercase().as_str() {
                "" => "",
                "none" | "off" => "none",
                "words" => "words",
                "characters" => "characters",
                _ => "sentences",
            },
            Popover => match raw {
                None => return Value::Null,
                Some(t) if t.is_empty() || t.eq_ignore_ascii_case("auto") => "auto",
                Some(t) if t.eq_ignore_ascii_case("hint") => "hint",
                _ => "manual",
            },
        };
        Value::String(result.into())
    }
}

impl Realm {
    pub(super) fn install_reflections(
        &mut self,
        element: ObjectId,
        html: ObjectId,
        svg: ObjectId,
        prototypes: &HashMap<&str, ObjectId>,
        script: ObjectId,
        dialog: ObjectId,
    ) {
        for field in FIELDS {
            let prototype = match field.interface {
                "Element" => element,
                "HTMLElement" => html,
                "script" => script,
                "dialog" => dialog,
                tag => prototypes[tag],
            };
            let name = field.name;
            let get =
                self.function_builtin(&format!("get {name}"), 0, Native::Reflected(field, false));
            let set = (!matches!(field.kind, IsEditable)).then(|| {
                Value::Object(self.function_builtin(
                    &format!("set {name}"),
                    1,
                    Native::Reflected(field, true),
                ))
            });
            if matches!(name, "tabIndex" | "autofocus") {
                self.define_accessor(svg, name, Value::Object(get), set.clone(), true);
            }
            self.define_accessor(prototype, name, Value::Object(get), set, true);
        }
    }

    pub(in crate::js::runtime) fn reflected_property(
        &mut self,
        receiver: Value,
        field: &Field,
        value: Option<Value>,
    ) -> RuntimeResult<Value> {
        let node = self.node_id(&receiver)?;
        let dom = self.dom.as_ref().unwrap();
        if !field.accepts(dom.document.node(node)) {
            return Err(Error::new(ErrorKind::Type, "Invalid element receiver").into());
        }
        let Some(value) = value else {
            return Ok(field.read(dom, node));
        };
        let attribute = match field.kind {
            Nullable | CrossOrigin | Popover if value.nullish() => None,
            Indeterminate => {
                let forms = &mut self.dom.as_mut().unwrap().forms;
                if value.truthy() {
                    forms.indeterminate.insert(node);
                } else {
                    forms.indeterminate.remove(&node);
                }
                forms.revision += 1;
                return Ok(Value::Undefined);
            }
            Keywords(..)
                if field.interface == "script"
                    && field.name == "referrerPolicy"
                    && value.nullish() =>
            {
                None
            }
            Presence => value.truthy().then(String::new),
            Draggable | Spellcheck => Some(value.truthy().to_string()),
            Translate => Some(if value.truthy() { "yes" } else { "no" }.to_string()),
            TabIndex | Signed(_) => {
                Some((super::super::to_u32(self.as_number(value)?) as i32).to_string())
            }
            Unsigned(default) => {
                let n = super::super::to_u32(self.as_number(value)?);
                Some(
                    if n == 0 || n > i32::MAX as u32 {
                        default
                    } else {
                        n
                    }
                    .to_string(),
                )
            }
            Editable => {
                let v = self
                    .as_string(value)?
                    .to_string_lossy()
                    .to_ascii_lowercase();
                match v.as_str() {
                    "inherit" => None,
                    "true" | "false" | "plaintext-only" => Some(v),
                    _ => {
                        return Err(Fault::Throw(self.dom_exception(
                            "SyntaxError".into(),
                            "Invalid contentEditable state".into(),
                        )?));
                    }
                }
            }
            _ => Some(self.as_string(value)?.to_string_lossy()),
        };
        self.allocate()?;
        self.set_dom_attribute(node, field.attribute.into(), attribute);
        self.run_custom_element_reactions()?;
        Ok(Value::Undefined)
    }
}
