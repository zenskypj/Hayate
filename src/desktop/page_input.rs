//! The canvas owns focus. Only composition goes through the platform IME.
//! The page worker runs DOM events and applies uncancelled editing operations.
use super::*;
use crate::js::KeyboardInput;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Input {
    context: *mut Widget,
    committed: Box<RefCell<String>>,
    pub edited: Cell<bool>,
    active: Cell<bool>,
    held: HashSet<String>,
}

extern "C" fn commit(_: *mut Widget, text: *const std::ffi::c_char, data: *mut c_void) {
    unsafe {
        (&*data.cast::<RefCell<String>>())
            .borrow_mut()
            .push_str(&read_c_string(text))
    }
}

impl Input {
    pub fn focus(&mut self, canvas: *mut Widget) {
        unsafe {
            self.context = gtk_im_multicontext_new();
            connect(
                self.context,
                c"commit",
                commit as *const c_void,
                (&*self.committed as *const RefCell<String>)
                    .cast_mut()
                    .cast(),
            );
            gtk_im_context_set_client_window(self.context, gtk_widget_get_window(canvas));
            gtk_im_context_set_use_preedit(self.context, 0);
            // A script may focus a field while the user types elsewhere, such
            // as in the address bar. The IME stays there until the page gets keys.
            if gtk_widget_has_focus(canvas) != 0 {
                self.activate();
            }
        }
    }
    fn activate(&self) {
        if !self.context.is_null() && !self.active.replace(true) {
            unsafe { gtk_im_context_focus_in(self.context) }
        }
    }
    pub fn position(&self, rect: Rect, scale: f64, scroll: [f64; 2]) {
        if !self.context.is_null() {
            let area = GdkRectangle {
                x: (rect.x * scale - scroll[0]) as i32,
                y: (rect.y * scale - scroll[1]) as i32,
                width: 1,
                height: (rect.height * scale) as i32,
            };
            unsafe { gtk_im_context_set_cursor_location(self.context, &area) }
        }
    }
    pub fn reset(&mut self) {
        if !self.context.is_null() {
            unsafe {
                gtk_im_context_focus_out(self.context);
                gtk_im_context_set_client_window(self.context, ptr::null_mut());
                g_object_unref(self.context.cast());
                self.context = ptr::null_mut();
            }
        }
        self.committed.borrow_mut().clear();
        self.edited.set(false);
        self.active.set(false);
        self.held.clear();
    }
    pub fn flush(&self, tab: &Tab) {
        let text = self.committed.take();
        if !text.is_empty() && tab.text_field().is_some() {
            tab.send_key(KeyboardInput {
                text: Some(text),
                ..Default::default()
            })
        }
    }
}
impl Drop for Input {
    fn drop(&mut self) {
        self.reset()
    }
}

impl Tab {
    pub(super) fn text_field(&self) -> Option<NodeId> {
        self.editor
            .as_ref()
            .filter(|e| !matches!(e.kind, NativeControl::Dropdown(_)))
            .map(|e| e.id)
    }
    fn send_key(&self, event: KeyboardInput) {
        let field = self.text_field();
        if field.is_some()
            && !event.release
            && (event.text.is_some() || matches!(event.key.as_str(), "Backspace" | "Delete" | "x"))
        {
            self.input.edited.set(true);
        }
        let _ = self.commands.send(Command::Keyboard {
            document: self.permission_document,
            field,
            event,
            scroll: self.scroll(),
        });
    }
    pub(super) fn edit_shortcut(&self, key: &str) {
        let text = if key == "v" {
            unsafe {
                let raw = gtk_clipboard_wait_for_text(context_menu::clipboard(self.canvas));
                if raw.is_null() {
                    return;
                }
                let value = read_c_string(raw);
                g_free(raw.cast());
                if value.len() > 65536 {
                    return;
                }
                Some(value)
            }
        } else {
            None
        };
        self.send_key(KeyboardInput {
            key: key.into(),
            code: format!("Key{}", key.to_ascii_uppercase()),
            legacy: key.as_bytes()[0].to_ascii_uppercase().into(),
            modifiers: EnterKey {
                control: true,
                ..Default::default()
            },
            text,
            ..Default::default()
        });
    }
}

