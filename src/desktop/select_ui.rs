use std::{
    ffi::{c_int, c_void},
    ptr,
};

use super::{Command, NativeControl, Tab, callback, connect, ctext, gtk::*, style_class};
use crate::html::NodeId;

pub(super) struct Picker {
    popover: *mut Widget,
    scroll: *mut Widget,
    pub list: *mut Widget,
    selected: *mut Widget,
    choices: Vec<NodeId>,
    multiple: bool,
}

impl Picker {
    pub(super) unsafe fn new(
        anchor: *mut Widget,
        options: Vec<(NodeId, String)>,
        active: Vec<NodeId>,
        multiple: bool,
        callbacks: *mut c_void,
    ) -> Self {
        unsafe {
            let popover = gtk_popover_new(anchor);
            gtk_popover_set_position(popover, 3);
            style_class(popover, c"hayate-choice-popover");
            let scroll = gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut());
            gtk_scrolled_window_set_policy(scroll, POLICY_NEVER, POLICY_AUTOMATIC);
            gtk_scrolled_window_set_propagate_natural_height(scroll, 1);
            let list = gtk_list_box_new();
            gtk_list_box_set_selection_mode(list, if multiple { 3 } else { 1 });
            gtk_container_add(scroll, list);
            gtk_list_box_set_adjustment(list, gtk_scrolled_window_get_vadjustment(scroll));
            gtk_container_add(popover, scroll);

            let mut selected: *mut Widget = ptr::null_mut();
            let mut choices = Vec::with_capacity(options.len());
            for (id, label) in options {
                let row = gtk_list_box_row_new();
                let label = gtk_label_new(ctext(&label).as_ptr());
                gtk_label_set_xalign(label, 0.0);
                gtk_label_set_ellipsize(label, 3);
                gtk_container_add(row, label);
                gtk_list_box_insert(list, row, -1);
                if active.contains(&id) {
                    if selected.is_null() {
                        selected = row;
                    }
                    gtk_list_box_select_row(list, row);
                }
                choices.push(id);
            }
            if multiple {
                connect(
                    list,
                    c"selected-rows-changed",
                    selection_changed as *const c_void,
                    callbacks,
                );
            } else {
                connect(list, c"row-activated", activate as *const c_void, callbacks);
            }
            connect(popover, c"closed", close as *const c_void, callbacks);
            Self {
                popover,
                scroll,
                list,
                selected,
                choices,
                multiple,
            }
        }
    }

    pub(super) unsafe fn open(&self, anchor: *mut Widget, width: f64) {
        unsafe {
            let window = gtk_widget_get_toplevel(anchor);
            let (mut y, mut x) = (0, 0);
            gtk_widget_translate_coordinates(anchor, window, 0, 0, &mut x, &mut y);
            let height = gtk_widget_get_allocated_height(window);
            let below = height - y - gtk_widget_get_allocated_height(anchor);
            let above = y;
            let available = above.max(below) - super::dpi::px(32);
            gtk_popover_set_position(self.popover, if below >= above { 3 } else { 2 });
            gtk_scrolled_window_set_max_content_height(
                self.scroll,
                available.clamp(super::dpi::px(38), super::dpi::px(520)),
            );
            let max_width = (gtk_widget_get_allocated_width(window) - super::dpi::px(32)).max(1);
            gtk_widget_set_size_request(
                self.scroll,
                (width.round() as c_int)
                    .max(super::dpi::px(232))
                    .min(max_width),
                -1,
            );
            gtk_widget_show_all(self.scroll);
            gtk_popover_popup(self.popover);
            if !self.selected.is_null() {
                gtk_widget_grab_focus(self.selected);
            } else {
                gtk_widget_grab_focus(self.list);
            }
        }
    }
}

pub(super) fn key(tab: &mut Tab, key: u32) -> bool {
    let Some(editor) = &tab.editor else {
        return false;
    };
    let NativeControl::Dropdown(picker) = &editor.kind else {
        return false;
    };
    unsafe {
        if gtk_widget_get_visible(picker.popover) == 0 {
            return false;
        }
        if picker.multiple && key != 0xff1b {
            return false;
        }
        let selected = gtk_list_box_get_selected_row(picker.list);
        let index = if selected.is_null() {
            -1
        } else {
            gtk_list_box_row_get_index(selected)
        };
        let last = picker.choices.len() as c_int - 1;
        let next = match key {
            0xff52 => (index - 1).max(0),
            0xff54 => (index + 1).min(last),
            0xff50 => 0,
            0xff57 => last,
            0xff0d | 0xff8d | 0x20 => {
                choose(tab, index.max(0));
                return true;
            }
            0xff1b => {
                let _ = tab.commands.send(Command::DismissEditor {
                    id: editor.id,
                    version: tab.version,
                });
                gtk_popover_popdown(picker.popover);
                return true;
            }
            _ => return false,
        };
        let row = gtk_list_box_get_row_at_index(picker.list, next);
        gtk_list_box_select_row(picker.list, row);
        gtk_widget_grab_focus(row);
        true
    }
}

