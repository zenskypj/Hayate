use super::*;
use crate::js::KeyboardInput;

fn position(text: &str, n: usize) -> usize {
    text.char_indices().nth(n).map_or(text.len(), |(i, _)| i)
}

impl Session {
    pub(super) fn keyboard(
        &mut self,
        document: u64,
        field: Option<NodeId>,
        mut event: KeyboardInput,
        scroll: f64,
    ) {
        if self.document != document || self.loading {
            return;
        }
        self.sync_editing();
        let Some(page) = self.page.as_mut() else {
            return;
        };
        if field.is_none() && event.key != "Tab" && page.frame_key(&event) {
            self.script_redraw
                .get_or_insert_with(|| Instant::now() + Duration::from_millis(12));
            return;
        }
        let doc = page.document();
        let focus = page.forms().focused(doc);
        let editing = self
            .editing
            .map(|e| e.0)
            .filter(|&id| page.editable_value(id).is_some());
        // The window learns about a new focus only with the next frame. Keys
        // sent before that belong to the field that has the focus now.
        if field.is_none()
            && let Some(id) = editing
        {
            let m = event.modifiers;
            if event.key == "Enter" && !event.release {
                let cancel = self.background_cancel.clone();
                self.commit(id, m, scroll, &cancel);
                return;
            }
            if event.text.is_none()
                && event.key.chars().count() == 1
                && !(m.control || m.alt || m.meta)
            {
                event.text = Some(event.key.clone());
            }
        }
        let target = editing
            .or(focus)
            .or_else(|| {
                doc.walk(crate::html::Document::ROOT)
                    .find_map(|(id, n)| (n.name() == Some("body")).then_some(id))
            })
            .unwrap_or(crate::html::Document::ROOT);
        let before = (doc.revision, page.forms().revision);
        let allowed = event.key.is_empty() || page.scripts().keyboard(target, &event);
        let changed = before != (page.document().revision, page.forms().revision);
        let cancel = self.background_cancel.clone();
        if self.poll_navigation(scroll, &cancel) {
            return;
        }
        if changed {
            self.script_redraw = Some(Instant::now());
        }
        if !allowed || event.release {
            return;
        }
        let m = event.modifiers;
        if event.key == "Tab" {
            self.focus_next(m.shift, scroll);
            return;
        }
        if let Some(id) = editing {
            if self.page.as_ref().is_some_and(|p| p.forms().focus != focus) {
                return;
            }
            self.field_key(id, &event);
            self.poll_navigation(scroll, &cancel);
            return;
        }
        #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
        if !m.control
            && !m.alt
            && !m.meta
            && let Some(node) = focus
            && self
                .page
                .as_mut()
                .is_some_and(|page| page.media_action(node, &event.key, None))
        {
            self.update_media_controls(scroll);
            return;
        }
        if !m.control
            && !m.alt
            && !m.meta
            && let Some(id) = focus
            && self.control_key(id, &event.key, scroll, &cancel)
        {
            return;
        }
        if event.key == "Enter"
            && let Some(id) = focus
        {
            self.activate_node(id, PointerClick::default(), scroll, &cancel);
            return;
        }
        if !m.control
            && !m.alt
            && !m.meta
            && matches!(event.key.as_str(), "ArrowLeft" | "ArrowRight")
        {
            self.scroll_delta[0] = if event.key == "ArrowLeft" { -48. } else { 48. };
            self.emit(None, None, false);
            return;
        }
        if self
            .layout
            .as_ref()
            .is_some_and(|layout| !layout.viewport_scroll.user[1])
        {
            return;
        }
        let distance = self.viewport.height * 0.9;
        let offset = match event.key.as_str() {
            "ArrowUp" => scroll - 48.,
            "ArrowDown" => scroll + 48.,
            "PageUp" => scroll - distance,
            "PageDown" => scroll + distance,
            "Home" => 0.,
            "End" => self.layout.as_ref().map_or(0., |l| l.container.height),
            " " => scroll + if m.shift { -distance } else { distance },
            _ => return,
        };
        self.emit(None, Some(offset.max(0.)), false);
    }

