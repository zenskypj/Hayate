use std::{
    ffi::{c_int, c_uint, c_void},
    ptr,
};

use super::{MAX_TABS, Tab, callback, connect, ctext, gtk::*, read_c_string};

struct Row {
    widget: *mut Widget,
    label: *mut Widget,
    tab: Option<u64>,
}

pub(super) struct Widgets {
    pub(super) popover: *mut Widget,
    entry: *mut Widget,
    list: *mut Widget,
    empty: *mut Widget,
    rows: Vec<Row>,
}

impl Widgets {
    pub(super) unsafe fn new(anchor: *mut Widget) -> Self {
        unsafe {
            let popover = gtk_popover_new(anchor);
            gtk_popover_set_modal(popover, 0);
            gtk_widget_set_name(popover, c"kaze-menu".as_ptr());
            let panel = gtk_box_new(BOX_VERTICAL, 6);
            gtk_widget_set_size_request(panel, 420, -1);
            gtk_container_add(popover, panel);
            let entry = gtk_entry_new();
            gtk_entry_set_placeholder_text(entry, c"タブのタイトルやアドレスを検索".as_ptr());
            gtk_entry_set_max_length(entry, 256);
            gtk_box_pack_start(panel, entry, 0, 0, 0);
            let list = gtk_list_box_new();
            gtk_box_pack_start(panel, list, 0, 0, 0);
            let empty = gtk_label_new(c"一致するタブがありません。".as_ptr());
            gtk_box_pack_start(panel, empty, 0, 0, 4);
            let rows = (0..MAX_TABS)
                .map(|_| {
                    let widget = gtk_list_box_row_new();
                    let label = gtk_label_new(c"".as_ptr());
                    gtk_label_set_xalign(label, 0.0);
                    gtk_label_set_ellipsize(label, 3);
                    gtk_widget_set_size_request(label, -1, 28);
                    gtk_container_add(widget, label);
                    gtk_list_box_insert(list, widget, -1);
                    Row {
                        widget,
                        label,
                        tab: None,
                    }
                })
                .collect();
            gtk_widget_show_all(panel);
            Self {
                popover,
                entry,
                list,
                empty,
                rows,
            }
        }
    }

    pub(super) unsafe fn connect(&self, data: *mut c_void) {
        unsafe {
            connect(self.entry, c"changed", changed as *const c_void, data);
            connect(self.entry, c"activate", activate as *const c_void, data);
            connect(
                self.entry,
                c"key-press-event",
                key_press as *const c_void,
                data,
            );
            connect(
                self.list,
                c"row-activated",
                row_activated as *const c_void,
                data,
            );
        }
    }

    pub(super) fn show(&mut self, tabs: &[Tab], query: &str) {
        unsafe { gtk_entry_set_text(self.entry, ctext(query).as_ptr()) };
        self.filter(tabs, None);
        unsafe {
            gtk_popover_popup(self.popover);
            gtk_widget_grab_focus(self.entry);
        }
    }

    pub(super) fn popdown(&self) {
        unsafe { gtk_popover_popdown(self.popover) }
    }

    pub(super) fn visible(&self) -> bool {
        unsafe { gtk_widget_get_visible(self.popover) != 0 }
    }

    pub(super) fn close_if_open(&self) -> bool {
        super::close_visible_panel(self.popover)
    }

    pub(super) fn refresh(&mut self, tabs: &[Tab]) {
        let selected = unsafe { gtk_list_box_get_selected_row(self.list) };
        self.filter(tabs, self.tab_at(selected));
    }

    fn tab_at(&self, row: *mut Widget) -> Option<u64> {
        self.rows.iter().find(|item| item.widget == row)?.tab
    }

    fn filter(&mut self, tabs: &[Tab], selected: Option<u64>) {
        let query = unsafe { read_c_string(gtk_entry_get_text(self.entry)) }.to_lowercase();
        let mut matches = tabs.iter().filter_map(|tab| {
            let title = if tab.address.is_empty() {
                "新しいタブ"
            } else {
                &tab.title
            };
            let address = if tab.address.is_empty() {
                &tab.committed
            } else {
                &tab.address
            };
            let address = super::display_address(address);
            let text = match &tab.organization.group {
                Some(group) => format!("{title}  ·  {group}  ·  {address}"),
                None => format!("{title}  ·  {address}"),
            };
            let haystack = text.to_lowercase();
            query
                .split_whitespace()
                .all(|word| haystack.contains(word))
                .then_some((tab.id, text))
        });
        unsafe {
            for row in &mut self.rows {
                if let Some((id, text)) = matches.next() {
                    row.tab = Some(id);
                    let label = ctext(&text);
                    gtk_label_set_text(row.label, label.as_ptr());
                    gtk_widget_set_tooltip_text(row.widget, label.as_ptr());
                    gtk_widget_set_visible(row.widget, 1);
                } else {
                    row.tab = None;
                    gtk_widget_set_visible(row.widget, 0);
                }
            }
            let first = self.rows.first().filter(|row| row.tab.is_some());
            let preferred = selected
                .and_then(|id| self.rows.iter().find(|row| row.tab == Some(id)))
                .or(first);
            gtk_widget_set_visible(self.empty, first.is_none().into());
            gtk_list_box_select_row(
                self.list,
                preferred.map_or(ptr::null_mut(), |row| row.widget),
            );
        }
    }

    fn step(&self, reverse: bool) {
        let count = self.rows.iter().take_while(|row| row.tab.is_some()).count();
        if count == 0 {
            return;
        }
        let selected = unsafe { gtk_list_box_get_selected_row(self.list) };
        let index = self
            .rows
            .iter()
            .position(|row| row.widget == selected)
            .unwrap_or(0);
        let next = (index + if reverse { count - 1 } else { 1 }) % count;
        unsafe { gtk_list_box_select_row(self.list, self.rows[next].widget) };
    }
}

extern "C" fn changed(_entry: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.tab_search.filter(&state.tabs, None);
        0
    });
}

extern "C" fn key_press(_entry: *mut Widget, event: *const GdkEvent, data: *mut c_void) -> c_int {
    let mut key: c_uint = 0;
    if unsafe { gdk_event_get_keyval(event, &mut key) } == 0 {
        return 0;
    }
    callback(data, |state| match key {
        0xff52 | 0xff54 => {
            state.tab_search.step(key == 0xff52);
            1
        }
        _ => 0,
    })
}

extern "C" fn activate(_entry: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        let row = unsafe { gtk_list_box_get_selected_row(state.tab_search.list) };
        state.activate_tab_result(row);
        0
    });
}

extern "C" fn row_activated(_list: *mut Widget, row: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.activate_tab_result(row);
        0
    });
}

impl super::State {
    fn activate_tab_result(&mut self, row: *mut Widget) {
        if let Some(id) = self.tab_search.tab_at(row)
            && let Some(index) = self.tabs.iter().position(|tab| tab.id == id)
        {
            self.select_tab(index);
            unsafe { gtk_widget_grab_focus(self.tabs[index].canvas) };
        }
    }
}