fn describe(key: u32) -> Option<(String, String, u32)> {
    let (name, legacy) = match key {
        0xff08 => ("Backspace", 8),
        0xff09 | 0xfe20 => ("Tab", 9),
        0xff0d | 0xff8d => ("Enter", 13),
        0xff1b => ("Escape", 27),
        0x20 => (" ", 32),
        0xff55 => ("PageUp", 33),
        0xff56 => ("PageDown", 34),
        0xff57 => ("End", 35),
        0xff50 => ("Home", 36),
        0xff51 => ("ArrowLeft", 37),
        0xff52 => ("ArrowUp", 38),
        0xff53 => ("ArrowRight", 39),
        0xff54 => ("ArrowDown", 40),
        0xffff => ("Delete", 46),
        0xffe1 | 0xffe2 => ("Shift", 16),
        0xffe3 | 0xffe4 => ("Control", 17),
        0xffe9 | 0xffea => ("Alt", 18),
        _ => {
            let c = char::from_u32(unsafe { gdk_keyval_to_unicode(key) })?;
            if c.is_control() {
                return None;
            }
            let upper = c.to_ascii_uppercase();
            let code = if c.is_ascii_alphabetic() {
                format!("Key{upper}")
            } else if c.is_ascii_digit() {
                format!("Digit{c}")
            } else {
                "Unidentified".into()
            };
            return Some((c.to_string(), code, upper as u32));
        }
    };
    let code = match key {
        0x20 => "Space",
        0xff8d => "NumpadEnter",
        0xffe1 => "ShiftLeft",
        0xffe2 => "ShiftRight",
        0xffe3 => "ControlLeft",
        0xffe4 => "ControlRight",
        0xffe9 => "AltLeft",
        0xffea => "AltRight",
        _ => name,
    };
    Some((name.into(), code.into(), legacy))
}

pub(super) fn handle(
    state: &mut State,
    event: *const GdkEvent,
    key: u32,
    mods: u32,
    release: bool,
) -> bool {
    let Some(i) = state.current() else {
        return false;
    };
    let tab = &mut state.tabs[i];
    if unsafe { gtk_widget_has_focus(tab.canvas) } == 0 || tab.page_height.is_none() {
        return false;
    }
    let field = tab.text_field().is_some();
    let modifiers = EnterKey {
        shift: mods & SHIFT_MASK != 0,
        control: mods & CONTROL_MASK != 0,
        alt: mods & MOD1_MASK != 0,
        meta: mods & META_MASK != 0,
        keypad: key == 0xff8d,
    };
    let mut text = None;
    if field
        && !modifiers.control
        && !modifiers.meta
        && !modifiers.alt
        && !tab.input.context.is_null()
    {
        tab.input.activate();
        let consumed = unsafe { gtk_im_context_filter_keypress(tab.input.context, event) } != 0;
        let committed = tab.input.committed.take();
        if !committed.is_empty() {
            if release
                || matches!(key, 0xff0d | 0xff8d)
                || committed.chars().count() != 1
                || describe(key).is_none()
            {
                tab.send_key(KeyboardInput {
                    text: Some(committed),
                    ..Default::default()
                });
                return true;
            }
            text = Some(committed);
        } else if consumed && !release {
            return true;
        }
    }
    let Some((name, code, legacy)) = describe(key) else {
        return false;
    };
    let ctrl = modifiers.control && !modifiers.alt && !modifiers.meta;
    if !release && ctrl {
        if field && !modifiers.shift && matches!(code.as_str(), "KeyA" | "KeyC" | "KeyV" | "KeyX") {
            tab.input.held.insert(code.clone());
            tab.edit_shortcut(&name.to_ascii_lowercase());
            return true;
        }
        if !field && matches!(code.as_str(), "KeyA" | "KeyC") {
            let command = if code == "KeyA" {
                Command::SelectAll(tab.version)
            } else {
                Command::CopySelection(tab.version)
            };
            let _ = tab.commands.send(command);
            return true;
        }
    }
    let repeat = if release {
        // A window shortcut (or a different tab) may have handled the press.
        if !tab.input.held.remove(&code) {
            return false;
        }
        false
    } else {
        if (modifiers.control || modifiers.alt || modifiers.meta)
            && !matches!(key, 0xffe1..=0xffea | 0xff50..=0xff57 | 0xff0d | 0xff8d)
            && !(field && ctrl && matches!(key, 0xff08 | 0xffff))
        {
            return false;
        }
        !tab.input.held.insert(code.clone())
    };
    if field && name == "Enter" && !release {
        let canvas = tab.canvas;
        return state.editor_activate(canvas, modifiers);
    }
    if field
        && !release
        && text.is_none()
        && name.chars().count() == 1
        && !modifiers.control
        && !modifiers.alt
        && !modifiers.meta
    {
        text = Some(name.clone())
    }
    tab.send_key(KeyboardInput {
        key: name,
        code,
        legacy,
        modifiers,
        release,
        repeat,
        text,
    });
    true
}

pub(super) extern "C" fn release(
    _: *mut Widget,
    event: *const GdkEvent,
    data: *mut c_void,
) -> c_int {
    let (mut key, mut mods) = (0, 0);
    unsafe {
        gdk_event_get_keyval(event, &mut key);
        gdk_event_get_state(event, &mut mods);
    }
    callback(data, |state| handle(state, event, key, mods, true).into())
}