    /// Default actions of keys on a focused control that has no text caret.
    /// Returns false when the key should act on the page instead.
    fn control_key(&mut self, id: NodeId, key: &str, scroll: f64, cancel: &AtomicBool) -> bool {
        let Some(page) = self.page.as_mut() else {
            return false;
        };
        let doc = page.document();
        if key == " " && forms::pressed_by_space(doc, id) {
            self.activate_node(id, PointerClick::default(), scroll, cancel);
            return true;
        }
        if let Some(next) = forms::arrow_radio(doc, id, key) {
            let _ = page.scripts().focus_element(Some(next));
            self.activate_node(next, PointerClick::default(), scroll, cancel);
            return true;
        }
        if !page.scripts().control_key(id, key).unwrap_or(false) {
            return false;
        }
        if !self.poll_navigation(scroll, cancel) {
            self.render(None, false);
        }
        true
    }

    pub(super) fn field_key(&mut self, id: NodeId, event: &KeyboardInput) {
        let Some(page) = &mut self.page else { return };
        let Some((value, kind)) = page.editable_value(id) else {
            return;
        };
        let len = value.chars().count();
        let (anchor, cursor) = page
            .forms()
            .caret
            .filter(|(node, _, _)| *node == id)
            .map_or((len, len), |(_, a, c)| (a.min(len), c.min(len)));
        let (mut start, mut end) = (cursor.min(anchor), cursor.max(anchor));
        let shift = event.modifiers.shift;
        let ctrl = event.modifiers.control;
        let key = event.key.as_str();
        let lower = key.to_ascii_lowercase();
        let cut = ctrl && lower == "x";
        if ctrl && lower == "a" {
            page.scripts().set_caret(id, 0, len);
            self.script_redraw = Some(Instant::now());
            return;
        }
        if cut || (ctrl && lower == "c") {
            if start == end || kind == Input::Password {
                return;
            }
            self.clipboard = Some(value[position(&value, start)..position(&value, end)].to_owned());
            if !cut {
                self.emit(None, None, false);
                return;
            }
        }
        let left = &value[..position(&value, cursor)];
        let right = &value[left.len()..];
        let line_start = cursor - left.rsplit('\n').next().unwrap().chars().count();
        let line_end = cursor + right.split('\n').next().unwrap().chars().count();
        let next = match key {
            "ArrowLeft" if !shift && start < end => Some(start),
            "ArrowRight" if !shift && start < end => Some(end),
            "ArrowLeft" => Some(cursor.saturating_sub(1)),
            "ArrowRight" => Some((cursor + 1).min(len)),
            "Home" => Some(if ctrl { 0 } else { line_start }),
            "End" => Some(if ctrl { len } else { line_end }),
            "ArrowUp" if kind == Input::Textarea => {
                let previous = left.rsplit('\n').nth(1).map_or(0, |s| s.chars().count());
                Some(line_start.saturating_sub(previous + 1) + (cursor - line_start).min(previous))
            }
            "ArrowDown" if kind == Input::Textarea => {
                let next = right.split('\n').nth(1).map_or(0, |s| s.chars().count());
                Some((line_end + 1 + (cursor - line_start).min(next)).min(len))
            }
            _ => None,
        };
        if let Some(next) = next {
            page.scripts()
                .set_caret(id, if shift { anchor } else { next }, next);
            self.script_redraw = Some(Instant::now());
            return;
        }
        let (action, mut insert) = match key {
            "Backspace" => {
                if start == end {
                    start = start.saturating_sub(1)
                }
                ("deleteContentBackward", String::new())
            }
            "Delete" => {
                if start == end {
                    end = (end + 1).min(len)
                }
                ("deleteContentForward", String::new())
            }
            "Enter" if kind == Input::Textarea => ("insertLineBreak", "\n".into()),
            _ if cut => ("deleteByCut", String::new()),
            _ => {
                let Some(text) = event.text.as_ref() else {
                    return;
                };
                (
                    if ctrl {
                        "insertFromPaste"
                    } else {
                        "insertText"
                    },
                    text.clone(),
                )
            }
        };
        insert.retain(|c| c != '\0' && c != '\r' && (kind == Input::Textarea || c != '\n'));
        let mut result = value.clone();
        result.replace_range(position(&value, start)..position(&value, end), "");
        let limit = page
            .document()
            .node(id)
            .attribute("maxlength")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(65536)
            .min(65536);
        let mut available = limit.saturating_sub(result.encode_utf16().count());
        let text: String = insert
            .chars()
            .take_while(|c| {
                if c.len_utf16() > available {
                    return false;
                }
                available -= c.len_utf16();
                true
            })
            .collect();
        if !insert.is_empty() && text.is_empty() {
            return;
        }
        result.insert_str(position(&value, start), &text);
        if result.len() > 65536 || result == value {
            return;
        }
        let data = (!text.is_empty() && action != "insertLineBreak").then_some(text.as_str());
        if page.scripts().input_text(
            id,
            action,
            data,
            &value,
            result,
            start + text.chars().count(),
        ) {
            self.editing = Some((id, true));
        }
        self.script_redraw
            .get_or_insert_with(|| Instant::now() + Duration::from_millis(12));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn user_input_dispatches_dom_events_and_respects_cancellation() {
        let (sender, _views) = mpsc::channel();
        let mut s = Session::new(sender, Network::default(), 100);
        let mut page = s
            .network
            .load(Url::parse("hayate:home").unwrap(), &AtomicBool::new(false))
            .unwrap();
        page.scripts().evaluate(r#"
        document.body.innerHTML='<input id="query" maxlength="5">';
        const q=document.getElementById("query");
        let seen=[];
        q.addEventListener("keydown",e=>{seen.push(e.code); if(e.key==="x")e.preventDefault()});
        q.addEventListener("beforeinput",e=>{seen.push(e.inputType); if(e.data==="z")e.preventDefault()});
        q.addEventListener("input",e=>seen.push(q.value));
        q.addEventListener("keyup",e=>seen.push("up"));
        "#).unwrap();
        let id = page.document().element_by_id("query").unwrap();
        page.scripts().focus_element(Some(id)).unwrap();
        s.page = Some(page);
        s.editing = Some((id, false));
        s.loading = false;
        for key in ["x", "z", "a"] {
            let mut e = KeyboardInput {
                key: key.into(),
                code: format!("Key{}", key.to_ascii_uppercase()),
                text: Some(key.into()),
                ..Default::default()
            };
            s.keyboard(s.document, Some(id), e.clone(), 0.);
            e.release = true;
            s.keyboard(s.document, Some(id), e, 0.);
        }
        assert_eq!(
            s.page
                .as_mut()
                .unwrap()
                .scripts()
                .evaluate("seen.join(',')")
                .unwrap(),
            crate::js::Value::String("KeyX,up,KeyZ,insertText,up,KeyA,insertText,a,up".into())
        );
        s.keyboard(
            s.document,
            Some(id),
            KeyboardInput {
                text: Some("日本語🦀".into()),
                ..Default::default()
            },
            0.,
        );
        assert_eq!(
            s.page.as_ref().unwrap().editable_value(id).unwrap().0,
            "a日本語"
        );
        s.keyboard(
            s.document + 1,
            Some(id),
            KeyboardInput {
                key: "Backspace".into(),
                ..Default::default()
            },
            0.,
        );
        assert_eq!(
            s.page.as_ref().unwrap().editable_value(id).unwrap().0,
            "a日本語"
        );
    }

    #[test]
    fn typing_follows_focus_moved_by_scripts() {
        let (sender, _views) = mpsc::channel();
        let mut s = Session::new(sender, Network::default(), 100);
        let mut page = s
            .network
            .load(Url::parse("hayate:home").unwrap(), &AtomicBool::new(false))
            .unwrap();
        page.scripts()
            .evaluate(
                r#"
        document.body.innerHTML='<input id=a><input id=b><button id=c>x</button>';
        const seen=[], a=document.getElementById("a"), b=document.getElementById("b");
        a.addEventListener("change",()=>seen.push("change"));
        a.addEventListener("input",()=>{if(a.value.length===2)b.focus()});
        a.focus();
        "#,
            )
            .unwrap();
        let [a, b] = ["a", "b"].map(|id| page.document().element_by_id(id).unwrap());
        s.page = Some(page);
        s.loading = false;
        // The window has not heard of the field yet, then still names the old one.
        for (field, key) in [(None, "1"), (Some(a), "2"), (Some(a), "3"), (Some(b), "4")] {
            let event = KeyboardInput {
                key: key.into(),
                text: field.map(|_| key.into()),
                ..Default::default()
            };
            s.keyboard(s.document, field, event, 0.);
        }
        let page = s.page.as_mut().unwrap();
        assert_eq!(
            page.scripts()
                .evaluate("[a.value,b.value,seen.join()].join('|')")
                .unwrap(),
            crate::js::Value::String("12|34|change".into())
        );
        assert_eq!(s.editing, Some((b, true)));
        let page = s.page.as_mut().unwrap();
        page.scripts()
            .evaluate("document.getElementById('c').focus()")
            .unwrap();
        s.emit(None, None, false);
        assert_eq!(s.editing, None);
        // An untouched field focused by a script does not count as user work.
        s.page
            .as_mut()
            .unwrap()
            .scripts()
            .evaluate("a.focus()")
            .unwrap();
        s.emit(None, None, false);
        assert_eq!(s.editing, Some((a, false)));
        assert!(!s.user_editing());
        s.page
            .as_mut()
            .unwrap()
            .scripts()
            .evaluate("a.blur(); b.setAttribute('autofocus', '')")
            .unwrap();
        s.emit(None, None, false);
        assert_eq!(s.editing, None);
        s.document += 1;
        s.emit(None, None, false);
        assert_eq!(s.editing, Some((b, false)));
    }

    #[test]
    fn keys_operate_focused_controls_instead_of_scrolling() {
        let (sender, _views) = mpsc::channel();
        let mut s = Session::new(sender, Network::default(), 100);
        let mut page = s
            .network
            .load(Url::parse("hayate:home").unwrap(), &AtomicBool::new(false))
            .unwrap();
        page.scripts()
            .evaluate(
                r#"
        document.body.innerHTML=`<input type=range id=range min=0 max=1 step=0.1 value=0.5>
            <select id=select><option>a<option disabled>b<option>c</select>
            <input type=radio name=g id=r1 checked><input type=radio name=g id=r2 disabled>
            <input type=radio name=g id=r3><input type=checkbox id=check>
            <button type=button id=button>x</button>`;
        let seen=[];
        for(const type of ["input","change","click"])
            document.addEventListener(type,e=>seen.push(e.target.id+":"+type));
        "#,
            )
            .unwrap();
        s.page = Some(page);
        s.loading = false;
        for (id, key, expected) in [
            ("range", "ArrowRight", "0.6|range:input,range:change"),
            ("range", "End", "1|range:input,range:change"),
            ("range", "ArrowUp", "1|"),
            ("select", "ArrowDown", "c|select:input,select:change"),
            ("select", "ArrowDown", "c|"),
            ("select", "Home", "a|select:input,select:change"),
            ("r1", "ArrowDown", "on|r3:click,r3:input,r3:change"),
            ("check", " ", "on|check:click,check:input,check:change"),
            ("button", " ", "|button:click"),
        ] {
            let page = s.page.as_mut().unwrap();
            let node = page.document().element_by_id(id).unwrap();
            page.scripts().focus_element(Some(node)).unwrap();
            let event = KeyboardInput {
                key: key.into(),
                ..Default::default()
            };
            s.keyboard(s.document, None, event, 0.);
            assert_eq!(
                s.page
                    .as_mut()
                    .unwrap()
                    .scripts()
                    .evaluate(&format!(
                        "document.getElementById('{id}').value+'|'+seen.splice(0).join(',')"
                    ))
                    .unwrap(),
                crate::js::Value::String(expected.into()),
                "{id} {key}"
            );
        }
        assert_eq!(
            s.page
                .as_mut()
                .unwrap()
                .scripts()
                .evaluate("[r1.checked,r3.checked,check.checked,document.activeElement.id].join()")
                .unwrap(),
            crate::js::Value::String("false,true,true,button".into())
        );
    }
}