fn choose(tab: &mut Tab, index: c_int) {
    let Some(editor) = &tab.editor else { return };
    let NativeControl::Dropdown(picker) = &editor.kind else {
        return;
    };
    let Some(&option) = usize::try_from(index)
        .ok()
        .and_then(|index| picker.choices.get(index))
    else {
        return;
    };
    let select = editor.id;
    let popover = picker.popover;
    let (version, cancel) = tab.begin();
    if tab
        .commands
        .send(Command::Choose {
            select,
            option,
            version,
            cancel,
        })
        .is_err()
    {
        tab.cancel();
    }
    unsafe { gtk_popover_popdown(popover) };
}

extern "C" fn activate(list: *mut Widget, row: *mut Widget, callbacks: *mut c_void) {
    callback(callbacks, |state| {
        if let Some(tab) = state.tabs.iter_mut().find(|tab| {
            tab.editor
                .as_ref()
                .is_some_and(|editor| editor.source == list)
        }) {
            choose(tab, unsafe { gtk_list_box_row_get_index(row) });
        }
        0
    });
}

extern "C" fn close(popover: *mut Widget, callbacks: *mut c_void) {
    callback(callbacks, |state| {
        for tab in &state.tabs {
            if let Some(editor) = &tab.editor
                && let NativeControl::Dropdown(picker) = &editor.kind
                && picker.popover == popover
            {
                let _ = tab.commands.send(Command::DismissEditor {
                    id: editor.id,
                    version: tab.version,
                });
                break;
            }
        }
        0
    });
}

extern "C" fn selection_changed(list: *mut Widget, callbacks: *mut c_void) {
    callback(callbacks, |state| {
        let Some(tab) = state.tabs.iter_mut().find(|tab| {
            tab.editor
                .as_ref()
                .is_some_and(|editor| editor.source == list)
        }) else {
            return 0;
        };
        let Some(editor) = &tab.editor else { return 0 };
        let NativeControl::Dropdown(picker) = &editor.kind else {
            return 0;
        };
        let mut options = Vec::new();
        unsafe {
            let rows = gtk_list_box_get_selected_rows(list);
            let mut row = rows;
            while !row.is_null() {
                let index = gtk_list_box_row_get_index((*row).data.cast());
                if let Some(&id) = usize::try_from(index)
                    .ok()
                    .and_then(|index| picker.choices.get(index))
                {
                    options.push(id);
                }
                row = (*row).next;
            }
            g_list_free(rows);
        }
        let _ = tab.commands.send(Command::ChooseOptions {
            select: editor.id,
            options,
            version: tab.version,
        });
        0
    });
}

pub(super) fn show_validation(tab: &Tab, rect: crate::layout::Rect, message: &str) {
    unsafe {
        let anchor = tab
            .editor
            .as_ref()
            .map_or(tab.canvas, |editor| editor.widget);
        let popover = gtk_popover_new(anchor);
        gtk_popover_set_position(popover, 3);
        if anchor == tab.canvas {
            let scale = tab.scale();
            gtk_popover_set_pointing_to(
                popover,
                &GdkRectangle {
                    x: (rect.x * scale - tab.left_pixels()).round() as i32,
                    y: (rect.y * scale - tab.scroll_pixels()).round() as i32,
                    width: (rect.width * scale).round().max(1.0) as i32,
                    height: (rect.height * scale).round().max(1.0) as i32,
                },
            );
        }
        let label = gtk_label_new(ctext(message).as_ptr());
        gtk_label_set_line_wrap(label, 1);
        gtk_widget_set_margin_start(label, 10);
        gtk_widget_set_margin_end(label, 10);
        gtk_widget_set_margin_top(label, 8);
        gtk_widget_set_margin_bottom(label, 8);
        gtk_container_add(popover, label);
        connect(
            popover,
            c"closed",
            validation_closed as *const c_void,
            ptr::null_mut(),
        );
        gtk_widget_show_all(popover);
        gtk_popover_popup(popover);
    }
}

extern "C" fn validation_closed(widget: *mut Widget, _: *mut c_void) {
    unsafe { gtk_widget_destroy(widget) }
}
