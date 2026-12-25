use std::ffi::{c_int, c_void};

use super::{Icon, callback, connect, ctext, find, gtk::*, style_class};

const MAX_QUERY_CHARS: usize = 160;

pub(super) fn selection_query(text: &str) -> Option<&str> {
    let text = text.trim();
    // A multiline or truncated selection would search for different text.
    (!text.is_empty()
        && text.chars().count() <= MAX_QUERY_CHARS
        && !text.contains(['\n', '\r', '\0', '\u{2028}', '\u{2029}']))
    .then_some(text)
}

pub(super) struct Widgets {
    pub bar: *mut Widget,
    pub entry: *mut Widget,
    count: *mut Widget,
    previous: *mut Widget,
    next: *mut Widget,
    close: *mut Widget,
    shown: Option<(usize, usize, bool)>,
}

impl Widgets {
    pub(super) unsafe fn new() -> Self {
        unsafe {
            let bar = gtk_box_new(BOX_HORIZONTAL, 6);
            gtk_widget_set_name(bar, c"hayate-find".as_ptr());
            let entry = gtk_entry_new();
            entry_hint(entry, crate::ui!(c"ページ内を検索", c"Find on page"));
            gtk_entry_set_max_length(entry, MAX_QUERY_CHARS as c_int);
            let count = gtk_label_new(c"".as_ptr());
            gtk_widget_set_size_request(count, crate::desktop::dpi::px(86), -1);
            let previous = Icon::Previous.button(crate::ui!(
                c"前の一致 (Shift+F3)",
                c"Previous match (Shift+F3)"
            ));
            let next = Icon::Next.button(crate::ui!(c"次の一致 (F3)", c"Next match (F3)"));
            let close =
                Icon::Close.button(crate::ui!(c"検索を閉じる (Esc)", c"Close search (Esc)"));
            gtk_box_pack_start(bar, entry, 1, 1, 0);
            gtk_box_pack_start(bar, count, 0, 0, 0);
            for control in [previous, next, close] {
                style_class(control, c"hayate-tool-button");
                gtk_box_pack_start(bar, control, 0, 0, 0);
            }
            gtk_widget_set_sensitive(previous, 0);
            gtk_widget_set_sensitive(next, 0);
            Self {
                bar,
                entry,
                count,
                previous,
                next,
                close,
                shown: None,
            }
        }
    }

    pub(super) unsafe fn connect(&self, data: *mut c_void) {
        unsafe {
            for (widget, signal, handler) in [
                (self.entry, c"changed", changed as *const c_void),
                (self.entry, c"activate", next as *const c_void),
                (self.next, c"clicked", next as *const c_void),
                (self.previous, c"clicked", previous as *const c_void),
                (self.close, c"clicked", close as *const c_void),
            ] {
                connect(widget, signal, handler, data);
            }
        }
    }

    pub(super) fn update(&mut self, result: Option<&find::Result>) {
        let shown = result
            .filter(|item| !item.query.is_empty())
            .map(|item| (item.selected, item.hits.len(), item.limited));
        if shown == self.shown {
            return;
        }
        self.shown = shown;
        let text = shown.map_or_else(String::new, |(selected, total, limited)| {
            if total == 0 {
                crate::ui!("0 件", "0 matches").to_string()
            } else {
                let suffix = if limited { "+" } else { "" };
                format!("{} / {total}{suffix}", selected + 1)
            }
        });
        let enabled = shown.is_some_and(|(_, total, _)| total != 0);
        unsafe {
            gtk_label_set_text(self.count, ctext(&text).as_ptr());
            gtk_widget_set_sensitive(self.previous, enabled.into());
            gtk_widget_set_sensitive(self.next, enabled.into());
        }
    }
}

extern "C" fn changed(_widget: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.find_changed();
        0
    });
}

extern "C" fn next(_widget: *mut Widget, data: *mut c_void) {
    step(data, find::Direction::Next);
}

extern "C" fn previous(_widget: *mut Widget, data: *mut c_void) {
    step(data, find::Direction::Previous);
}

extern "C" fn close(_widget: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.close_find();
        0
    });
}

fn step(data: *mut c_void, direction: find::Direction) -> c_int {
    callback(data, |state| {
        state.step_find(direction);
        0
    })
}

#[test]
fn use_only_complete_single_line_selections_for_find() {
    assert_eq!(selection_query("  日本語 🦀\n"), Some("日本語 🦀"));
    let full = "猫".repeat(MAX_QUERY_CHARS);
    assert_eq!(selection_query(&full), Some(full.as_str()));
    assert_eq!(selection_query(&(full + "s")), None);
    for text in ["", " \t\n", "a\nb", "a\rb", "a\u{2028}b", "ab\0cd"] {
        assert_eq!(selection_query(text), None);
    }
}
