use std::{
    ffi::{c_int, c_uint, c_void},
    ptr,
};

use super::{MAX_TABS, Tab, callback, connect, ctext, gtk::*, read_c_string, style_class};

struct Row {
    widget: *mut Widget,
    favicon: *mut Widget,
    title: *mut Widget,
    address: *mut Widget,
    tab: Option<u64>,
}

pub(super) struct Widgets {
    pub(super) popover: *mut Widget,
    entry: *mut Widget,
    list: *mut Widget,
    scroll: *mut Widget,
    count: *mut Widget,
    active: Option<u64>,
    empty: *mut Widget,
    rows: Vec<Row>,
}

impl Widgets {
    pub(super) unsafe fn new(anchor: *mut Widget) -> Self {
        unsafe {
            let popover = gtk_popover_new(anchor);
            gtk_popover_set_modal(popover, 0);
            gtk_widget_set_name(popover, c"hayate-menu".as_ptr());
            let panel = gtk_box_new(BOX_VERTICAL, 6);
            gtk_container_add(popover, panel);
            let entry = gtk_entry_new();
            entry_hint(
                entry,
                crate::ui!(
                    c"タブのタイトルやアドレスを検索",
                    c"Search tab titles or addresses"
                ),
            );
            gtk_entry_set_max_length(entry, 256);
            gtk_entry_set_width_chars(entry, 18);
            atk_object_set_name(
                gtk_widget_get_accessible(entry),
                crate::ui!(c"タブを検索", c"Search tabs").as_ptr(),
            );
            gtk_box_pack_start(panel, entry, 0, 0, 0);
            let list = gtk_list_box_new();
            let count = gtk_label_new(c"".as_ptr());
            gtk_label_set_xalign(count, 0.0);
            gtk_box_pack_start(panel, count, 0, 0, 0);
            let scroll = gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut());
            gtk_scrolled_window_set_policy(scroll, POLICY_NEVER, POLICY_AUTOMATIC);
            gtk_scrolled_window_set_propagate_natural_height(scroll, 1);
            gtk_container_add(scroll, list);
            gtk_list_box_set_adjustment(list, gtk_scrolled_window_get_vadjustment(scroll));
            gtk_box_pack_start(panel, scroll, 0, 0, 0);
            let empty = gtk_label_new(
                crate::ui!(c"一致するタブがありません。", c"No matching tabs.").as_ptr(),
            );
            gtk_box_pack_start(panel, empty, 0, 0, 4);
            let rows = (0..MAX_TABS)
                .map(|_| {
                    let widget = gtk_list_box_row_new();
                    let details = gtk_box_new(BOX_VERTICAL, 2);
                    let title = gtk_label_new(c"".as_ptr());
                    let address = gtk_label_new(c"".as_ptr());
                    style_class(title, c"hayate-search-title");
                    style_class(address, c"hayate-search-address");
                    for label in [title, address] {
                        gtk_label_set_xalign(label, 0.0);
                        gtk_label_set_ellipsize(label, 3);
                        gtk_box_pack_start(details, label, 0, 0, 0);
                    }
                    let content = gtk_box_new(BOX_HORIZONTAL, 8);
                    let favicon = gtk_image_new();
                    gtk_widget_set_size_request(
                        favicon,
                        crate::desktop::dpi::px(16),
                        crate::desktop::dpi::px(16),
                    );
                    gtk_box_pack_start(content, favicon, 0, 0, 0);
                    gtk_box_pack_start(content, details, 1, 1, 0);
                    gtk_container_add(widget, content);
                    gtk_list_box_insert(list, widget, -1);
                    Row {
                        widget,
                        favicon,
                        title,
                        address,
                        tab: None,
                    }
                })
                .collect();
            gtk_widget_show_all(panel);
            Self {
                popover,
                entry,
                list,
                scroll,
                count,
                active: None,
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

    pub(super) fn show(
        &mut self,
        window: *mut Widget,
        tabs: &[Tab],
        active: Option<u64>,
        query: &str,
    ) {
        self.active = active;
        unsafe {
            let width = (gtk_widget_get_allocated_width(window) - super::dpi::px(48))
                .clamp(super::dpi::px(180), super::dpi::px(460));
            let height = (gtk_widget_get_allocated_height(window) - super::dpi::px(180))
                .clamp(super::dpi::px(72), super::dpi::px(460));
            gtk_scrolled_window_set_max_content_height(self.scroll, height);
            gtk_widget_set_size_request(self.scroll, width, -1);
        }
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
        let active = self.active;
        if selected.is_none() {
            unsafe {
                gtk_adjustment_set_value(gtk_scrolled_window_get_vadjustment(self.scroll), 0.0)
            };
        }
        let mut matches = tabs.iter().filter_map(|tab| {
            let title = if tab.address.is_empty() {
                crate::ui!("新しいタブ", "New tab")
            } else {
                &tab.title
            };
            let address = if tab.address.is_empty() {
                &tab.committed
            } else {
                &tab.address
            };
            let text = match &tab.organization.group {
                Some(group) => format!("{title}  ·  {group}  ·  {address}"),
                None => format!("{title}  ·  {address}"),
            };
            let haystack = text.to_lowercase();
            let heading = if active == Some(tab.id) {
                crate::ui_format!("現在のタブ · {title}", "Current tab · {title}")
            } else {
                title.to_owned()
            };
            let subtitle = match &tab.organization.group {
                Some(group) => format!("{group} · {address}"),
                None => address.to_owned(),
            };
            query
                .split_whitespace()
                .all(|word| haystack.contains(word))
                .then_some((tab, heading, subtitle, text))
        });
        unsafe {
            let mut count = 0;
            for row in &mut self.rows {
                if let Some((tab, title, address, text)) = matches.next() {
                    row.tab = Some(tab.id);
                    if !tab
                        .icon_rgba
                        .as_ref()
                        .is_some_and(|rgba| super::set_rgba_image(row.favicon, rgba, 16, 16))
                    {
                        gtk_image_set_from_pixbuf(row.favicon, ptr::null_mut());
                    }
                    count += 1;
                    let label = ctext(&text);
                    gtk_label_set_text(row.title, ctext(&title).as_ptr());
                    gtk_label_set_text(row.address, ctext(&address).as_ptr());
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
            gtk_widget_set_visible(self.scroll, (count > 0).into());
            gtk_label_set_text(
                self.count,
                ctext(&crate::ui_format!(
                    "タブ検索 · {count} 件",
                    "Tab search · {count}"
                ))
                .as_ptr(),
            );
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
        unsafe {
            let row = self.rows[next].widget;
            gtk_list_box_select_row(self.list, row);
            let (mut x, mut y) = (0, 0);
            if gtk_widget_translate_coordinates(row, self.list, 0, 0, &mut x, &mut y) != 0 {
                gtk_adjustment_clamp_page(
                    gtk_scrolled_window_get_vadjustment(self.scroll),
                    f64::from(y),
                    f64::from(y + gtk_widget_get_allocated_height(row)),
                );
            }
        }
    }
}

extern "C" fn changed(_entry: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        if let Some(search) = &mut state.tab_search {
            search.filter(&state.tabs, None);
        }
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
            if let Some(search) = &state.tab_search {
                search.step(key == 0xff52);
            }
            1
        }
        _ => 0,
    })
}

extern "C" fn activate(_entry: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        let Some(search) = &state.tab_search else {
            return 0;
        };
        let row = unsafe { gtk_list_box_get_selected_row(search.list) };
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
        if let Some(search) = &self.tab_search
            && let Some(id) = search.tab_at(row)
            && let Some(index) = self.tabs.iter().position(|tab| tab.id == id)
        {
            search.popdown();
            self.select_tab(index);
            unsafe { gtk_widget_grab_focus(self.tabs[index].canvas) };
        }
    }
}
